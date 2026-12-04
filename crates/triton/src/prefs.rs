//! What the user chose in Settings and elsewhere, kept in
//! `triton/config.kdl`. Only the values the shell knows are written; the rest of
//! the file, comments included, is left as it is.

use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use kdl::{KdlDocument, KdlNode, KdlValue};
use tracing::warn;
use triton_design::color::{Color, Variant};

use crate::schedule::Schedule;
use crate::settings::Page;
use crate::state::{BarMode, BarStats};
use crate::util::fs_util;

/// Where the theme's colours come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Accent {
    #[default]
    Wallpaper,
    /// A scheme grown from this `0xRRGGBB`.
    Seed(u32),
}

/// The seed colours offered beside "From wallpaper".
pub const ACCENTS: [(&str, u32); 5] = [
    ("Planet", 0x2458C8),
    ("Hull", 0xD8DEE8),
    ("Rock", 0xC0552A),
    ("Shadow", 0x1B2A4A),
    ("Haze", 0x4FA3A5),
];

/// The reveal delays on offer, in milliseconds.
pub const REVEAL_DELAYS: [u64; 4] = [0, 120, 250, 500];

/// The idle times before suspending on offer, in minutes; 0 is never.
pub const SUSPEND_CHOICES: [u32; 4] = [0, 15, 30, 60];

/// The idle times before dimming and blanking on offer, in minutes.
pub const DIM_CHOICES: [u32; 4] = [0, 1, 2, 4];
pub const BLANK_CHOICES: [u32; 5] = [0, 2, 5, 10, 15];
/// Minutes idle on the lock screen before its screens go off; 0 leaves them to
/// the usual blanking.
pub const LOCKED_OFF_CHOICES: [u32; 5] = [0, 1, 2, 5, 10];

/// How long after the screen turns off it locks, in seconds, on offer.
pub const LOCK_DELAYS: [u32; 5] = [0, 30, 60, 120, 300];

/// The warmest and coolest night light, in kelvin.
pub const NIGHT_KELVIN: (u32, u32) = (1700, 4700);

/// How long idle before the machine suspends, in minutes; 0 is never.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuspendAfter {
    pub battery: u32,
    pub mains: u32,
}

impl Default for SuspendAfter {
    fn default() -> Self {
        Self {
            battery: 15,
            mains: 0,
        }
    }
}

pub(crate) fn seed_color(seed: u32) -> Color {
    let [_, r, g, b] = seed.to_be_bytes();
    Color::from_rgb8(r, g, b)
}

fn parse_accent(text: &str) -> Option<Accent> {
    if text == "wallpaper" {
        return Some(Accent::Wallpaper);
    }
    let hex = text.strip_prefix('#').filter(|h| h.len() == 6)?;
    u32::from_str_radix(hex, 16).ok().map(Accent::Seed)
}

fn accent_text(accent: Accent) -> String {
    match accent {
        Accent::Wallpaper => "wallpaper".to_owned(),
        Accent::Seed(seed) => format!("#{seed:06X}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefs {
    pub variant: Variant,
    pub accent: Accent,
    pub reduce_motion: bool,
    pub bar_mode: BarMode,
    pub reveal_delay: Duration,
    /// The strip that says what a keyboard surface's keys do.
    pub key_hints: bool,
    pub bar_stats: BarStats,
    /// What the bar holds, and where.
    pub bar_layout: crate::surfaces::bar_layout::BarLayout,
    /// The tiles Quick Settings shows, and their order.
    pub qs_tiles: crate::surfaces::panel::quick_settings::Tiles,
    pub suspend: SuspendAfter,
    /// Minutes idle before dimming, and before locking with the screens off.
    pub dim_after: u32,
    pub blank_after: u32,
    pub lid_suspends: bool,
    /// The built-in screen keeps its turn whichever way the machine is held.
    pub rotation_lock: bool,
    /// Power saver while the battery is low, as GNOME's Automatic Power Saver.
    pub low_battery_saver: bool,
    /// Screens off this soon once locked, on battery and plugged in, as
    /// dux-shell's post-lock monitor timeout.
    pub locked_off: SuspendAfter,
    /// When light and dark swap by themselves.
    pub theme_schedule: Schedule,
    /// Whether night light was left on; the compositor forgets.
    pub night_light: bool,
    /// When night light is warm while it is on; `Times` is day between `from`
    /// and `to`. `Off` is warm around the clock.
    pub night_schedule: Schedule,
    pub night_temperature: u32,
    /// Lock after the screen turns off, and how long after, in seconds.
    pub auto_lock: bool,
    pub lock_delay: u32,
    pub lock_on_suspend: bool,
    pub lock_notifications: bool,
    /// Old trash and temporary files deleted by themselves.
    pub purge: crate::housekeeping::Purge,
    pub twelve_hour: bool,
    /// Keep the time zone where the machine is.
    pub auto_zone: bool,
    /// Let the volume go past 100 %, to [`AMPLIFIED`].
    pub over_amplify: bool,
    /// The Settings page last open, where Settings opens again, as GNOME's.
    pub settings_page: Page,
    /// Caffeinate, which outlasts a restart as dux-shell's keep awake does.
    pub keep_awake: Timed,
    /// Caffeinate also keeps the machine up with the lid closed.
    pub keep_awake_lid: bool,
    /// Which event sounds play.
    pub sounds: crate::sounds::Sounds,
}

/// Something on until turned off, or until a moment (Unix seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Timed {
    #[default]
    Off,
    On,
    Until(i64),
}

impl Timed {
    pub const fn on(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Off once `now` (Unix seconds) has reached its end.
    #[must_use]
    pub const fn at(self, now: i64) -> Self {
        match self {
            Self::Until(end) if end <= now => Self::Off,
            other => other,
        }
    }
}

/// The loudest volume over-amplification allows, in percent, as GNOME's.
pub const AMPLIFIED: u8 = 150;

impl Default for Prefs {
    fn default() -> Self {
        Self {
            variant: Variant::Dark,
            accent: Accent::Wallpaper,
            reduce_motion: false,
            bar_mode: BarMode::default(),
            reveal_delay: Duration::from_millis(REVEAL_DELAYS[1]),
            key_hints: true,
            bar_stats: BarStats::default(),
            bar_layout: crate::surfaces::bar_layout::BarLayout::default(),
            qs_tiles: crate::surfaces::panel::quick_settings::Tiles::default(),
            suspend: SuspendAfter::default(),
            dim_after: 4,
            blank_after: 5,
            lid_suspends: true,
            rotation_lock: false,
            low_battery_saver: true,
            locked_off: SuspendAfter {
                battery: 5,
                mains: 1,
            },
            theme_schedule: Schedule::Off,
            night_light: false,
            night_schedule: Schedule::Sun,
            night_temperature: 2700,
            auto_lock: true,
            lock_delay: 0,
            lock_on_suspend: true,
            lock_notifications: true,
            purge: crate::housekeeping::Purge::default(),
            twelve_hour: false,
            over_amplify: false,
            auto_zone: false,
            settings_page: Page::Appearance,
            keep_awake: Timed::Off,
            keep_awake_lid: false,
            sounds: crate::sounds::Sounds::default(),
        }
    }
}

fn value<'a>(doc: &'a KdlDocument, section: &str, key: &str) -> Option<&'a KdlValue> {
    doc.get(section)?.children()?.get(key)?.get(0)
}

fn set(doc: &mut KdlDocument, section: &str, key: &str, wanted: KdlValue) {
    if doc.get(section).is_none() {
        // Parsed rather than built, so that it is laid out like a hand's work.
        let Ok(node) = KdlNode::parse(&format!("{section} {{\n}}\n")) else {
            return;
        };
        doc.nodes_mut().push(node);
    }
    let Some(node) = doc.get_mut(section) else {
        return;
    };
    let spelled = wanted.to_string();
    let children = node.ensure_children();
    if let Some(entry) = children.get_mut(key).and_then(|c| c.entry_mut(0)) {
        if *entry.value() != wanted {
            entry.set_value(wanted);
            // The old spelling would otherwise be written back.
            if let Some(format) = entry.format_mut() {
                format.value_repr = spelled;
            }
        }
    } else if let Ok(child) = KdlNode::parse(&format!("    {key} {spelled}\n")) {
        children.nodes_mut().push(child);
    }
}

impl Prefs {
    /// What `path` holds, or `None` when it is there and cannot be read.
    pub fn reload(path: &Path) -> Option<Self> {
        read(path).ok().map(|_| Self::load(path))
    }

    /// What `path` holds over the defaults. A missing or broken file, or a
    /// value that makes no sense, leaves the default.
    pub fn load(path: &Path) -> Self {
        let mut prefs = Self::default();
        let Some(doc) = read(path).ok().flatten() else {
            return prefs;
        };
        let text = |section, key| value(&doc, section, key).and_then(KdlValue::as_string);
        match text("appearance", "mode") {
            Some("dark") => prefs.variant = Variant::Dark,
            Some("light") => prefs.variant = Variant::Light,
            _ => {}
        }
        if let Some(accent) = text("appearance", "accent").and_then(parse_accent) {
            prefs.accent = accent;
        }
        if let Some(on) = value(&doc, "appearance", "reduce-motion").and_then(KdlValue::as_bool) {
            prefs.reduce_motion = on;
        }
        if let Some(on) = value(&doc, "displays", "rotation-lock").and_then(KdlValue::as_bool) {
            prefs.rotation_lock = on;
        }
        match text("bar", "mode") {
            Some("autohide") => prefs.bar_mode = BarMode::Autohide,
            Some("pinned") => prefs.bar_mode = BarMode::Pinned,
            Some("hidden") => prefs.bar_mode = BarMode::Hidden,
            _ => {}
        }
        let delay = value(&doc, "bar", "reveal-delay")
            .and_then(KdlValue::as_integer)
            .and_then(|ms| u64::try_from(ms).ok())
            .filter(|ms| *ms <= 2000);
        if let Some(ms) = delay {
            prefs.reveal_delay = Duration::from_millis(ms);
        }
        for (key, held) in [
            ("show-cpu", &mut prefs.bar_stats.cpu),
            ("show-cpu-temperature", &mut prefs.bar_stats.cpu_temp),
            ("show-memory", &mut prefs.bar_stats.memory),
            ("show-gpu", &mut prefs.bar_stats.gpu),
            ("show-network", &mut prefs.bar_stats.network),
            ("show-disk", &mut prefs.bar_stats.disk),
        ] {
            if let Some(on) = value(&doc, "bar", key).and_then(KdlValue::as_bool) {
                *held = on;
            }
        }
        if let Some(layout) =
            text("bar", "layout").and_then(crate::surfaces::bar_layout::BarLayout::parse)
        {
            prefs.bar_layout = layout;
        }
        if let Some(tiles) = text("quick-settings", "tiles") {
            prefs.qs_tiles = crate::surfaces::panel::quick_settings::Tiles::parse(tiles);
        }
        if let Some(on) = value(&doc, "bar", "key-hints").and_then(KdlValue::as_bool) {
            prefs.key_hints = on;
        }
        let minutes = |key| {
            value(&doc, "power", key)
                .and_then(KdlValue::as_integer)
                .and_then(|m| u32::try_from(m).ok())
                .filter(|m| SUSPEND_CHOICES.contains(m))
        };
        if let Some(m) = minutes("suspend-on-battery") {
            prefs.suspend.battery = m;
        }
        if let Some(m) = minutes("suspend-plugged-in") {
            prefs.suspend.mains = m;
        }
        let wait = |key, offered: &[u32]| {
            value(&doc, "power", key)
                .and_then(KdlValue::as_integer)
                .and_then(|m| u32::try_from(m).ok())
                .filter(|m| offered.contains(m))
        };
        if let Some(m) = wait("dim-after", &DIM_CHOICES) {
            prefs.dim_after = m;
        }
        if let Some(m) = wait("blank-after", &BLANK_CHOICES) {
            prefs.blank_after = m;
        }
        if let Some(m) = wait("screen-off-locked-on-battery", &LOCKED_OFF_CHOICES) {
            prefs.locked_off.battery = m;
        }
        if let Some(m) = wait("screen-off-locked-plugged-in", &LOCKED_OFF_CHOICES) {
            prefs.locked_off.mains = m;
        }
        match text("power", "lid-close") {
            Some("suspend") => prefs.lid_suspends = true,
            Some("nothing") => prefs.lid_suspends = false,
            _ => {}
        }
        let clock = |section, key, or: u16| {
            value(&doc, section, key)
                .and_then(KdlValue::as_integer)
                .and_then(|m| u16::try_from(m).ok())
                .filter(|m| *m < 24 * 60)
                .unwrap_or(or)
        };
        prefs.theme_schedule = match text("appearance", "schedule") {
            Some("sun") => Schedule::Sun,
            Some("times") => Schedule::Times {
                from: clock("appearance", "light-at", 7 * 60),
                to: clock("appearance", "dark-at", 19 * 60),
            },
            _ => Schedule::Off,
        };
        if let Some(on) = value(&doc, "display", "night-light").and_then(KdlValue::as_bool) {
            prefs.night_light = on;
        }
        prefs.night_schedule = match text("display", "night-light-schedule") {
            Some("always") => Schedule::Off,
            Some("times") => Schedule::Times {
                from: clock("display", "night-light-to", 6 * 60),
                to: clock("display", "night-light-from", 20 * 60),
            },
            _ => Schedule::Sun,
        };
        let number = |section, key| {
            value(&doc, section, key)
                .and_then(KdlValue::as_integer)
                .and_then(|n| u32::try_from(n).ok())
        };
        if let Some(kelvin) = number("display", "night-light-temperature") {
            prefs.night_temperature = kelvin.clamp(NIGHT_KELVIN.0, NIGHT_KELVIN.1);
        }
        if let Some(delay) = number("privacy", "lock-delay").filter(|d| LOCK_DELAYS.contains(d)) {
            prefs.lock_delay = delay;
        }
        for (key, held) in [
            ("auto-lock", &mut prefs.auto_lock),
            ("lock-on-suspend", &mut prefs.lock_on_suspend),
            ("lock-notifications", &mut prefs.lock_notifications),
        ] {
            if let Some(on) = value(&doc, "privacy", key).and_then(KdlValue::as_bool) {
                *held = on;
            }
        }
        for (key, held) in [
            ("empty-trash", &mut prefs.purge.trash),
            ("delete-temp-files", &mut prefs.purge.temp),
        ] {
            if let Some(on) = value(&doc, "privacy", key).and_then(KdlValue::as_bool) {
                *held = on;
            }
        }
        if let Some(days) = number("privacy", "delete-after-days")
            .filter(|d| crate::housekeeping::PURGE_DAYS.contains(d))
        {
            prefs.purge.after_days = days;
        }
        if let Some(format) = text("clock", "format") {
            prefs.twelve_hour = format == "12h";
        }
        if let Some(on) = value(&doc, "clock", "auto-zone").and_then(KdlValue::as_bool) {
            prefs.auto_zone = on;
        }
        if let Some(on) = value(&doc, "sound", "over-amplify").and_then(KdlValue::as_bool) {
            prefs.over_amplify = on;
        }
        for (key, held) in [
            ("notifications", &mut prefs.sounds.notifications),
            ("volume-change", &mut prefs.sounds.volume),
            ("charger", &mut prefs.sounds.charger),
            ("low-battery", &mut prefs.sounds.low_battery),
        ] {
            if let Some(on) = value(&doc, "event-sounds", key).and_then(KdlValue::as_bool) {
                *held = on;
            }
        }
        if let Some(on) = value(&doc, "power", "saver-on-low-battery").and_then(KdlValue::as_bool) {
            prefs.low_battery_saver = on;
        }
        if let Some(page) = text("settings", "page").and_then(Page::from_name) {
            prefs.settings_page = page;
        }
        let until = value(&doc, "awake", "until").and_then(KdlValue::as_integer);
        prefs.keep_awake = match (text("awake", "caffeinate"), until) {
            (Some("on"), _) => Timed::On,
            (Some("until"), Some(end)) => i64::try_from(end).map_or(Timed::Off, Timed::Until),
            _ => Timed::Off,
        };
        if let Some(on) = value(&doc, "awake", "with-lid-closed").and_then(KdlValue::as_bool) {
            prefs.keep_awake_lid = on;
        }
        prefs
    }

    /// Each choice as the file spells it.
    fn entries(&self) -> [(&'static str, &'static str, KdlValue); 49] {
        let mode = match self.variant {
            Variant::Dark => "dark",
            Variant::Light => "light",
        };
        let bar = match self.bar_mode {
            BarMode::Autohide => "autohide",
            BarMode::Pinned => "pinned",
            BarMode::Hidden => "hidden",
        };
        let delay = i128::try_from(self.reveal_delay.as_millis()).unwrap_or(120);
        let minutes = |m| KdlValue::from(i128::from(m));
        let (schedule, from, to) = match self.theme_schedule {
            Schedule::Off => ("off", 7 * 60, 19 * 60),
            Schedule::Sun => ("sun", 7 * 60, 19 * 60),
            Schedule::Times { from, to } => ("times", from, to),
        };
        let (night, night_from, night_to) = match self.night_schedule {
            Schedule::Off => ("always", 20 * 60, 6 * 60),
            Schedule::Sun => ("sun", 20 * 60, 6 * 60),
            Schedule::Times { from, to } => ("times", to, from),
        };
        let (caffeinate, until) = match self.keep_awake {
            Timed::Off => ("off", 0),
            Timed::On => ("on", 0),
            Timed::Until(end) => ("until", end),
        };
        let lid = if self.lid_suspends {
            "suspend"
        } else {
            "nothing"
        };
        [
            ("appearance", "mode", mode.into()),
            ("appearance", "accent", accent_text(self.accent).into()),
            ("appearance", "reduce-motion", self.reduce_motion.into()),
            ("displays", "rotation-lock", self.rotation_lock.into()),
            ("appearance", "schedule", schedule.into()),
            ("appearance", "light-at", minutes(u32::from(from))),
            ("appearance", "dark-at", minutes(u32::from(to))),
            ("bar", "mode", bar.into()),
            ("bar", "reveal-delay", delay.into()),
            ("bar", "key-hints", self.key_hints.into()),
            ("bar", "layout", self.bar_layout.text().into()),
            ("quick-settings", "tiles", self.qs_tiles.text().into()),
            ("bar", "show-cpu", self.bar_stats.cpu.into()),
            (
                "bar",
                "show-cpu-temperature",
                self.bar_stats.cpu_temp.into(),
            ),
            ("bar", "show-memory", self.bar_stats.memory.into()),
            ("bar", "show-gpu", self.bar_stats.gpu.into()),
            ("bar", "show-network", self.bar_stats.network.into()),
            ("bar", "show-disk", self.bar_stats.disk.into()),
            ("power", "suspend-on-battery", minutes(self.suspend.battery)),
            ("power", "suspend-plugged-in", minutes(self.suspend.mains)),
            (
                "power",
                "screen-off-locked-on-battery",
                minutes(self.locked_off.battery),
            ),
            (
                "power",
                "screen-off-locked-plugged-in",
                minutes(self.locked_off.mains),
            ),
            ("power", "dim-after", minutes(self.dim_after)),
            ("power", "blank-after", minutes(self.blank_after)),
            ("power", "lid-close", lid.into()),
            ("display", "night-light", self.night_light.into()),
            ("display", "night-light-schedule", night.into()),
            (
                "display",
                "night-light-from",
                minutes(u32::from(night_from)),
            ),
            ("display", "night-light-to", minutes(u32::from(night_to))),
            (
                "display",
                "night-light-temperature",
                minutes(self.night_temperature),
            ),
            ("privacy", "auto-lock", self.auto_lock.into()),
            ("privacy", "lock-delay", minutes(self.lock_delay)),
            ("privacy", "lock-on-suspend", self.lock_on_suspend.into()),
            (
                "privacy",
                "lock-notifications",
                self.lock_notifications.into(),
            ),
            ("privacy", "empty-trash", self.purge.trash.into()),
            ("privacy", "delete-temp-files", self.purge.temp.into()),
            (
                "privacy",
                "delete-after-days",
                minutes(self.purge.after_days),
            ),
            (
                "clock",
                "format",
                if self.twelve_hour { "12h" } else { "24h" }.into(),
            ),
            ("clock", "auto-zone", self.auto_zone.into()),
            ("sound", "over-amplify", self.over_amplify.into()),
            ("settings", "page", self.settings_page.name().into()),
            (
                "power",
                "saver-on-low-battery",
                self.low_battery_saver.into(),
            ),
            ("awake", "caffeinate", caffeinate.into()),
            ("awake", "until", i128::from(until).into()),
            ("awake", "with-lid-closed", self.keep_awake_lid.into()),
            (
                "event-sounds",
                "notifications",
                self.sounds.notifications.into(),
            ),
            ("event-sounds", "volume-change", self.sounds.volume.into()),
            ("event-sounds", "charger", self.sounds.charger.into()),
            (
                "event-sounds",
                "low-battery",
                self.sounds.low_battery.into(),
            ),
        ]
    }

    /// Write into `path` what differs from `held`, so that an edit made by hand
    /// to anything else survives. A file that does not parse is left alone.
    pub fn save(&self, held: &Self, path: &Path) -> io::Result<()> {
        let mut doc = read(path)?.unwrap_or_default();
        for ((section, key, new), (_, _, old)) in self.entries().into_iter().zip(held.entries()) {
            if new != old {
                set(&mut doc, section, key, new);
            }
        }
        fs_util::atomic_write(path, &doc.to_string(), "prefs").map_err(|(_, _, err)| err)
    }
}

/// `Ok(None)` when there is no file; an error when it is not KDL.
fn read(path: &Path) -> io::Result<Option<KdlDocument>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    text.parse::<KdlDocument>().map(Some).map_err(|err| {
        warn!(path = %path.display(), %err, "config is not valid KDL");
        io::Error::new(io::ErrorKind::InvalidData, "config is not valid KDL")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_choices_come_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("triton/config.kdl");
        assert_eq!(Prefs::load(&path), Prefs::default());
        let prefs = Prefs {
            suspend: SuspendAfter {
                battery: 30,
                mains: 60,
            },
            dim_after: 2,
            blank_after: 10,
            lid_suspends: false,
            rotation_lock: true,
            theme_schedule: Schedule::Times {
                from: 360,
                to: 1200,
            },
            variant: Variant::Light,
            accent: Accent::Seed(0xC0552A),
            reduce_motion: true,
            key_hints: false,
            bar_stats: BarStats {
                cpu: false,
                cpu_temp: true,
                memory: true,
                gpu: true,
                network: true,
                disk: false,
            },
            bar_mode: BarMode::Pinned,
            bar_layout: crate::surfaces::bar_layout::BarLayout::parse(
                "clock | status | workspaces",
            )
            .expect("a layout"),
            qs_tiles: crate::surfaces::panel::quick_settings::Tiles::parse("processor dark-mode"),
            reveal_delay: Duration::from_millis(250),
            night_light: true,
            night_schedule: Schedule::Times {
                from: 300,
                to: 1300,
            },
            night_temperature: 3500,
            auto_lock: false,
            lock_delay: 60,
            lock_on_suspend: false,
            lock_notifications: false,
            purge: crate::housekeeping::Purge {
                trash: true,
                temp: true,
                after_days: 7,
            },
            twelve_hour: true,
            auto_zone: true,
            over_amplify: true,
            settings_page: Page::Sound,
            keep_awake: Timed::Until(1_796_100_000),
            keep_awake_lid: true,
            sounds: crate::sounds::Sounds {
                notifications: false,
                volume: false,
                charger: false,
                low_battery: false,
            },
            low_battery_saver: false,
            locked_off: SuspendAfter {
                battery: 10,
                mains: 0,
            },
        };
        prefs.save(&Prefs::default(), &path).expect("save");
        assert_eq!(Prefs::load(&path), prefs);
        Prefs::default().save(&prefs, &path).expect("save again");
        assert_eq!(Prefs::load(&path), Prefs::default());
    }

    #[test]
    fn what_the_shell_does_not_know_is_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.kdl");
        let written =
            "// mine\nappearance {\n    mode \"light\" // bright\n    font \"Inter\"\n}\nextra 1\n";
        fs::write(&path, written).expect("write");
        let mut prefs = Prefs::load(&path);
        assert_eq!(prefs.variant, Variant::Light);
        // A hand edit made while the shell runs, then a choice in Settings.
        fs::write(
            &path,
            written.replace("extra 1", "bar {\n    mode \"pinned\"\n}\nextra 1"),
        )
        .expect("edit");
        let held = prefs;
        prefs.variant = Variant::Dark;
        prefs.save(&held, &path).expect("save");
        let kept = fs::read_to_string(&path).expect("read");
        for part in ["// mine", "// bright", "font \"Inter\"", "extra 1"] {
            assert!(kept.contains(part), "{part} lost:\n{kept}");
        }
        let edited = Prefs {
            bar_mode: BarMode::Pinned,
            ..prefs
        };
        assert_eq!(Prefs::load(&path), edited, "{kept}");
    }

    fn held_light() -> Prefs {
        Prefs {
            variant: Variant::Light,
            ..Prefs::default()
        }
    }

    #[test]
    fn a_broken_file_is_not_overwritten() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.kdl");
        fs::write(&path, "appearance {{{").expect("write");
        assert_eq!(Prefs::load(&path), Prefs::default());
        assert!(Prefs::default().save(&held_light(), &path).is_err());
        assert_eq!(fs::read_to_string(&path).expect("read"), "appearance {{{");
    }
}
