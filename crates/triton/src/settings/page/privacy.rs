//! The Privacy & Security page.

use crate::housekeeping::PURGE_DAYS;
use crate::prefs::LOCK_DELAYS;
use crate::settings::SettingsMsg;
use crate::settings::blocks::flip;
use crate::settings::blocks::{Elements, Setting, choice, group};
use crate::shell::{Privacy, ShellMessage};
use crate::state::ShellState;
use triton_design::icon::Icon;
use triton_engine::{Element, ViewContext};

// ── Privacy ──────────────────────────────────────────────────────────────────

pub(super) fn body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let set = |choice| SettingsMsg::Privacy(choice);
    let mut lock = vec![
        Setting::new("Automatic screen lock")
            .glyph(Icon::Lock)
            .subtitle("Lock after the screen turns off")
            .control(flip(
                "settings-auto-lock",
                state.prefs.auto_lock,
                set(Privacy::AutoLock(!state.prefs.auto_lock)),
                state,
                ctx,
            ))
            .build(state),
    ];
    if state.prefs.auto_lock {
        let delays = LOCK_DELAYS.map(|seconds| {
            let label = match seconds {
                0 => "Instant".to_owned(),
                s if s < 60 => format!("{s} s"),
                s => format!("{} min", s / 60),
            };
            let to = set(Privacy::LockDelay(seconds));
            (label, state.prefs.lock_delay == seconds, to)
        });
        lock.push(
            Setting::new("Lock delay")
                .below(choice("settings-lock-delay", delays, state))
                .build(state),
        );
    }
    lock.push(
        Setting::new("Lock on suspend")
            .control(flip(
                "settings-lock-suspend",
                state.prefs.lock_on_suspend,
                set(Privacy::LockOnSuspend(!state.prefs.lock_on_suspend)),
                state,
                ctx,
            ))
            .build(state),
    );
    vec![group("Screen lock", lock, state), purge(state, ctx)]
}

/// GNOME's Trash & Temporary Files, done by the shell's housekeeping.
fn purge(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let set = |choice| SettingsMsg::Privacy(choice);
    let held = state.prefs.purge;
    let mut rows = vec![
        Setting::new("Empty trash automatically")
            .glyph(Icon::DeleteSweep)
            .subtitle("Trash can hold personal or sensitive files")
            .control(flip(
                "settings-purge-trash",
                held.trash,
                set(Privacy::EmptyTrash(!held.trash)),
                state,
                ctx,
            ))
            .build(state),
        Setting::new("Delete temporary files automatically")
            .control(flip(
                "settings-purge-temp",
                held.temp,
                set(Privacy::DeleteTempFiles(!held.temp)),
                state,
                ctx,
            ))
            .build(state),
    ];
    if held.trash || held.temp {
        let ages = PURGE_DAYS.map(|days| {
            let label = match days {
                0 => "1 hour".to_owned(),
                1 => "1 day".to_owned(),
                d => format!("{d} days"),
            };
            (
                label,
                held.after_days == days,
                set(Privacy::DeleteAfter(days)),
            )
        });
        rows.push(
            Setting::new("Delete after")
                .below(choice("settings-purge-after", ages, state))
                .build(state),
        );
    }
    group("Trash & temporary files", rows, state)
}
