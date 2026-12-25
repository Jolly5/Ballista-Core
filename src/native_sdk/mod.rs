#![allow(unused_imports)]

pub mod plugin;

pub use plugin::{
    ActionContext, ActionDescriptor, BallistaAction, BallistaPlugin, BrightnessOp, ConfigChange,
    ConfigContext, DeckDeviceInfo, HostCommand, LabelPos, MultiActionStep, PageNav, SlotSurface,
    TargetCaps, BALLISTA_CORE_BASELINE_VERSION, BALLISTA_CORE_MARKET_ID, BALLISTA_CORE_PLUGIN_ID,
    BALLISTA_CORE_PLUGIN_NAME,
};

use std::cell::Cell;

thread_local! {
    static RENDER_HAS_VISIBLE_LABEL: Cell<bool> = const { Cell::new(true) };
}

pub fn with_render_label_visibility<R>(has_visible_label: bool, f: impl FnOnce() -> R) -> R {
    RENDER_HAS_VISIBLE_LABEL.with(|cell| {
        let prev = cell.replace(has_visible_label);
        let res = f();
        cell.set(prev);
        res
    })
}

pub fn current_render_has_visible_label() -> bool {
    RENDER_HAS_VISIBLE_LABEL.with(|cell| cell.get())
}
