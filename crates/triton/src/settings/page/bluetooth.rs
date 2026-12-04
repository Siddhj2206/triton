//! The Bluetooth page.

use crate::settings::blocks::{Elements, Setting, group, host, placeholder};
use crate::state::ShellState;
use crate::surfaces::panel::quick_settings::bluetooth_content;
use triton_design::icon::Icon;
use triton_engine::{ViewContext, row};

pub(super) fn body(state: &ShellState, width: f32, ctx: &mut ViewContext<'_>) -> Elements {
    if !state.system.bluetooth.present {
        return placeholder(Icon::BluetoothDisabled, "No Bluetooth adapter", state);
    }
    let open = state
        .settings
        .as_ref()
        .and_then(|s| s.controls.device.as_deref());
    let (controls, devices) = bluetooth_content(state, open, host(width), ctx);
    let head = Setting::new("Bluetooth")
        .glyph(Icon::Bluetooth)
        .control(row().children(controls))
        .build(state);
    vec![group("", [head], state), devices]
}
