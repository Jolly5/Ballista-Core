use crate::plugins::ballista_core::key_lights_new::backend::{
    KeyLightBackend, KeyLightEvent,
    KeyLightHost, KeyLightRequest, KeyLightRequestResult, KeyLightState,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};
use glib::clone::Downgrade;
use tracing::{debug, warn};

pub const MIN_KELVIN: u16 = 2900;
pub const MAX_KELVIN: u16 = 7000;
pub const MIN_MIRED: u16 = 143;
pub const MAX_MIRED: u16 = 344;
pub const MIN_BRIGHTNESS: u8 = 3;
pub const MAX_BRIGHTNESS: u8 = 100;

pub trait DeviceObserver {
    fn on_device_changed(&self, device: &Device);
}

pub struct Device {
    id: u32,
    name: String,
    host: KeyLightHost,
    backend: Arc<KeyLightBackend>,
    local_state: Mutex<DeviceState>,
    observers: Mutex<Vec<Weak<dyn DeviceObserver + Sync + Send>>>,
}

struct DeviceState {
    pub healthy: bool,
    pub state: KeyLightState,
    pub last_request_id: u32,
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
        }
    }

    /// Sets the on/off state to the given value. Returns true if the state changed or false if
    /// it was already at this state.
    fn set_on(&mut self, on: bool) -> bool {
        if self.state.on == on {
            false
        } else {
            self.state.on = on;
            true
        }
    }

    /// Sets the brightness to the given value. Returns true if the state changed or false if
    /// it was already at this state.
    fn set_brightness(&mut self, brightness: u8) -> bool {
        let effective = brightness.clamp(MIN_BRIGHTNESS, MAX_BRIGHTNESS);
        if self.state.brightness == effective {
            false
        } else {
            self.state.brightness = effective;
            true
        }
    }

    /// Sets the temperature to the given value. Returns true if the state changed or false if
    /// it was already at this state.
    fn set_temperature(&mut self, temperature: u16) -> bool {
        let effective = temperature.clamp(MIN_MIRED, MAX_MIRED);
        if self.state.temperature == effective {
            false
        } else {
            self.state.temperature = effective;
            true
        }
    }

    fn set_state(&mut self, state: KeyLightState) -> bool {
        if self.state != state {
            self.state = state;
            true
        } else {
            false
        }
    }

    fn set_healthy(&mut self, healthy: bool) -> bool {
        if self.healthy != healthy {
            self.healthy = healthy;
            true
        } else {
            false
        }
    }
}

impl Device {
    fn new(id: u32, name: String, light: KeyLightHost, backend: Arc<KeyLightBackend>) -> Self {
        Self {
            id: id,
            name: name,
            host: light,
            local_state: Mutex::new(DeviceState::new()),
            backend: backend,
            observers: Mutex::new(Vec::new()),
        }
    }

    pub fn set_on(&self, on: bool) {
        let mut local = self.local_state();
        if local.set_on(on) {
            self.push_and_dispatch(local);
        }
    }

    pub fn set_brightness(&self, brightness: u8) {
        let mut local = self.local_state();
        if local.set_brightness(brightness) {
            self.push_and_dispatch(local);
        }
    }

    pub fn set_temperature(&self, temperature: u16) {
        let mut local = self.local_state();
        if local.set_temperature(temperature) {
            self.push_and_dispatch(local);
        }
    }

    pub fn set_temperature_k(&self, kelvin: u16) {
        self.set_temperature(kelvin_to_mired(kelvin));
    }

    pub fn is_on(&self) -> bool {
        self.local_state().state.on
    }

    pub fn get_brightness(&self) -> u8 {
        self.local_state().state.brightness
    }

    pub fn get_temperature(&self) -> u16 {
        self.local_state().state.temperature
    }

    pub fn get_temperature_k(&self) -> u16 {
        mired_to_kelvin(self.get_temperature())
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn host(&self) -> &KeyLightHost {
        &self.host
    }

    pub fn register_observer<T>(&self, observer: Weak<T>)
    where
        T: DeviceObserver + Send + Sync + 'static,
    {
        let observer: Weak<dyn DeviceObserver + Send + Sync> = observer;

        self.observers
            .lock()
            .unwrap_or_else(|x| x.into_inner())
            .push(observer);
    }

    fn request_read(&self) {
        let mut local = self.local_state();
        local.last_request_id = self
            .backend
            .request_action(self.host, KeyLightRequest::Read);
    }

    fn push_and_dispatch(&self, mut local_state: MutexGuard<DeviceState>) {
        self.push_state(&mut local_state);
        drop(local_state);
        self.dispatch()
    }

    fn push_state(&self, mut local_state: &mut MutexGuard<DeviceState>) {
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
            .request_action(self.host, KeyLightRequest::Update(local_state.state));
    }

    /// Called whenever a backend event was received for this device.
    fn on_light_response(&self, event: &KeyLightEvent) {
        let dirty = {
            let mut local_state = self.local_state();
            let mut dirty: bool;

            match &event.response {
                KeyLightRequestResult::Error(e) => {
                    dirty = local_state.set_healthy(false);
                    debug!(
                        "Failed to communicate with key light {} (request_id: {}): {}",
                        event.light, event.request_id, e
                    )
                } // Errors are silently ignored
                KeyLightRequestResult::Success(state) => {
                    dirty = local_state.set_healthy(true);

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
                        dirty = local_state.set_state(*state) || dirty
                    }
                }
            }
            dirty
        };

        if dirty {
            self.dispatch()
        }
    }

    fn local_state(&self) -> MutexGuard<DeviceState> {
        self.local_state.lock().unwrap_or_else(|x| x.into_inner())
    }

    fn dispatch(&self) {
        // Find observers that are still alive, discard the rest
        let active: Vec<Arc<dyn DeviceObserver + Sync + Send>> = {
            let mut observers = self.observers.lock().unwrap_or_else(|x| x.into_inner());

            let mut active = Vec::new();

            observers.retain(|weak| {
                if let Some(observer) = weak.upgrade() {
                    active.push(observer);
                    true
                } else {
                    false
                }
            });

            active
        };

        // Invoke all active observers (without holding the lock any more)
        for observer in active {
            observer.on_device_changed(&self);
        }
    }
}

/// Converts Kelvin (2900K..7000K) to Elgato Mireds (344..143).
pub fn kelvin_to_mired(kelvin: u16) -> u16 {
    let k = kelvin.clamp(MIN_KELVIN, MAX_KELVIN) as f64;
    (1_000_000.0 / k)
        .round()
        .clamp(MIN_MIRED as f64, MAX_MIRED as f64) as u16
}

/// Converts Elgato Mireds (143..344) to clean studio Kelvin.
pub fn mired_to_kelvin(mired: u16) -> u16 {
    let m = mired.clamp(MIN_MIRED, MAX_MIRED) as f64;
    let raw = (1_000_000.0 / m).round() as u16;
    raw.clamp(MIN_KELVIN, MAX_KELVIN)
}

pub struct DeviceManagement {
    registry: RwLock<DeviceManagementStorage>,
    backend: Arc<KeyLightBackend>
}

struct DeviceManagementStorage {
    devices: HashMap<u32, Arc<Device>>,
    id_by_host: HashMap<KeyLightHost, u32>,
    next_id: u32,
}

static KEY_LIGHT_DEVICE_MANAGEMENT: OnceLock<Arc<DeviceManagement>> = OnceLock::new();
impl DeviceManagement {
    pub fn global() -> Arc<Self> {
        KEY_LIGHT_DEVICE_MANAGEMENT
            .get_or_init(|| {
                let backend = KeyLightBackend::global();
                let instance = Arc::new(DeviceManagement::new(Arc::clone(&backend)));
                let callback_reference = instance.downgrade();
                backend.register_callback(move |event| {
                    if let Some(manager) = callback_reference.upgrade() {
                        manager.on_light_response(event);
                    }
                });
                instance
            })
            .clone()
    }

    fn new(backend: Arc<KeyLightBackend>) -> Self {
        Self {
            registry: RwLock::new(DeviceManagementStorage {
                devices: HashMap::new(),
                id_by_host: HashMap::new(),
                next_id: 1
            }),
            // TODO Loading
            backend: backend
        }
    }

    pub fn create_device(&self, host: KeyLightHost, name: String) -> Option<Arc<Device>> {
        let device = {
            let mut registry = self.write_registry();
            if let Some(_) = registry.id_by_host.get(&host) {
                // Already exists
                return None
            }

            let id = registry.next_id;
            registry.next_id += 1;

            let device = Arc::new(Device::new(id, name, host, Arc::clone(&self.backend)));
            registry.id_by_host.insert(host, id);
            registry.devices.insert(id, Arc::clone(&device));
            device
        };
        device.request_read(); // Try acquire initial state
        Some(device)
    }

    pub fn get_device_by_id(&self, id: &u32) -> Option<Arc<Device>> {
        DeviceManagement::get_device_by_id_internal(&self.read_registry(), id)
    }

    pub fn get_device_by_host(&self, host: &KeyLightHost) -> Option<Arc<Device>> {
        let registry = self.read_registry();
        if let Some(id) = registry.id_by_host.get(host) {
            return DeviceManagement::get_device_by_id_internal(&registry, id)
        }
        None
    }

    fn get_device_by_id_internal(guard: &RwLockReadGuard<DeviceManagementStorage>, id: &u32) -> Option<Arc<Device>> {
       guard.devices.get(id).map(Arc::clone)
    }

    /// Called whenever the response to light comms were processed by the backend.
    fn on_light_response(&self, event: &KeyLightEvent) {
        if let Some(device) = self.get_device_by_host(&event.light) {
            device.on_light_response(event)
        } else {
            warn!("Received event from unknown key light: {}", event.light)
        }
    }

    fn read_registry(&self) -> RwLockReadGuard<DeviceManagementStorage> {
        self.registry.read().unwrap_or_else(|x|x.into_inner())
    }

    fn write_registry(&self) -> RwLockWriteGuard<DeviceManagementStorage> {
        self.registry.write().unwrap_or_else(|x|x.into_inner())
    }
}
