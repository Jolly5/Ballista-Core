use reqwest;
use reqwest::{Client, Error, IntoUrl, Response, Url};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::runtime::Runtime;
use tracing::{info, warn};

pub enum KeyLightRequest {
    Update(KeyLightUpdate),
    Read,
}

#[derive(Clone)]
pub struct KeyLightUpdate {
    on: bool,
    brightness: u8,
    temperature: u16,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ElgatoFormatKeyLightsUpdate {
    number_of_lights: u8,
    lights: [ElgatoFormatKeyLightUpdate; 1]
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ElgatoFormatKeyLightUpdate {
    on: u8,
    brightness: u8,
    temperature: u16,
}

impl KeyLightUpdate {
    pub fn new(on: bool, brightness: u8, temperature: u16) -> Self {
        Self {
            on,
            brightness,
            temperature,
        }
    }

    fn to_elgato_format(&self) -> ElgatoFormatKeyLightsUpdate {
        ElgatoFormatKeyLightsUpdate {
            number_of_lights: 1,
            lights: [ElgatoFormatKeyLightUpdate {
                on: u8::from(self.on),
                brightness: self.brightness,
                temperature: self.temperature
            }]
        }
    }
}

pub struct KeyLightHttpClient {
    runtime: Runtime,
    backend: Arc<Backend>,
}

struct Backend {
    http_client: Client,
    state: Mutex<BackendState>,
}

impl Backend {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(BackendState::new()),
            http_client: Client::new(),
        }
    }
}

struct BackendState {
    pending: HashMap<IpAddr, KeyLightRequest>,
    processing: HashSet<IpAddr>,
}

impl BackendState {
    pub fn new() -> Self {
        Self {
            pending: HashMap::new(),
            processing: HashSet::new(),
        }
    }
}

impl KeyLightHttpClient {
    pub fn new() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("keylight-worker")
            .enable_all()
            .build()
            .expect("Failed to create Tokio runtime");

        Self {
            runtime: runtime,
            backend: Arc::new(Backend::new()),
        }
    }

    pub fn request_action(&self, light_ip: IpAddr, action: KeyLightRequest) {
        let should_spawn = {
            let mut state = lock_state(&self.backend.state);

            match action {
                KeyLightRequest::Update(_) => {
                    // Insert action or override any other pending action that may be there
                    state.pending.insert(light_ip, action);
                }
                KeyLightRequest::Read => {
                    // Only insert reads if no action is queued for that light
                    state.pending.entry(light_ip).or_insert(action);
                }
            }

            state.processing.insert(light_ip)
        };
        // should_spawn is true only if backend_state.processing did not contain the light IP.
        // I.e., only if no task already takes care of this light. Only then we spawn one.
        if should_spawn {
            let backend = Arc::clone(&self.backend);
            self.runtime.spawn(async move {
                process_light(backend, light_ip).await;
            });
        }
    }
}

async fn process_light(backend: Arc<Backend>, light_ip: IpAddr) {
    loop {
        let request = {
            // Acquire lock
            let mut state = lock_state(&backend.state);
            // Acquire current pending task for our light
            match state.pending.remove(&light_ip) {
                Some(x) => x,
                None => {
                    // No more work to do for this light. While still holding the lock,
                    // mark as no longer processing
                    state.processing.remove(&light_ip);
                    return;
                }
            }
            // Free lock (by exiting scope)
        };

        let url = assemble_elgato_url(&light_ip);
        let response = match request {
            KeyLightRequest::Update(action) =>
                execute_elgato_update(&backend.http_client, url, action).await,
            KeyLightRequest::Read =>
                execute_elgato_read(&backend.http_client, url).await
        };

        match response {
            Ok(response) => {
                let text = response.text().await.unwrap();
                info!("Successful light comms: {}", text)
                // TODO Send result to channel
            }
            Err(e) => {
                warn!("Error talking to light: {}", e)
                // TODO Send error to channel instead
            }
        }
    }
}

fn assemble_elgato_url(ip_addr: &IpAddr) -> Url {
    Url::parse(&format!("http://{}:9123/elgato/lights", ip_addr))
        .expect("This should always build valid URLs.")
}

async fn execute_elgato_read<U: IntoUrl>(
    http_client: &Client,
    url: U,
) -> Result<Response, Error> {
    http_client.get(url).send().await
}

async fn execute_elgato_update<U: IntoUrl>(
    http_client: &Client,
    url: U,
    action: KeyLightUpdate,
) -> Result<Response, Error> {
    http_client.put(url).json(&action.to_elgato_format()).send().await
}

fn lock_state<'a>(backend_state: &'a Mutex<BackendState>) -> MutexGuard<'a, BackendState> {
    // A poisoned mutex is not a problem here, at worst we lost some commands or replay some
    match backend_state.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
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

        let backend = KeyLightHttpClient::new();

        backend.request_action(
            IpAddr::V4(Ipv4Addr::new(192, 168, 178, 26)),
            KeyLightRequest::Update(KeyLightUpdate::new(true, 35, 222)),
        );

        thread::sleep(Duration::from_secs(3));
    }
}
