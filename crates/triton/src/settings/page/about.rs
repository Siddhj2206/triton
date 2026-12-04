//! The About page.

use super::system::{line, system};
use crate::settings::SystemField as Field;
use crate::settings::blocks::small;
use crate::settings::blocks::{Elements, Setting, group};
use crate::settings::{State, SystemMsg};
use crate::state::ShellState;
use triton_design::metric::settings as m;
use triton_engine::{ViewContext, col};
use triton_kit::ButtonTone;

// ── About ────────────────────────────────────────────────────────────────────

/// GNOME's About: the device name to edit, then what the machine is.
pub(super) fn body(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let mut pages = Elements::new();
    let host = state.system.host.as_ref();
    if let Some(host) = host {
        let draft = &settings.system;
        let value = draft
            .device
            .clone()
            .unwrap_or_else(|| triton_kit::TextInputState::new(host.name.clone()));
        let mut name =
            col()
                .gap(m::HEADING_GAP)
                .child(line(Field::Device, &value, "Device name", state, ctx));
        if draft
            .device
            .as_ref()
            .is_some_and(|n| n.value.trim() != host.name)
        {
            name = name.child(small(
                "settings-rename-device",
                "Rename",
                ButtonTone::Filled,
                system(SystemMsg::RenameDevice),
                state,
                ctx,
            ));
        }
        let row = Setting::new("Device name")
            .subtitle(format!("Seen on the network as {}", host.hostname))
            .below(name)
            .build(state);
        pages.push(group("", [row], state));
    }
    let mut facts: Vec<(&str, String)> = Vec::new();
    if let Some(host) = host {
        let known = [
            ("Hardware model", &host.model),
            ("Operating system", &host.system),
            ("Firmware version", &host.firmware),
            ("Kernel version", &host.kernel),
        ];
        for (name, value) in known {
            if let Some(value) = value {
                facts.push((name, value.clone()));
            }
        }
    }
    facts.extend([
        ("Triton", env!("CARGO_PKG_VERSION").to_owned()),
        ("Compositor", "niri".to_owned()),
        ("Settings file", "~/.config/triton/config.kdl".to_owned()),
    ]);
    let rows = facts
        .into_iter()
        .map(|(name, value)| Setting::new(name).subtitle(value).build(state));
    pages.push(group("System", rows, state));
    pages
}
