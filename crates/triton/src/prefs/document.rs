//! JSON representation of preferences. A malformed field falls back independently.
//! Save merges only changes into the latest on-disk document, preserving unknown
//! keys and edits made by another writer since the last load.
use super::*;
use serde::{Deserialize, Serialize};

fn tolerant<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned + Default>(
    d: D,
) -> Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(d)?).unwrap_or_default())
}

macro_rules! sections {
    ($($name:ident: $section:ident { $($field:ident:$ty:ty),* $(,)? })*) => {
        #[derive(Default,Serialize,Deserialize)]
        #[serde(default)]
        pub(super) struct Document {
            $(#[serde(deserialize_with="tolerant")] $name:$section,)*
            #[serde(flatten)] extra:Map<String,Value>,
        }
        $(
            #[derive(Default,Serialize,Deserialize)]
            #[serde(default)]
            struct $section {
                $(#[serde(deserialize_with="tolerant")] $field:Option<$ty>,)*
                #[serde(flatten)] extra:Map<String,Value>,
            }
        )*
    };
}

sections! {
    appearance: Appearance {
        mode: String,
        accent: String,
        reduce_motion: bool,
        schedule: String,
        light_at: u16,
        dark_at: u16,
    }
    display: Display {
        rotation_lock: bool,
        night_light: bool,
        night_light_schedule: String,
        night_light_from: u16,
        night_light_to: u16,
        night_light_temperature: u32,
    }
    bar: Bar {
        mode: String,
        reveal_delay: u64,
        key_hints: bool,
        layout: String,
        show_cpu: bool,
        show_cpu_temperature: bool,
        show_memory: bool,
        show_gpu: bool,
        show_network: bool,
        show_disk: bool,
    }
    quick_settings: QuickSettings {
        tiles: String,
    }
    power: Power {
        suspend_on_battery: u32,
        suspend_plugged_in: u32,
        screen_off_locked_on_battery: u32,
        screen_off_locked_plugged_in: u32,
        dim_after: u32,
        blank_after: u32,
        lid_close: String,
        saver_on_low_battery: bool,
    }
    lock: Lock {
        auto_lock: bool,
        lock_delay: u32,
        lock_on_suspend: bool,
        lock_notifications: bool,
    }
    housekeeping: Housekeeping {
        empty_trash: bool,
        delete_temp_files: bool,
        delete_after_days: u32,
    }
    clock: Clock {
        format: String,
        auto_zone: bool,
    }
    sounds: Sounds {
        over_amplify: bool,
        notifications: bool,
        volume_change: bool,
        charger: bool,
        low_battery: bool,
    }
    settings: Settings {
        page: String,
    }
    awake: Awake {
        caffeinate: String,
        until: i64,
        with_lid_closed: bool,
    }
}

impl From<&Prefs> for Document {
    fn from(prefs: &Prefs) -> Self {
        let mode = match prefs.variant {
            Variant::Dark => "dark",
            Variant::Light => "light",
        };
        let bar = match prefs.bar_mode {
            BarMode::Autohide => "autohide",
            BarMode::Pinned => "pinned",
            BarMode::Hidden => "hidden",
        };
        let delay = u64::try_from(prefs.reveal_delay.as_millis()).unwrap_or(120);
        let (schedule, from, to) = match prefs.theme_schedule {
            Schedule::Off => ("off", 7 * 60, 19 * 60),
            Schedule::Sun => ("sun", 7 * 60, 19 * 60),
            Schedule::Times { from, to } => ("times", from, to),
        };
        let (night, night_from, night_to) = match prefs.night_schedule {
            Schedule::Off => ("always", 20 * 60, 6 * 60),
            Schedule::Sun => ("sun", 20 * 60, 6 * 60),
            Schedule::Times { from, to } => ("times", to, from),
        };
        let (caffeinate, until) = match prefs.keep_awake {
            Timed::Off => ("off", 0),
            Timed::On => ("on", 0),
            Timed::Until(end) => ("until", end),
        };
        let lid = if prefs.lid_suspends {
            "suspend"
        } else {
            "nothing"
        };
        Self {
            appearance: Appearance {
                mode: Some((mode).to_owned()),
                accent: Some(accent_text(prefs.accent)),
                reduce_motion: Some(prefs.reduce_motion),
                schedule: Some((schedule).to_owned()),
                light_at: Some(from),
                dark_at: Some(to),
                ..Default::default()
            },
            display: Display {
                rotation_lock: Some(prefs.rotation_lock),
                night_light: Some(prefs.night_light),
                night_light_schedule: Some((night).to_owned()),
                night_light_from: Some(night_from),
                night_light_to: Some(night_to),
                night_light_temperature: Some(prefs.night_temperature),
                ..Default::default()
            },
            bar: Bar {
                mode: Some((bar).to_owned()),
                reveal_delay: Some(delay),
                key_hints: Some(prefs.key_hints),
                layout: Some(prefs.bar_layout.text()),
                show_cpu: Some(prefs.bar_stats.cpu),
                show_cpu_temperature: Some(prefs.bar_stats.cpu_temp),
                show_memory: Some(prefs.bar_stats.memory),
                show_gpu: Some(prefs.bar_stats.gpu),
                show_network: Some(prefs.bar_stats.network),
                show_disk: Some(prefs.bar_stats.disk),
                ..Default::default()
            },
            quick_settings: QuickSettings {
                tiles: Some(prefs.qs_tiles.text()),
                ..Default::default()
            },
            power: Power {
                suspend_on_battery: Some(prefs.suspend.battery),
                suspend_plugged_in: Some(prefs.suspend.mains),
                screen_off_locked_on_battery: Some(prefs.locked_off.battery),
                screen_off_locked_plugged_in: Some(prefs.locked_off.mains),
                dim_after: Some(prefs.dim_after),
                blank_after: Some(prefs.blank_after),
                lid_close: Some((lid).to_owned()),
                saver_on_low_battery: Some(prefs.low_battery_saver),
                ..Default::default()
            },
            lock: Lock {
                auto_lock: Some(prefs.auto_lock),
                lock_delay: Some(prefs.lock_delay),
                lock_on_suspend: Some(prefs.lock_on_suspend),
                lock_notifications: Some(prefs.lock_notifications),
                ..Default::default()
            },
            housekeeping: Housekeeping {
                empty_trash: Some(prefs.purge.trash),
                delete_temp_files: Some(prefs.purge.temp),
                delete_after_days: Some(prefs.purge.after_days),
                ..Default::default()
            },
            clock: Clock {
                format: Some((if prefs.twelve_hour { "12h" } else { "24h" }).to_owned()),
                auto_zone: Some(prefs.auto_zone),
                ..Default::default()
            },
            sounds: Sounds {
                over_amplify: Some(prefs.over_amplify),
                notifications: Some(prefs.sounds.notifications),
                volume_change: Some(prefs.sounds.volume),
                charger: Some(prefs.sounds.charger),
                low_battery: Some(prefs.sounds.low_battery),
                ..Default::default()
            },
            settings: Settings {
                page: Some((prefs.settings_page.name()).to_owned()),
                ..Default::default()
            },
            awake: Awake {
                caffeinate: Some((caffeinate).to_owned()),
                until: Some(until),
                with_lid_closed: Some(prefs.keep_awake_lid),
                ..Default::default()
            },
            ..Self::default()
        }
    }
}

fn clock(value: Option<u16>, fallback: u16) -> u16 {
    value.filter(|m| *m < 24 * 60).unwrap_or(fallback)
}

impl Document {
    pub(super) fn into_prefs(self) -> Prefs {
        let mut prefs = Prefs::default();
        if let Some(v) = self.appearance.reduce_motion {
            prefs.reduce_motion = v;
        }
        if let Some(v) = self.display.rotation_lock {
            prefs.rotation_lock = v;
        }
        if let Some(v) = self.display.night_light {
            prefs.night_light = v;
        }
        if let Some(k) = self.display.night_light_temperature {
            prefs.night_temperature = k.clamp(NIGHT_KELVIN.0, NIGHT_KELVIN.1);
        }
        if let Some(v) = self.bar.key_hints {
            prefs.key_hints = v;
        }
        if let Some(v) = self.bar.show_cpu {
            prefs.bar_stats.cpu = v;
        }
        if let Some(v) = self.bar.show_cpu_temperature {
            prefs.bar_stats.cpu_temp = v;
        }
        if let Some(v) = self.bar.show_memory {
            prefs.bar_stats.memory = v;
        }
        if let Some(v) = self.bar.show_gpu {
            prefs.bar_stats.gpu = v;
        }
        if let Some(v) = self.bar.show_network {
            prefs.bar_stats.network = v;
        }
        if let Some(v) = self.bar.show_disk {
            prefs.bar_stats.disk = v;
        }
        if let Some(v) = self
            .power
            .suspend_on_battery
            .filter(|n| SUSPEND_CHOICES.contains(n))
        {
            prefs.suspend.battery = v;
        }
        if let Some(v) = self
            .power
            .suspend_plugged_in
            .filter(|n| SUSPEND_CHOICES.contains(n))
        {
            prefs.suspend.mains = v;
        }
        if let Some(v) = self
            .power
            .screen_off_locked_on_battery
            .filter(|n| LOCKED_OFF_CHOICES.contains(n))
        {
            prefs.locked_off.battery = v;
        }
        if let Some(v) = self
            .power
            .screen_off_locked_plugged_in
            .filter(|n| LOCKED_OFF_CHOICES.contains(n))
        {
            prefs.locked_off.mains = v;
        }
        if let Some(v) = self.power.dim_after.filter(|n| DIM_CHOICES.contains(n)) {
            prefs.dim_after = v;
        }
        if let Some(v) = self.power.blank_after.filter(|n| BLANK_CHOICES.contains(n)) {
            prefs.blank_after = v;
        }
        if let Some(v) = self.power.saver_on_low_battery {
            prefs.low_battery_saver = v;
        }
        if let Some(v) = self.lock.auto_lock {
            prefs.auto_lock = v;
        }
        if let Some(v) = self.lock.lock_delay.filter(|n| LOCK_DELAYS.contains(n)) {
            prefs.lock_delay = v;
        }
        if let Some(v) = self.lock.lock_on_suspend {
            prefs.lock_on_suspend = v;
        }
        if let Some(v) = self.lock.lock_notifications {
            prefs.lock_notifications = v;
        }
        if let Some(v) = self.housekeeping.empty_trash {
            prefs.purge.trash = v;
        }
        if let Some(v) = self.housekeeping.delete_temp_files {
            prefs.purge.temp = v;
        }
        if let Some(v) = self
            .housekeeping
            .delete_after_days
            .filter(|n| crate::housekeeping::PURGE_DAYS.contains(n))
        {
            prefs.purge.after_days = v;
        }
        if let Some(v) = self.clock.auto_zone {
            prefs.auto_zone = v;
        }
        if let Some(v) = self.sounds.over_amplify {
            prefs.over_amplify = v;
        }
        if let Some(v) = self.sounds.notifications {
            prefs.sounds.notifications = v;
        }
        if let Some(v) = self.sounds.volume_change {
            prefs.sounds.volume = v;
        }
        if let Some(v) = self.sounds.charger {
            prefs.sounds.charger = v;
        }
        if let Some(v) = self.sounds.low_battery {
            prefs.sounds.low_battery = v;
        }
        if let Some(v) = self.awake.with_lid_closed {
            prefs.keep_awake_lid = v;
        }

        match self.appearance.mode.as_deref() {
            Some("dark") => prefs.variant = Variant::Dark,
            Some("light") => prefs.variant = Variant::Light,
            _ => {}
        }
        if let Some(accent) = self.appearance.accent.as_deref().and_then(parse_accent) {
            prefs.accent = accent;
        }
        match self.bar.mode.as_deref() {
            Some("autohide") => prefs.bar_mode = BarMode::Autohide,
            Some("pinned") => prefs.bar_mode = BarMode::Pinned,
            Some("hidden") => prefs.bar_mode = BarMode::Hidden,
            _ => {}
        }
        if let Some(ms) = self.bar.reveal_delay.filter(|ms| *ms <= 2000) {
            prefs.reveal_delay = Duration::from_millis(ms);
        }
        if let Some(layout) = self
            .bar
            .layout
            .as_deref()
            .and_then(crate::surfaces::bar_layout::BarLayout::parse)
        {
            prefs.bar_layout = layout;
        }
        if let Some(tiles) = self.quick_settings.tiles {
            prefs.qs_tiles = crate::surfaces::panel::quick_settings::Tiles::parse(&tiles);
        }
        match self.power.lid_close.as_deref() {
            Some("suspend") => prefs.lid_suspends = true,
            Some("nothing") => prefs.lid_suspends = false,
            _ => {}
        }
        prefs.theme_schedule = match self.appearance.schedule.as_deref() {
            Some("sun") => Schedule::Sun,
            Some("times") => Schedule::Times {
                from: clock(self.appearance.light_at, 420),
                to: clock(self.appearance.dark_at, 1140),
            },
            _ => Schedule::Off,
        };
        prefs.night_schedule = match self.display.night_light_schedule.as_deref() {
            Some("always") => Schedule::Off,
            Some("times") => Schedule::Times {
                from: clock(self.display.night_light_to, 360),
                to: clock(self.display.night_light_from, 1200),
            },
            _ => Schedule::Sun,
        };
        if let Some(format) = self.clock.format {
            prefs.twelve_hour = format == "12h";
        }
        if let Some(page) = self.settings.page.as_deref().and_then(Page::from_name) {
            prefs.settings_page = page;
        }
        prefs.keep_awake = match (self.awake.caffeinate.as_deref(), self.awake.until) {
            (Some("on"), _) => Timed::On,
            (Some("until"), Some(end)) => Timed::Until(end),
            _ => Timed::Off,
        };
        prefs
    }
    pub(super) fn merge(self, root: &mut Map<String, Value>, held: Option<&Prefs>) {
        let old = held.map(|p| serde_json::json!(Document::from(p)));
        let Value::Object(sections) = serde_json::json!(self) else {
            unreachable!()
        };
        for (section, values) in sections {
            let Value::Object(entries) = values else {
                continue;
            };
            for (key, value) in entries {
                let write = match &old {
                    Some(previous) => previous[&section][&key] != value,
                    None => json_val(root, &section, &key).is_none(),
                };
                if write {
                    json_set(root, &section, &key, value);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_values_are_local_and_unknown_keys_survive_updates() {
        let mut root=serde_json::json!({
            "display":{"night_light_temperature":99999,"night_light":true,"rotation_lock":"bad","extra":[1,2]},
            "bar":false,"foreign":{"other":42}
        }).as_object().unwrap().clone();
        let held = Prefs::from_json_map(&root);
        assert_eq!(held.night_temperature, NIGHT_KELVIN.1);
        assert!(held.night_light);
        assert_eq!(held.rotation_lock, Prefs::default().rotation_lock);
        let mut next = held;
        next.night_light = false;
        root["display"]["night_light_temperature"] = Value::from(2800);
        Document::from(&next).merge(&mut root, Some(&held));
        assert_eq!(
            root["display"],
            serde_json::json!({"night_light_temperature":2800,"night_light":false,"rotation_lock":"bad","extra":[1,2]})
        );
        assert_eq!(root["foreign"]["other"], 42);
        assert_eq!(root["bar"], false);
    }
}
