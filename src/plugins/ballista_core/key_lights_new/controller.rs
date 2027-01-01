use crate::plugins::ballista_core::key_lights_new::backend::{
    KeyLight, KeyLightBackend, KeyLightEvent, KeyLightRequest, KeyLightRequestResult, KeyLightState,
};
use std::collections::HashMap;
use std::sync::RwLock;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use tracing::field::debug;
use tracing::{debug, warn};

pub struct Device {
    id: String,
    light: KeyLight,
    backend: Arc<KeyLightBackend>,
    local_state: Mutex<DeviceState>,
}

struct DeviceState {
    pub healthy: bool,
    pub state: KeyLightState,
    pub last_request_id: u32,
    pub dirty: bool,
}

impl DeviceState {
    fn new() -> Self {
        Self {
            healthy: false,
            state: KeyLightState {
                on: true,
                brightness: 50,
                temperature: 251,
            },
            last_request_id: 0,
            dirty: false,
        }
    }

    /// Sets the on/off state to the given value. Returns true if the state changed or false if
    /// it was already at this state.
    fn set_on(&mut self, on: bool) -> bool {
        if self.state.on == on {
            false
        } else {
            self.state.on = on;
            self.dirty = true;
            true
        }
    }

    /// Sets the brightness to the given value. Returns true if the state changed or false if
    /// it was already at this state.
    fn set_brightness(&mut self, brightness: u8) -> bool {
        if self.state.brightness == brightness {
            false
        } else {
            self.state.brightness = brightness;
            self.dirty = true;
            true
        }
    }

    /// Sets the temperature to the given value. Returns true if the state changed or false if
    /// it was already at this state.
    fn set_temperature(&mut self, temperature: u16) -> bool {
        if self.state.temperature == temperature {
            false
        } else {
            self.state.temperature = temperature;
            self.dirty = true;
            true
        }
    }

    fn set_state(&mut self, state: KeyLightState) {
        if self.state != state {
            self.state = state;
            self.dirty = true;
        }
    }

    fn set_healthy(&mut self, healthy: bool) {
        if self.healthy != healthy {
            self.healthy = healthy;
            self.dirty = true;
        }
    }
}

impl Device {
    fn new(id: String, light: KeyLight, backend: Arc<KeyLightBackend>) -> Self {
        let mut instance = Self {
            id: id,
            light: light,
            local_state: Mutex::new(DeviceState::new()),
            backend: backend,
        };
        instance.request_read(); // TODO Do not read too quickly! Device might not be known to DeviceManagement when response arrives

        instance
    }

    fn set_on(&self, on: bool) {
        let mut local = self.local_state();
        if local.set_on(on) {
            self.push_state(local);
        }
    }

    fn set_brightness(&self, brightness: u8) {
        let mut local = self.local_state();
        if local.set_brightness(brightness) {
            self.push_state(local);
        }
    }
    fn set_temperature(&self, temperature: u16) {
        let mut local = self.local_state();
        if local.set_temperature(temperature) {
            self.push_state(local);
        }
    }

    fn request_read(&self) {
        let mut local = self.local_state();
        local.last_request_id = self
            .backend
            .request_action(self.light, KeyLightRequest::Read);
    }

    fn push_state(&self, mut local_state: MutexGuard<DeviceState>) {
        // It kind of sucks that I hold the state lock while calling request_action.
        // But the thing is, if I don't, I might introduce a race with concurrent updates:
        // B -> Set local brightness to 20
        // A -> Set local brightness to 10
        // A -> Send request (request_id: 1)
        // A: set local state request id to 1
        // B -> Send request (request_id: 2)
        // B: set local state request id to 2
        // At this point, the local optimistic brightness is set to 10, though the last action sent
        // will set it to 20 on the actual light.
        local_state.last_request_id = self
            .backend
            .request_action(self.light, KeyLightRequest::Update(local_state.state));
    }

    /// Called whenever a backend event was received for this device.
    fn on_light_response(&self, event: &KeyLightEvent) {
        let dirty = {
            let mut local_state = self.local_state();

            match &event.response {
                KeyLightRequestResult::Error(e) => {
                    local_state.set_healthy(false);
                    debug!(
                        "Failed to communicate with key light {} (request_id: {}): {}",
                        event.light, event.request_id, e
                    )
                } // Errors are silently ignored
                KeyLightRequestResult::Success(state) => {
                    local_state.set_healthy(true);

                    // If the request id is lower than our last recorded outgoing request, the incoming
                    // event may represent an old state which will change again soon. In that case, we
                    // discard the state to ensure local optimistic state changes do not jitter
                    // Example:
                    // - Set brightness to 10 (sent: request_id = 1; local brightness set to 10)
                    // - Set brightness to 20 (sent: request_id = 2; local brightness set to 20)
                    // - Event arrives: request_id=1, brightness=10.
                    // If we accepted that event, our brightness would jump back to 10 temporarily
                    // until the event for the second update arrives. We do not want that, however.
                    if event.request_id >= local_state.last_request_id {
                        local_state.set_state(*state)
                    }
                }
            }
            local_state.dirty
        };
        // TODO Dispatch if dirty
    }

    fn local_state(&self) -> MutexGuard<DeviceState> {
        self.local_state.lock().unwrap_or_else(|x| x.into_inner())
    }
}

pub struct DeviceManagement {
    devices: HashMap<KeyLight, Device>,
}

static KEY_LIGHT_DEVICE_MANAGEMENT: OnceLock<Arc<DeviceManagement>> = OnceLock::new();
impl DeviceManagement {
    pub fn global() -> Arc<Self> {
        KEY_LIGHT_DEVICE_MANAGEMENT
            .get_or_init(|| {
                let instance = Arc::new(DeviceManagement::new());
                let callback_reference = instance.clone();
                KeyLightBackend::global().register_callback(move |event| {
                    callback_reference.on_light_response(event);
                });
                instance
            })
            .clone()
    }

    fn new() -> Self {
        Self {
            devices: HashMap::new(),
        }
    }

    /// Called whenever the response to light comms were processed by the backend.
    fn on_light_response(&self, event: &KeyLightEvent) {
        if let Some(device) = self.devices.get(&event.light) {
            device.on_light_response(event)
        } else {
            warn!("Received event from unknown key light: {}", event.light)
        }
    }
}
