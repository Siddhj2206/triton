//! The Date & Time page.

use super::system::{searched, service};
use crate::settings::SystemField as Field;
use crate::settings::blocks::flip;
use crate::settings::blocks::{Elements, Setting, choice, group};
use crate::settings::{SettingsMsg, State};
use crate::state::ShellState;
use triton_engine::ViewContext;
use triton_services::Command;

pub(super) fn body(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let mut page = Elements::new();
    if let Some(time) = &state.system.time {
        let auto = state.prefs.auto_zone;
        let mut rows = Vec::new();
        if time.can_ntp {
            rows.push(
                Setting::new("Set time automatically")
                    .subtitle("From the network")
                    .control(flip(
                        "settings-ntp",
                        time.ntp,
                        service(Command::SetNtp(!time.ntp)),
                        state,
                        ctx,
                    ))
                    .build(state),
            );
        }
        rows.push(
            Setting::new("Set time zone automatically")
                .subtitle("From your location")
                .control(flip(
                    "settings-auto-zone",
                    auto,
                    SettingsMsg::AutoZone(!auto),
                    state,
                    ctx,
                ))
                .build(state),
        );
        let held = time.zone.replace('_', " ");
        if auto {
            rows.push(Setting::new("Time zone").subtitle(held).build(state));
        } else {
            let all = state
                .zones
                .iter()
                .map(|zone| (zone.as_str(), zone.replace('_', " ")));
            rows.push(searched(
                Field::Zone,
                "Time zone",
                held,
                all,
                |zone| service(Command::SetTimezone(zone.to_owned())),
                settings,
                state,
                ctx,
            ));
        }
        page.push(group("", rows, state));
    }
    let twelve = state.prefs.twelve_hour;
    let options = [(false, "24-hour"), (true, "AM / PM")].map(|(value, label)| {
        (
            label.to_owned(),
            value == twelve,
            SettingsMsg::TwelveHour(value),
        )
    });
    let format = Setting::new("Time format")
        .below(choice("settings-time-format", options, state))
        .build(state);
    page.push(group("", [format], state));
    page
}
