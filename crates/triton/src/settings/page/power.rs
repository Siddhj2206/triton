//! The Power page.

use crate::niri::input::PowerKey;
use crate::prefs::{BLANK_CHOICES, DIM_CHOICES, LOCKED_OFF_CHOICES, SUSPEND_CHOICES, SuspendAfter};
use crate::settings::SettingsMsg;
use crate::settings::blocks::{Elements, Setting, choice, group, send, toggle};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_design::icon::Icon;
use triton_engine::{Element, NodeKey, ViewContext};
use triton_services::PowerProfile;

pub(super) fn body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let power = &state.system.power;
    let mut page = Elements::new();
    if let Some(battery) = &power.battery {
        let mut charge = format!("{}%", battery.percent);
        if battery.charging {
            charge.push_str(" · charging");
        }
        if let Some(minutes) = battery.seconds_left.map(|s| s.div_ceil(60)) {
            let (hours, minutes) = (minutes / 60, minutes % 60);
            let until = if battery.charging {
                "until full"
            } else {
                "left"
            };
            charge.push_str(&format!(" · {hours} h {minutes:02} min {until}"));
        }
        let row = Setting::new("Battery")
            .glyph(Icon::BatteryFull)
            .subtitle(charge)
            .build(state);
        let mut rows = vec![row];
        if let Some(held) = power.charge_limit {
            rows.push(charge_limit(held, state));
        }
        if let Some(action) = power.critical_action.as_deref() {
            rows.push(critical_action(action, state));
        }
        page.push(group("", rows, state));
    }
    let rows: Elements = power
        .profiles
        .iter()
        .map(|&profile| profile_row(profile, power.active_profile == Some(profile), state))
        .collect();
    let mut rows = rows;
    if power.battery.is_some() && power.profiles.contains(&PowerProfile::PowerSaver) {
        rows.push(low_battery_saver(state, ctx));
    }
    if !rows.is_empty() {
        page.push(group("Power mode", rows, state));
    }
    if !state.system.kept_awake.is_empty() {
        page.push(kept_awake(state));
    }
    page.push(screen_idle(state));
    page.push(suspend(state));
    page.push(buttons(state));
    page
}

/// GNOME's Automatic Power Saver, and why power saver is on while it holds.
fn low_battery_saver(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let on = state.prefs.low_battery_saver;
    let subtitle = if state.system.power.saver_held {
        "On because the battery is low; the mode before comes back once it charges"
    } else {
        "Turn on power saver when the battery is low"
    };
    Setting::new("Automatic power saver")
        .subtitle(subtitle)
        .control(toggle(
            "settings-low-battery-saver",
            on,
            send(SettingsMsg::LowBatterySaver(!on)),
            state,
            ctx,
        ))
        .build(state)
}

/// What `UPower` does when the battery runs out, set by the system.
fn critical_action(action: &str, state: &ShellState) -> Element<ShellMessage> {
    let does = match action {
        "PowerOff" => "Power off",
        "Hibernate" => "Hibernate",
        "HybridSleep" => "Hybrid sleep",
        "Suspend" => "Suspend",
        other => other,
    };
    Setting::new("When the battery is nearly empty")
        .subtitle(format!("{does}, as the system's power settings say"))
        .build(state)
}

/// Programs holding off sleep or the screen turning off, as they told logind.
fn kept_awake(state: &ShellState) -> Element<ShellMessage> {
    let rows: Elements = state
        .system
        .kept_awake
        .iter()
        .map(|inhibitor| {
            Setting::new(inhibitor.who.as_str())
                .subtitle(inhibitor.why.as_str())
                .build(state)
        })
        .collect();
    group("Kept awake by", rows, state)
}

/// Stopping short of full wears the battery less.
fn charge_limit(held: u8, state: &ShellState) -> Element<ShellMessage> {
    let options = [80, 90, 100].map(|percent| {
        let label = if percent == 100 {
            "Full".to_owned()
        } else {
            format!("{percent}%")
        };
        let msg = SettingsMsg::ChargeLimit(percent);
        (label, percent == held, msg)
    });
    Setting::new("Charge limit")
        .subtitle("Preserve battery health")
        .below(choice("settings-charge-limit", options, state))
        .build(state)
}

fn profile_row(profile: PowerProfile, active: bool, state: &ShellState) -> Element<ShellMessage> {
    let (title, about) = match profile {
        PowerProfile::PowerSaver => ("Power saver", "Longer battery life, lower performance"),
        PowerProfile::Balanced => ("Balanced", "Standard performance"),
        PowerProfile::Performance => ("Performance", "Higher performance, more power use"),
    };
    let glyph = if active {
        Icon::CheckCircle
    } else {
        Icon::Bolt
    };
    Setting::new(title)
        .glyph(glyph)
        .subtitle(about)
        .selected(active)
        .on_click(
            NodeKey::named(&format!("settings-profile-{title}")),
            SettingsMsg::PowerProfile(profile),
        )
        .build(state)
}

/// How long idle before the screen dims, and before it locks and goes off.
fn screen_idle(state: &ShellState) -> Element<ShellMessage> {
    let label = |minutes: u32| match minutes {
        0 => "Never".to_owned(),
        m => format!("{m} min"),
    };
    let (dim, blank) = (state.prefs.dim_after, state.prefs.blank_after);
    let mut rows = Elements::new();
    if state.system.brightness.is_some() {
        let options = DIM_CHOICES.map(|m| (label(m), m == dim, SettingsMsg::Idle(m, blank)));
        let row = Setting::new("Dim screen").below(choice("settings-dim", options, state));
        rows.push(row.build(state));
    }
    let options = BLANK_CHOICES.map(|m| (label(m), m == blank, SettingsMsg::Idle(dim, m)));
    let mut row = Setting::new("Turn off screen").below(choice("settings-blank", options, state));
    if state.prefs.auto_lock && state.prefs.lock_delay == 0 {
        row = row.subtitle("Also locks the screen");
    }
    rows.push(row.build(state));
    // Sooner once locked, as dux-shell's post-lock monitor timeout.
    let held = state.prefs.locked_off;
    let soon = |minutes: u32| match minutes {
        0 => "As usual".to_owned(),
        m => format!("{m} min"),
    };
    let options = |wanted: u32, with: fn(SuspendAfter, u32) -> SuspendAfter| {
        LOCKED_OFF_CHOICES.map(|m| (soon(m), m == wanted, SettingsMsg::LockedOff(with(held, m))))
    };
    if state.system.power.battery.is_some() {
        let on_battery = options(held.battery, |after, battery| SuspendAfter {
            battery,
            ..after
        });
        let row = Setting::new("Screen off once locked, on battery").below(choice(
            "settings-locked-off-battery",
            on_battery,
            state,
        ));
        rows.push(row.build(state));
    }
    let plugged_in = options(held.mains, |after, mains| SuspendAfter { mains, ..after });
    let title = if state.system.power.battery.is_some() {
        "Screen off once locked, plugged in"
    } else {
        "Screen off once locked"
    };
    let row = Setting::new(title).below(choice("settings-locked-off-mains", plugged_in, state));
    rows.push(row.build(state));
    group("When idle", rows, state)
}

/// The lid, where there is a battery to speak of one, and the power key.
fn buttons(state: &ShellState) -> Element<ShellMessage> {
    let mut rows = Elements::new();
    if state.system.power.battery.is_some() {
        let held = state.prefs.lid_suspends;
        let options = [(true, "Suspend"), (false, "Do nothing")]
            .map(|(on, label)| (label.to_owned(), on == held, SettingsMsg::LidSuspends(on)));
        let row = Setting::new("Lid close").below(choice("settings-lid", options, state));
        rows.push(row.build(state));
    }
    let held = state.input.power_key;
    let options = [
        (PowerKey::Suspend, "Suspend"),
        (PowerKey::Menu, "Power menu"),
        (PowerKey::Nothing, "Do nothing"),
    ]
    .map(|(key, label)| (label.to_owned(), key == held, SettingsMsg::PowerKey(key)));
    let row = Setting::new("Power button").below(choice("settings-power-key", options, state));
    rows.push(row.build(state));
    group("Buttons", rows, state)
}

/// How long idle before suspending, on battery and plugged in.
fn suspend(state: &ShellState) -> Element<ShellMessage> {
    let held = state.prefs.suspend;
    let options = |wanted: u32, with: fn(SuspendAfter, u32) -> SuspendAfter| {
        SUSPEND_CHOICES.map(|minutes| {
            let label = match minutes {
                0 => "Never".to_owned(),
                60 => "1 hour".to_owned(),
                m => format!("{m} min"),
            };
            let msg = SettingsMsg::SuspendAfter(with(held, minutes));
            (label, minutes == wanted, msg)
        })
    };
    let mut rows = Vec::new();
    if state.system.power.battery.is_some() {
        let on_battery = options(held.battery, |after, battery| SuspendAfter {
            battery,
            ..after
        });
        let row =
            Setting::new("On battery").below(choice("settings-suspend-battery", on_battery, state));
        rows.push(row.build(state));
    }
    let plugged_in = options(held.mains, |after, mains| SuspendAfter { mains, ..after });
    let row = Setting::new("Plugged in").below(choice("settings-suspend-mains", plugged_in, state));
    rows.push(row.build(state));
    group("Suspend when idle", rows, state)
}
