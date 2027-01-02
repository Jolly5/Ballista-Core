//! The backend module provides an API to schedule requests to send to elgato key lights and to
//! observe incoming responses. The backend takes care of the HTTP internals, dropping obsolete
//! commands, and communicating with multiple key lights in parallel to achieve a quick response
//! time.

use crate::plugins::ballista_core::key_lights::KeyLightService;
use reqwest;
use reqwest::{Client, Error, IntoUrl, Response, Url};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::Duration;
use tokio::runtime::Runtime;
use tracing::{error, warn};

/// Represents a request to send to a key light.
pub enum KeyLightRequest {
    /// An update request, asking the key light to change its state.
    Update(KeyLightState),
    /// A read request, asking the key light to emit its current state without making changes.
    Read,
}

pub struct KeyLightEvent {
    /// The identifier key light this event is associated with.
    pub light: KeyLightHost,
    /// The id of the request that triggered this event
    pub request_id: u32,
    /// The result of the key light request.
    pub response: KeyLightRequestResult,
}

/// Represents the result of a communication attempt with a key light.
pub enum KeyLightRequestResult {
    /// The communication was successful. Contains the state emitted by the device.
    Success(KeyLightState),
    /// The communication was unusccessful. Contains the underlying communication error.
    Error(Error),
}

/// Represents the state of an Elgato Key Light.
///
/// Contains its power state, brightness, and color temperature.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct KeyLightState {
    /// Whether the light is switched on.
    pub on: bool,
    /// The Brightness in percent (0-100).
    pub brightness: u8,
    /// The color temperature in mired (143-344).
    pub temperature: u16,
}

pub type KeyLightHost = IpAddr;
pub type KeyLightCallback = Box<dyn Fn(&KeyLightEvent) + Send>;
type TaggedKeyLightRequest = (u32, KeyLightRequest); // Request with request id

/// Represents the format in which key lights except JSON messages.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ElgatoFormatKeyLightsMessage {
    number_of_lights: u8,
    lights: [ElgatoFormatKeyLightMessage; 1],
}

/// Represents the format of a single light state in the elgato message format.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ElgatoFormatKeyLightMessage {
    on: u8,
    brightness: u8,
    temperature: u16,
}

impl KeyLightState {
    pub fn new(on: bool, brightness: u8, temperature: u16) -> Self {
        Self {
            on,
            brightness,
            temperature,
        }
    }

    fn from_elgato_format(elgato: ElgatoFormatKeyLightsMessage) -> Self {
        Self {
            on: elgato.lights[0].on == 1,
            brightness: elgato.lights[0].brightness,
            temperature: elgato.lights[0].temperature,
        }
    }

    fn to_elgato_format(&self) -> ElgatoFormatKeyLightsMessage {
        ElgatoFormatKeyLightsMessage {
            number_of_lights: 1,
            lights: [ElgatoFormatKeyLightMessage {
                on: u8::from(self.on),
                brightness: self.brightness,
                temperature: self.temperature,
            }],
        }
    }
}

/// Key Light Backend. This struct exposes controls for sending messages to key lights and being
/// notified when a response arrives. The backend takes care of HTTP message building and
/// asynchronous, parallel messaging.
/// Only a single instance of this struct should be built and shared across the application.
pub struct KeyLightBackend {
    runtime: Runtime,
    http_backend: Arc<KeyLightHttpBackend>,
    callbacks_registration_channel_tx: Sender<KeyLightCallback>,
    next_request_id: Mutex<HashMap<KeyLightHost, u32>>,
}

struct KeyLightHttpBackend {
    http_client: Client,
    state: Mutex<BackendState>,
    response_channel_tx: Sender<KeyLightEvent>,
}

impl KeyLightHttpBackend {
    pub fn new(response_channel_tx: Sender<KeyLightEvent>) -> Self {
        Self {
            http_client: Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
            state: Mutex::new(BackendState::new()),
            response_channel_tx: response_channel_tx,
        }
    }
}

struct BackendState {
    /// The current pending command per key light. At most one command per key light can be
    /// queued. If a new command arrives while one is queued, the new command is merged with the
    /// old command. This generally means the new command overrides the existing one. The only
    /// exception is if the pending command updates the light state, and the new command is a read.
    /// In that case, the read is discarded, because the update also causes the light to emit its
    /// state, essentially fulfilling what the read asked for.
    pending: HashMap<KeyLightHost, TaggedKeyLightRequest>,
    /// The key lights for which a worker is currently active and processing a command. It will
    /// also pick up new commands that come in for its light, meaning no new worker should be
    /// spawned for a key light when it's already registered in this list.
    processing: HashSet<KeyLightHost>,
}

impl BackendState {
    pub fn new() -> Self {
        Self {
            pending: HashMap::new(),
            processing: HashSet::new(),
        }
    }
}

static KEY_LIGHT_BACKEND: OnceLock<Arc<KeyLightBackend>> = OnceLock::new();
impl KeyLightBackend {
    pub fn global() -> Arc<Self> {
        KEY_LIGHT_BACKEND
            .get_or_init(|| Arc::new(KeyLightBackend::new()))
            .clone()
    }

    /// Constructs a new KeyLightBackend. Only one instance should be built.
    fn new() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("keylight-worker")
            .enable_all()
            .build()
            .expect("Failed to create Tokio runtime");

        let (tx, rx) = mpsc::channel::<KeyLightEvent>();
        let (ctx, crx) = mpsc::channel::<KeyLightCallback>();

        let instance = Self {
            runtime: runtime,
            http_backend: Arc::new(KeyLightHttpBackend::new(tx)),
            callbacks_registration_channel_tx: ctx,
            next_request_id: Mutex::new(HashMap::new()),
        };

        // Spawn dispatcher thread
        thread::spawn(move || dispatch_light_events(rx, crx));

        instance
    }

    /// Requests an action for a key light. This can be a read or an update request. Because
    /// requests are asynchronous, this function does not provide a result. You can obtain
    /// responses by registering a callback via [`KeyLightBackend::register_callback`].
    /// Please note that not every requested action results in a callback, because actions may be
    /// merged. (For example, quickly requesting two updates may cause the first update to never
    /// be sent, since its effect would be superseded by the second request anyway.)
    /// However, if you have registered a callback before and then call this function, the callback
    /// will be invoked at least once in the near future with the result containing the request
    /// id returned her or higher.
    ///
    /// # Arguments
    /// light: The key light to communicate with
    /// action: The request to send to the key light
    /// # Returns
    /// A request id you can use to correlate responses with this request. The request id is
    /// a simple counter per key light.
    pub fn request_action(&self, light: KeyLightHost, action: KeyLightRequest) -> u32 {
        let request_id = {
            let mut map = lock_ignore_poison(&self.next_request_id);
            let id = map.entry(light).or_insert(0);
            *id += 1;
            *id
        };

        let should_spawn = {
            let mut state = lock_ignore_poison(&self.http_backend.state);

            match action {
                KeyLightRequest::Update(_) => {
                    // Insert action or override any other pending action that may be there
                    state.pending.insert(light, (request_id, action));
                }
                KeyLightRequest::Read => {
                    // Reads do not take priority if updates are queued. Any request also
                    // effectively acts as a read. Therefore, we reuse whatever action is already
                    // pending, and only use the new read action if none is pending.
                    // Then, we reinsert that action, but with the new request id.
                    let effective_action: KeyLightRequest = state.pending.remove(&light).map(|a| a.1).unwrap_or(action);
                    state.pending.insert(light, (request_id, effective_action));
                }
            }

            state.processing.insert(light)
        };

        // should_spawn is true only if backend_state.processing did not contain the light IP.
        // I.e., only if no task already takes care of this light. Only then we spawn one.
        if should_spawn {
            let backend = Arc::clone(&self.http_backend);
            self.runtime.spawn(async move {
                process_light(backend, light).await;
            });
        }

        request_id
    }

    /// Registers a callback which is invoked whenever the results of a communication attempt with
    /// a light arrive.
    pub fn register_callback<F>(&self, callback: F)
    where
        F: Fn(&KeyLightEvent) + Send + 'static,
    {
        if let Err(e) = self
            .callbacks_registration_channel_tx
            .send(Box::new(callback))
        {
            warn!("Registering a new callback unexpectedly failed: {}", e)
        }
    }
}

/// Worker function which sends commands queued for the given light until no more commands
/// are queued. Then, it removes the light from the backend processing list.
async fn process_light(backend: Arc<KeyLightHttpBackend>, light: KeyLightHost) {
    loop {
        let (request_id, request) = {
            // Acquire lock
            let mut state = lock_ignore_poison(&backend.state);
            // Acquire current pending task for our light
            match state.pending.remove(&light) {
                Some(x) => x,
                None => {
                    // No more work to do for this light. While still holding the lock,
                    // mark as no longer processing
                    state.processing.remove(&light);
                    return;
                }
            }
            // Free lock (by exiting scope)
        };

        let url = assemble_elgato_url(&light);
        let response = match request {
            KeyLightRequest::Update(action) => {
                execute_elgato_update(&backend.http_client, url, action).await
            }
            KeyLightRequest::Read => execute_elgato_read(&backend.http_client, url).await,
        };

        let request_result = if let Err(e) = response {
            KeyLightRequestResult::Error(e)
        } else {
            match response
                .unwrap()
                .json::<ElgatoFormatKeyLightsMessage>()
                .await
            {
                Ok(message) => {
                    let state = KeyLightState::from_elgato_format(message);
                    KeyLightRequestResult::Success(state)
                }
                Err(e) => KeyLightRequestResult::Error(e),
            }
        };

        let send_result = backend.response_channel_tx.send(KeyLightEvent {
            light: light,
            request_id: request_id,
            response: request_result,
        });

        if let Err(e) = send_result {
            error!(
                "Channel for key light responses has been unexpectedly closed on the receiver side! {}",
                e
            )
        }
    }
}

fn assemble_elgato_url(ip_addr: &IpAddr) -> Url {
    Url::parse(&format!("http://{}:9123/elgato/lights", ip_addr))
        .expect("This should always build valid URLs.")
}

async fn execute_elgato_read<U: IntoUrl>(http_client: &Client, url: U) -> Result<Response, Error> {
    http_client.get(url).send().await?.error_for_status()
}

async fn execute_elgato_update<U: IntoUrl>(
    http_client: &Client,
    url: U,
    action: KeyLightState,
) -> Result<Response, Error> {
    http_client
        .put(url)
        .json(&action.to_elgato_format())
        .send()
        .await?
        .error_for_status()
}

fn lock_ignore_poison<'a, C>(backend_state: &'a Mutex<C>) -> MutexGuard<'a, C> {
    // A poisoned mutex is not a problem here, at worst we lost some commands or replay some
    match backend_state.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn dispatch_light_events(
    response_channel_rx: Receiver<KeyLightEvent>,
    registration_channel_rx: Receiver<KeyLightCallback>,
) {
    let mut callbacks = Vec::new();
    while let Ok(response) = response_channel_rx.recv() {
        // First, see if any new observers arrived
        while let Ok(observer) = registration_channel_rx.try_recv() {
            callbacks.push(observer)
        }

        // Then, invoke callbacks
        for callback in &callbacks {
            callback(&response);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn do_run() {
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_test_writer()
            .init();

        let backend = KeyLightBackend::new();

        backend.request_action(
            IpAddr::V4(Ipv4Addr::new(192, 168, 178, 26)),
            KeyLightRequest::Update(KeyLightState::new(true, 35, 222)),
        );

        thread::sleep(Duration::from_secs(3));
    }
}
