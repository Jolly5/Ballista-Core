use crate::core::plugin_bridge::BridgeConfigRow;
use crate::native_sdk::{
    ActionContext, ActionDescriptor, BallistaAction, BallistaPlugin, ConfigChange, ConfigContext,
    DeckDeviceInfo, HostCommand, SlotSurface,
};
use crate::plugins::ballista_core::BallistaCorePlugin;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoreDeckCtx {
    pub slot: String,
    pub surface: SlotSurface,
    pub available_profiles: Vec<String>,
    pub active_profile_name: String,
    pub current_page_idx: usize,
    pub total_pages: usize,
    pub current_brightness: u8,
    pub device_key: String,
    pub available_decks: Vec<DeckDeviceInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CoreSlotEvent {
    Load,
    KeyDown,
    KeyUp,
    DialRotate { delta: i32 },
    DialPress,
    DialRelease,
    TouchTap { norm_x: f64, norm_y: f64 },
    TouchStripDialRotate { dial_index: usize, delta: i32 },
    TouchStripDialPress { dial_index: usize, is_down: bool },
    TouchStripSwipe { is_right: bool },
    Tick,
    ConfigChanged { row_idx: usize, change: ConfigChange },
    ButtonClicked { row_idx: usize },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CoreRpcRequest {
    Describe,
    CreateSlot {
        slot_id: u64,
        action_id: String,
    },
    DestroySlot {
        slot_id: u64,
    },
    Dispatch {
        slot_id: u64,
        event: CoreSlotEvent,
        settings: HashMap<String, Value>,
        ctx: CoreDeckCtx,
    },
    ConfigRows {
        slot_id: u64,
        settings: HashMap<String, Value>,
        ctx: CoreDeckCtx,
    },
    Render {
        slot_id: u64,
        width: i32,
        height: i32,
        surface: SlotSurface,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CoreRpcResponse {
    Described {
        actions: Vec<ActionDescriptor>,
    },
    SlotCreated {
        ok: bool,
        tick_interval_ms: Option<u64>,
    },
    Ack,
    Dispatched {
        settings: HashMap<String, Value>,
        commands: Vec<HostCommand>,
        tick_interval_ms: Option<u64>,
    },
    ConfigRows {
        rows: Vec<BridgeConfigRow>,
    },
    Rendered {
        painted: bool,
        width: i32,
        height: i32,
        argb32_b64: String,
    },
    Error {
        message: String,
    },
}

pub struct CoreRpcServer {
    plugin: BallistaCorePlugin,
    slots: HashMap<u64, Box<dyn BallistaAction>>,
}

impl CoreRpcServer {
    pub fn new() -> Self {
        Self {
            plugin: BallistaCorePlugin::new(),
            slots: HashMap::new(),
        }
    }

    pub fn handle(&mut self, req: CoreRpcRequest) -> CoreRpcResponse {
        match req {
            CoreRpcRequest::Describe => CoreRpcResponse::Described {
                actions: self.plugin.actions(),
            },
            CoreRpcRequest::CreateSlot { slot_id, action_id } => {
                if let Some(action) = self.plugin.create_action(&action_id) {
                    let tick_interval_ms = action.tick_interval().map(|d| d.as_millis() as u64);
                    self.slots.insert(slot_id, action);
                    CoreRpcResponse::SlotCreated {
                        ok: true,
                        tick_interval_ms,
                    }
                } else {
                    CoreRpcResponse::SlotCreated {
                        ok: false,
                        tick_interval_ms: None,
                    }
                }
            }
            CoreRpcRequest::DestroySlot { slot_id } => {
                self.slots.remove(&slot_id);
                CoreRpcResponse::Ack
            }
            CoreRpcRequest::Dispatch {
                slot_id,
                event,
                mut settings,
                ctx: deck_ctx,
            } => {
                let Some(action) = self.slots.get_mut(&slot_id) else {
                    return CoreRpcResponse::Error {
                        message: format!("Unknown slot_id {slot_id}"),
                    };
                };
                let mut act_ctx = ActionContext::with_decks(
                    &deck_ctx.slot,
                    &mut settings,
                    &deck_ctx.available_profiles,
                    &deck_ctx.active_profile_name,
                    deck_ctx.current_page_idx,
                    deck_ctx.total_pages,
                    deck_ctx.current_brightness,
                    &deck_ctx.device_key,
                    &deck_ctx.available_decks,
                );
                act_ctx.surface = deck_ctx.surface;
                match event {
                    CoreSlotEvent::Load => action.on_load(&mut act_ctx),
                    CoreSlotEvent::KeyDown => action.on_key_down(&mut act_ctx),
                    CoreSlotEvent::KeyUp => action.on_key_up(&mut act_ctx),
                    CoreSlotEvent::DialRotate { delta } => action.on_dial_rotate(&mut act_ctx, delta),
                    CoreSlotEvent::DialPress => action.on_dial_press(&mut act_ctx),
                    CoreSlotEvent::DialRelease => action.on_dial_release(&mut act_ctx),
                    CoreSlotEvent::TouchTap { norm_x, norm_y } => {
                        action.on_touch_tap(&mut act_ctx, norm_x, norm_y)
                    }
                    CoreSlotEvent::TouchStripDialRotate { dial_index, delta } => {
                        action.on_touch_strip_dial_rotate(&mut act_ctx, dial_index, delta)
                    }
                    CoreSlotEvent::TouchStripDialPress {
                        dial_index,
                        is_down,
                    } => action.on_touch_strip_dial_press(&mut act_ctx, dial_index, is_down),
                    CoreSlotEvent::TouchStripSwipe { is_right } => {
                        action.on_touch_strip_swipe(&mut act_ctx, is_right)
                    }
                    CoreSlotEvent::Tick => action.on_tick(&mut act_ctx),
                    CoreSlotEvent::ConfigChanged { row_idx, change } => {
                        action.on_config_changed(&mut act_ctx, row_idx, change)
                    }
                    CoreSlotEvent::ButtonClicked { row_idx } => {
                        action.on_button_clicked(&mut act_ctx, row_idx)
                    }
                }
                let commands = act_ctx.commands;
                let tick_interval_ms = action.tick_interval().map(|d| d.as_millis() as u64);
                CoreRpcResponse::Dispatched {
                    settings,
                    commands,
                    tick_interval_ms,
                }
            }
            CoreRpcRequest::ConfigRows {
                slot_id,
                settings,
                ctx: deck_ctx,
            } => {
                let Some(action) = self.slots.get(&slot_id) else {
                    return CoreRpcResponse::ConfigRows { rows: Vec::new() };
                };
                let cfg_ctx = ConfigContext {
                    slot: &deck_ctx.slot,
                    surface: deck_ctx.surface,
                    settings: &settings,
                    available_profiles: &deck_ctx.available_profiles,
                    active_profile_name: &deck_ctx.active_profile_name,
                    current_page_idx: deck_ctx.current_page_idx,
                    total_pages: deck_ctx.total_pages,
                    current_brightness: deck_ctx.current_brightness,
                    device_key: &deck_ctx.device_key,
                    available_decks: &deck_ctx.available_decks,
                };
                CoreRpcResponse::ConfigRows {
                    rows: action.config_rows(&cfg_ctx),
                }
            }
            CoreRpcRequest::Render {
                slot_id,
                width,
                height,
                surface,
            } => {
                let iw = width.clamp(16, 1600);
                let ih = height.clamp(16, 1600);
                let Some(action) = self.slots.get(&slot_id) else {
                    return CoreRpcResponse::Rendered {
                        painted: false,
                        width: iw,
                        height: ih,
                        argb32_b64: String::new(),
                    };
                };
                let Ok(mut surf) = cairo::ImageSurface::create(cairo::Format::ARgb32, iw, ih)
                else {
                    return CoreRpcResponse::Rendered {
                        painted: false,
                        width: iw,
                        height: ih,
                        argb32_b64: String::new(),
                    };
                };
                let painted = {
                    let Ok(cr) = cairo::Context::new(&surf) else {
                        return CoreRpcResponse::Rendered {
                            painted: false,
                            width: iw,
                            height: ih,
                            argb32_b64: String::new(),
                        };
                    };
                    action.render_visual_for_surface(&cr, iw as f64, ih as f64, surface)
                };
                if !painted {
                    return CoreRpcResponse::Rendered {
                        painted: false,
                        width: iw,
                        height: ih,
                        argb32_b64: String::new(),
                    };
                }
                surf.flush();
                let stride = surf.stride() as usize;
                let row_bytes = (iw as usize) * 4;
                let Ok(data) = surf.data() else {
                    return CoreRpcResponse::Rendered {
                        painted: false,
                        width: iw,
                        height: ih,
                        argb32_b64: String::new(),
                    };
                };
                let raw: Vec<u8> = if stride == row_bytes {
                    data.to_vec()
                } else {
                    let mut packed = Vec::with_capacity(row_bytes * (ih as usize));
                    for y in 0..(ih as usize) {
                        let start = y * stride;
                        packed.extend_from_slice(&data[start..start + row_bytes]);
                    }
                    packed
                };
                CoreRpcResponse::Rendered {
                    painted: true,
                    width: iw,
                    height: ih,
                    argb32_b64: encode_b64(&raw),
                }
            }
        }
    }
}

pub fn run_rpc_stdio() {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    let mut server = CoreRpcServer::new();
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let resp = match serde_json::from_str::<CoreRpcRequest>(trimmed) {
                    Ok(req) => server.handle(req),
                    Err(e) => CoreRpcResponse::Error {
                        message: format!("Invalid RPC request: {e}"),
                    },
                };
                if let Ok(json) = serde_json::to_string(&resp) {
                    if writeln!(writer, "{json}").is_err() || writer.flush().is_err() {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }
}

pub fn encode_b64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8) | (bytes[i + 2] as u32);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = bytes.len() - i;
    if rem == 1 {
        let n = (bytes[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpc_server_describes_creates_configures_and_renders_core_actions() {
        let mut srv = CoreRpcServer::new();
        let CoreRpcResponse::Described { actions } = srv.handle(CoreRpcRequest::Describe) else {
            panic!("expected Described");
        };
        let visible: Vec<_> = actions.iter().filter(|a| a.show_in_sidebar).collect();
        assert_eq!(visible.len(), 14);
        assert!(actions.iter().any(|a| a.id == "ballista.key_lights"));
        assert!(actions.iter().any(|a| a.id == "ballista.folder_back" && !a.show_in_sidebar));

        // Create and render Key Lights on both Key and Dial surfaces
        let CoreRpcResponse::SlotCreated { ok, .. } = srv.handle(CoreRpcRequest::CreateSlot {
            slot_id: 1,
            action_id: "ballista.key_lights".into(),
        }) else {
            panic!("expected SlotCreated");
        };
        assert!(ok);

        let ctx = CoreDeckCtx {
            slot: "dial_0".into(),
            surface: SlotSurface::Dial,
            available_profiles: vec!["Default".into()],
            active_profile_name: "Default".into(),
            current_page_idx: 0,
            total_pages: 1,
            current_brightness: 80,
            device_key: "TEST".into(),
            available_decks: Vec::new(),
        };
        let CoreRpcResponse::Dispatched { settings, .. } = srv.handle(CoreRpcRequest::Dispatch {
            slot_id: 1,
            event: CoreSlotEvent::Load,
            settings: HashMap::new(),
            ctx: ctx.clone(),
        }) else {
            panic!("expected Dispatched");
        };

        let CoreRpcResponse::ConfigRows { rows } = srv.handle(CoreRpcRequest::ConfigRows {
            slot_id: 1,
            settings,
            ctx,
        }) else {
            panic!("expected ConfigRows");
        };
        assert!(!rows.is_empty());

        let CoreRpcResponse::Rendered {
            painted,
            width,
            height,
            argb32_b64,
        } = srv.handle(CoreRpcRequest::Render {
            slot_id: 1,
            width: 200,
            height: 100,
            surface: SlotSurface::Dial,
        })
        else {
            panic!("expected Rendered");
        };
        assert!(painted);
        assert_eq!((width, height), (200, 100));
        assert!(!argb32_b64.is_empty());

        assert!(matches!(
            srv.handle(CoreRpcRequest::DestroySlot { slot_id: 1 }),
            CoreRpcResponse::Ack
        ));
    }
}
