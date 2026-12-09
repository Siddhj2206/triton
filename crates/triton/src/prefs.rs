//! What the user chose in Settings and elsewhere, kept in
//! `triton/config.json`. Only the values the shell knows are written; unknown
//! keys are preserved as they are.

use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use kdl::{KdlDocument, KdlValue};
use serde_json::{Map, Value};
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

fn json_val<'a>(root: &'a Map<String, Value>, section: &str, key: &str) -> Option<&'a Value> {
    root.get(section)?.as_object()?.get(key)
}

fn json_set(root: &mut Map<String, Value>, section: &str, key: &str, wanted: Value) {
    let entry = root
        .entry(section.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    if let Some(obj) = entry.as_object_mut() {
        obj.insert(key.to_owned(), wanted);
    }
}

impl Prefs {
    /// What `path` holds, or `None` when it is there and cannot be read.
    pub fn reload(path: &Path) -> Option<Self> {
        read_json(path)
            .ok()
            .map(|maybe| maybe.map_or_else(Self::default, |map| Self::from_json_map(&map)))
    }

    /// What `path` holds over the defaults. A missing or broken file, or a
    /// value that makes no sense, leaves the default.
    pub fn load(path: &Path) -> Self {
        let Some(root) = read_json(path).ok().flatten() else {
            return Self::default();
        };
        Self::from_json_map(&root)
    }

    pub(crate) fn from_json_map(root: &Map<String, Value>) -> Self {
        let mut prefs = Self::default();
        let text = |section, key| json_val(root, section, key).and_then(Value::as_str);
        let flag = |section, key| json_val(root, section, key).and_then(Value::as_bool);
        let u32_val = |section, key| {
            json_val(root, section, key)
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
        };

        match text("appearance", "mode") {
            Some("dark") => prefs.variant = Variant::Dark,
            Some("light") => prefs.variant = Variant::Light,
            _ => {}
        }
        if let Some(accent) = text("appearance", "accent").and_then(parse_accent) {
            prefs.accent = accent;
        }
        if let Some(on) = flag("appearance", "reduce_motion") {
            prefs.reduce_motion = on;
        }
        if let Some(on) = flag("display", "rotation_lock") {
            prefs.rotation_lock = on;
        }
        match text("bar", "mode") {
            Some("autohide") => prefs.bar_mode = BarMode::Autohide,
            Some("pinned") => prefs.bar_mode = BarMode::Pinned,
            Some("hidden") => prefs.bar_mode = BarMode::Hidden,
            _ => {}
        }
        if let Some(ms) = json_val(root, "bar", "reveal_delay")
            .and_then(Value::as_u64)
            .filter(|ms| *ms <= 2000)
        {
            prefs.reveal_delay = Duration::from_millis(ms);
        }
        for (key, held) in [
            ("show_cpu", &mut prefs.bar_stats.cpu),
            ("show_cpu_temperature", &mut prefs.bar_stats.cpu_temp),
            ("show_memory", &mut prefs.bar_stats.memory),
            ("show_gpu", &mut prefs.bar_stats.gpu),
            ("show_network", &mut prefs.bar_stats.network),
            ("show_disk", &mut prefs.bar_stats.disk),
        ] {
            if let Some(on) = flag("bar", key) {
                *held = on;
            }
        }
        if let Some(layout) =
            text("bar", "layout").and_then(crate::surfaces::bar_layout::BarLayout::parse)
        {
            prefs.bar_layout = layout;
        }
        if let Some(tiles) = text("quick_settings", "tiles") {
            prefs.qs_tiles = crate::surfaces::panel::quick_settings::Tiles::parse(tiles);
        }
        if let Some(on) = flag("bar", "key_hints") {
            prefs.key_hints = on;
        }
        if let Some(m) =
            u32_val("power", "suspend_on_battery").filter(|m| SUSPEND_CHOICES.contains(m))
        {
            prefs.suspend.battery = m;
        }
        if let Some(m) =
            u32_val("power", "suspend_plugged_in").filter(|m| SUSPEND_CHOICES.contains(m))
        {
            prefs.suspend.mains = m;
        }
        if let Some(m) = u32_val("power", "dim_after").filter(|m| DIM_CHOICES.contains(m)) {
            prefs.dim_after = m;
        }
        if let Some(m) = u32_val("power", "blank_after").filter(|m| BLANK_CHOICES.contains(m)) {
            prefs.blank_after = m;
        }
        if let Some(m) = u32_val("power", "screen_off_locked_on_battery")
            .filter(|m| LOCKED_OFF_CHOICES.contains(m))
        {
            prefs.locked_off.battery = m;
        }
        if let Some(m) = u32_val("power", "screen_off_locked_plugged_in")
            .filter(|m| LOCKED_OFF_CHOICES.contains(m))
        {
            prefs.locked_off.mains = m;
        }
        match text("power", "lid_close") {
            Some("suspend") => prefs.lid_suspends = true,
            Some("nothing") => prefs.lid_suspends = false,
            _ => {}
        }
        let clock = |section, key, or: u16| {
            json_val(root, section, key)
                .and_then(Value::as_u64)
                .and_then(|m| u16::try_from(m).ok())
                .filter(|m| *m < 24 * 60)
                .unwrap_or(or)
        };
        prefs.theme_schedule = match text("appearance", "schedule") {
            Some("sun") => Schedule::Sun,
            Some("times") => Schedule::Times {
                from: clock("appearance", "light_at", 7 * 60),
                to: clock("appearance", "dark_at", 19 * 60),
            },
            _ => Schedule::Off,
        };
        if let Some(on) = flag("display", "night_light") {
            prefs.night_light = on;
        }
        prefs.night_schedule = match text("display", "night_light_schedule") {
            Some("always") => Schedule::Off,
            Some("times") => Schedule::Times {
                from: clock("display", "night_light_to", 6 * 60),
                to: clock("display", "night_light_from", 20 * 60),
            },
            _ => Schedule::Sun,
        };
        if let Some(kelvin) = u32_val("display", "night_light_temperature") {
            prefs.night_temperature = kelvin.clamp(NIGHT_KELVIN.0, NIGHT_KELVIN.1);
        }
        if let Some(delay) = u32_val("lock", "lock_delay").filter(|d| LOCK_DELAYS.contains(d)) {
            prefs.lock_delay = delay;
        }
        for (key, held) in [
            ("auto_lock", &mut prefs.auto_lock),
            ("lock_on_suspend", &mut prefs.lock_on_suspend),
            ("lock_notifications", &mut prefs.lock_notifications),
        ] {
            if let Some(on) = flag("lock", key) {
                *held = on;
            }
        }
        for (key, held) in [
            ("empty_trash", &mut prefs.purge.trash),
            ("delete_temp_files", &mut prefs.purge.temp),
        ] {
            if let Some(on) = flag("housekeeping", key) {
                *held = on;
            }
        }
        if let Some(days) = u32_val("housekeeping", "delete_after_days")
            .filter(|d| crate::housekeeping::PURGE_DAYS.contains(d))
        {
            prefs.purge.after_days = days;
        }
        if let Some(format) = text("clock", "format") {
            prefs.twelve_hour = format == "12h";
        }
        if let Some(on) = flag("clock", "auto_zone") {
            prefs.auto_zone = on;
        }
        if let Some(on) = flag("sounds", "over_amplify") {
            prefs.over_amplify = on;
        }
        for (key, held) in [
            ("notifications", &mut prefs.sounds.notifications),
            ("volume_change", &mut prefs.sounds.volume),
            ("charger", &mut prefs.sounds.charger),
            ("low_battery", &mut prefs.sounds.low_battery),
        ] {
            if let Some(on) = flag("sounds", key) {
                *held = on;
            }
        }
        if let Some(on) = flag("power", "saver_on_low_battery") {
            prefs.low_battery_saver = on;
        }
        if let Some(page) = text("settings", "page").and_then(Page::from_name) {
            prefs.settings_page = page;
        }
        let until = json_val(root, "awake", "until").and_then(Value::as_i64);
        prefs.keep_awake = match (text("awake", "caffeinate"), until) {
            (Some("on"), _) => Timed::On,
            (Some("until"), Some(end)) => Timed::Until(end),
            _ => Timed::Off,
        };
        if let Some(on) = flag("awake", "with_lid_closed") {
            prefs.keep_awake_lid = on;
        }
        prefs
    }

    /// Each choice as the JSON file spells it.
    fn entries(&self) -> [(&'static str, &'static str, Value); 49] {
        let mode = match self.variant {
            Variant::Dark => "dark",
            Variant::Light => "light",
        };
        let bar = match self.bar_mode {
            BarMode::Autohide => "autohide",
            BarMode::Pinned => "pinned",
            BarMode::Hidden => "hidden",
        };
        let delay = u64::try_from(self.reveal_delay.as_millis()).unwrap_or(120);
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
            ("appearance", "mode", Value::from(mode)),
            (
                "appearance",
                "accent",
                Value::from(accent_text(self.accent)),
            ),
            (
                "appearance",
                "reduce_motion",
                Value::from(self.reduce_motion),
            ),
            ("display", "rotation_lock", Value::from(self.rotation_lock)),
            ("appearance", "schedule", Value::from(schedule)),
            ("appearance", "light_at", Value::from(from)),
            ("appearance", "dark_at", Value::from(to)),
            ("bar", "mode", Value::from(bar)),
            ("bar", "reveal_delay", Value::from(delay)),
            ("bar", "key_hints", Value::from(self.key_hints)),
            ("bar", "layout", Value::from(self.bar_layout.text())),
            ("quick_settings", "tiles", Value::from(self.qs_tiles.text())),
            ("bar", "show_cpu", Value::from(self.bar_stats.cpu)),
            (
                "bar",
                "show_cpu_temperature",
                Value::from(self.bar_stats.cpu_temp),
            ),
            ("bar", "show_memory", Value::from(self.bar_stats.memory)),
            ("bar", "show_gpu", Value::from(self.bar_stats.gpu)),
            ("bar", "show_network", Value::from(self.bar_stats.network)),
            ("bar", "show_disk", Value::from(self.bar_stats.disk)),
            (
                "power",
                "suspend_on_battery",
                Value::from(self.suspend.battery),
            ),
            (
                "power",
                "suspend_plugged_in",
                Value::from(self.suspend.mains),
            ),
            (
                "power",
                "screen_off_locked_on_battery",
                Value::from(self.locked_off.battery),
            ),
            (
                "power",
                "screen_off_locked_plugged_in",
                Value::from(self.locked_off.mains),
            ),
            ("power", "dim_after", Value::from(self.dim_after)),
            ("power", "blank_after", Value::from(self.blank_after)),
            ("power", "lid_close", Value::from(lid)),
            ("display", "night_light", Value::from(self.night_light)),
            ("display", "night_light_schedule", Value::from(night)),
            ("display", "night_light_from", Value::from(night_from)),
            ("display", "night_light_to", Value::from(night_to)),
            (
                "display",
                "night_light_temperature",
                Value::from(self.night_temperature),
            ),
            ("lock", "auto_lock", Value::from(self.auto_lock)),
            ("lock", "lock_delay", Value::from(self.lock_delay)),
            ("lock", "lock_on_suspend", Value::from(self.lock_on_suspend)),
            (
                "lock",
                "lock_notifications",
                Value::from(self.lock_notifications),
            ),
            ("housekeeping", "empty_trash", Value::from(self.purge.trash)),
            (
                "housekeeping",
                "delete_temp_files",
                Value::from(self.purge.temp),
            ),
            (
                "housekeeping",
                "delete_after_days",
                Value::from(self.purge.after_days),
            ),
            (
                "clock",
                "format",
                Value::from(if self.twelve_hour { "12h" } else { "24h" }),
            ),
            ("clock", "auto_zone", Value::from(self.auto_zone)),
            ("sounds", "over_amplify", Value::from(self.over_amplify)),
            ("settings", "page", Value::from(self.settings_page.name())),
            (
                "power",
                "saver_on_low_battery",
                Value::from(self.low_battery_saver),
            ),
            ("awake", "caffeinate", Value::from(caffeinate)),
            ("awake", "until", Value::from(until)),
            ("awake", "with_lid_closed", Value::from(self.keep_awake_lid)),
            (
                "sounds",
                "notifications",
                Value::from(self.sounds.notifications),
            ),
            ("sounds", "volume_change", Value::from(self.sounds.volume)),
            ("sounds", "charger", Value::from(self.sounds.charger)),
            (
                "sounds",
                "low_battery",
                Value::from(self.sounds.low_battery),
            ),
        ]
    }

    /// Write into `root` any keys that are not already present, used when
    /// migrating legacy KDL settings into an existing or new `config.json`.
    pub(crate) fn write_missing_to_map(&self, root: &mut Map<String, Value>) {
        for (section, key, val) in self.entries() {
            if json_val(root, section, key).is_none() {
                json_set(root, section, key, val);
            }
        }
    }

    /// Write into `path` what differs from `held`, so that an edit made by hand
    /// to anything else survives. A file that does not parse is left alone.
    pub fn save(&self, held: &Self, path: &Path) -> io::Result<()> {
        let mut root = read_json(path)?.unwrap_or_default();
        if !root.contains_key("schema_version") {
            root.insert(
                "schema_version".to_owned(),
                Value::from(crate::migrate::CURRENT_VERSION),
            );
        }
        for ((section, key, new), (_, _, old)) in self.entries().into_iter().zip(held.entries()) {
            if new != old {
                json_set(&mut root, section, key, new);
            }
        }
        let mut text = serde_json::to_string_pretty(&Value::Object(root))
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        text.push('\n');
        fs_util::atomic_write(path, &text, "prefs").map_err(|(_, _, err)| err)
    }
}

/// `Ok(None)` when there is no file; an error when it is not valid JSON object.
pub(crate) fn read_json(path: &Path) -> io::Result<Option<Map<String, Value>>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let parsed: Value = serde_json::from_str(&text).map_err(|err| {
        warn!(path = %path.display(), %err, "config is not valid JSON");
        io::Error::new(io::ErrorKind::InvalidData, "config is not valid JSON")
    })?;
    match parsed {
        Value::Object(map) => Ok(Some(map)),
        _ => {
            warn!(path = %path.display(), "config JSON root is not an object");
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "config JSON root is not an object",
            ))
        }
    }
}

fn kdl_value<'a>(doc: &'a KdlDocument, section: &str, key: &str) -> Option<&'a KdlValue> {
    doc.get(section)?.children()?.get(key)?.get(0)
}

/// Read a legacy `triton/config.kdl` file into [`Prefs`], for v1 migration.
/// Returns `None` if the file does not exist or cannot be parsed as KDL.
pub(crate) fn load_legacy_kdl(path: &Path) -> Option<Prefs> {
    let text = fs::read_to_string(path).ok()?;
    let doc = text.parse::<KdlDocument>().ok()?;
    let mut prefs = Prefs::default();
    let text = |section, key| kdl_value(&doc, section, key).and_then(KdlValue::as_string);
    match text("appearance", "mode") {
        Some("dark") => prefs.variant = Variant::Dark,
        Some("light") => prefs.variant = Variant::Light,
        _ => {}
    }
    if let Some(accent) = text("appearance", "accent").and_then(parse_accent) {
        prefs.accent = accent;
    }
    if let Some(on) = kdl_value(&doc, "appearance", "reduce-motion").and_then(KdlValue::as_bool) {
        prefs.reduce_motion = on;
    }
    if let Some(on) = kdl_value(&doc, "displays", "rotation-lock").and_then(KdlValue::as_bool) {
        prefs.rotation_lock = on;
    }
    match text("bar", "mode") {
        Some("autohide") => prefs.bar_mode = BarMode::Autohide,
        Some("pinned") => prefs.bar_mode = BarMode::Pinned,
        Some("hidden") => prefs.bar_mode = BarMode::Hidden,
        _ => {}
    }
    let delay = kdl_value(&doc, "bar", "reveal-delay")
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
        if let Some(on) = kdl_value(&doc, "bar", key).and_then(KdlValue::as_bool) {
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
    if let Some(on) = kdl_value(&doc, "bar", "key-hints").and_then(KdlValue::as_bool) {
        prefs.key_hints = on;
    }
    let minutes = |key| {
        kdl_value(&doc, "power", key)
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
        kdl_value(&doc, "power", key)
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
        kdl_value(&doc, section, key)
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
    if let Some(on) = kdl_value(&doc, "display", "night-light").and_then(KdlValue::as_bool) {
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
        kdl_value(&doc, section, key)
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
        if let Some(on) = kdl_value(&doc, "privacy", key).and_then(KdlValue::as_bool) {
            *held = on;
        }
    }
    for (key, held) in [
        ("empty-trash", &mut prefs.purge.trash),
        ("delete-temp-files", &mut prefs.purge.temp),
    ] {
        if let Some(on) = kdl_value(&doc, "privacy", key).and_then(KdlValue::as_bool) {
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
    if let Some(on) = kdl_value(&doc, "clock", "auto-zone").and_then(KdlValue::as_bool) {
        prefs.auto_zone = on;
    }
    if let Some(on) = kdl_value(&doc, "sound", "over-amplify").and_then(KdlValue::as_bool) {
        prefs.over_amplify = on;
    }
    for (key, held) in [
        ("notifications", &mut prefs.sounds.notifications),
        ("volume-change", &mut prefs.sounds.volume),
        ("charger", &mut prefs.sounds.charger),
        ("low-battery", &mut prefs.sounds.low_battery),
    ] {
        if let Some(on) = kdl_value(&doc, "event-sounds", key).and_then(KdlValue::as_bool) {
            *held = on;
        }
    }
    if let Some(on) = kdl_value(&doc, "power", "saver-on-low-battery").and_then(KdlValue::as_bool) {
        prefs.low_battery_saver = on;
    }
    if let Some(page) = text("settings", "page").and_then(Page::from_name) {
        prefs.settings_page = page;
    }
    let until = kdl_value(&doc, "awake", "until").and_then(KdlValue::as_integer);
    prefs.keep_awake = match (text("awake", "caffeinate"), until) {
        (Some("on"), _) => Timed::On,
        (Some("until"), Some(end)) => i64::try_from(end).map_or(Timed::Off, Timed::Until),
        _ => Timed::Off,
    };
    if let Some(on) = kdl_value(&doc, "awake", "with-lid-closed").and_then(KdlValue::as_bool) {
        prefs.keep_awake_lid = on;
    }
    Some(prefs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_choices_come_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("triton/config.json");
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
        let path = dir.path().join("config.json");
        let written = r#"{
  "appearance": {
    "mode": "light",
    "font": "Inter"
  },
  "extra": 1
}
"#;
        fs::write(&path, written).expect("write");
        let mut prefs = Prefs::load(&path);
        assert_eq!(prefs.variant, Variant::Light);
        // A hand edit made while the shell runs, then a choice in Settings.
        let edited_on_disk = r#"{
  "appearance": {
    "mode": "light",
    "font": "Inter"
  },
  "bar": {
    "mode": "pinned"
  },
  "extra": 1
}
"#;
        fs::write(&path, edited_on_disk).expect("edit");
        let held = prefs;
        prefs.variant = Variant::Dark;
        prefs.save(&held, &path).expect("save");
        let kept = fs::read_to_string(&path).expect("read");
        let parsed: Value = serde_json::from_str(&kept).expect("json");
        assert_eq!(parsed["appearance"]["font"], "Inter");
        assert_eq!(parsed["extra"], 1);
        assert_eq!(parsed["appearance"]["mode"], "dark");
        assert_eq!(parsed["bar"]["mode"], "pinned");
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
        let path = dir.path().join("config.json");
        fs::write(&path, "{\"appearance\": {").expect("write");
        assert_eq!(Prefs::load(&path), Prefs::default());
        assert!(Prefs::default().save(&held_light(), &path).is_err());
        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            "{\"appearance\": {"
        );
    }

    #[test]
    fn legacy_kdl_round_trips_all_fields() {
        let dir = tempfile::tempdir().expect("tempdir");
        let kdl_path = dir.path().join("config.kdl");
        let kdl = r##"
appearance {
    mode "light"
    accent "#C0552A"
    reduce-motion #true
    schedule "times"
    light-at 360
    dark-at 1200
}
displays {
    rotation-lock #true
}
bar {
    mode "pinned"
    reveal-delay 250
    key-hints #false
    layout "clock | status | workspaces"
    show-cpu #false
    show-cpu-temperature #true
    show-memory #true
    show-gpu #true
    show-network #true
    show-disk #false
}
quick-settings {
    tiles "processor dark-mode"
}
power {
    suspend-on-battery 30
    suspend-plugged-in 60
    screen-off-locked-on-battery 10
    screen-off-locked-plugged-in 0
    dim-after 2
    blank-after 10
    lid-close "nothing"
    saver-on-low-battery #false
}
display {
    night-light #true
    night-light-schedule "times"
    night-light-from 1300
    night-light-to 300
    night-light-temperature 3500
}
privacy {
    auto-lock #false
    lock-delay 60
    lock-on-suspend #false
    lock-notifications #false
    empty-trash #true
    delete-temp-files #true
    delete-after-days 7
}
clock {
    format "12h"
    auto-zone #true
}
sound {
    over-amplify #true
}
event-sounds {
    notifications #false
    volume-change #false
    charger #false
    low-battery #false
}
settings {
    page "sound"
}
awake {
    caffeinate "until"
    until 1796100000
    with-lid-closed #true
}
"##;
        fs::write(&kdl_path, kdl).expect("write");
        let loaded = load_legacy_kdl(&kdl_path).expect("parse kdl");
        assert_eq!(loaded.variant, Variant::Light);
        assert_eq!(loaded.accent, Accent::Seed(0xC0552A));
        assert!(loaded.reduce_motion);
        assert!(loaded.rotation_lock);
        assert_eq!(loaded.bar_mode, BarMode::Pinned);
        assert_eq!(loaded.reveal_delay, Duration::from_millis(250));
        assert!(!loaded.key_hints);
        assert!(!loaded.bar_stats.cpu);
        assert!(loaded.bar_stats.cpu_temp);
        assert_eq!(
            loaded.suspend,
            SuspendAfter {
                battery: 30,
                mains: 60
            }
        );
        assert_eq!(
            loaded.locked_off,
            SuspendAfter {
                battery: 10,
                mains: 0
            }
        );
        assert_eq!(loaded.dim_after, 2);
        assert_eq!(loaded.blank_after, 10);
        assert!(!loaded.lid_suspends);
        assert!(!loaded.low_battery_saver);
        assert!(loaded.night_light);
        assert_eq!(loaded.night_temperature, 3500);
        assert!(!loaded.auto_lock);
        assert_eq!(loaded.lock_delay, 60);
        assert!(!loaded.lock_on_suspend);
        assert!(!loaded.lock_notifications);
        assert!(loaded.purge.trash);
        assert!(loaded.purge.temp);
        assert_eq!(loaded.purge.after_days, 7);
        assert!(loaded.twelve_hour);
        assert!(loaded.auto_zone);
        assert!(loaded.over_amplify);
        assert!(!loaded.sounds.notifications);
        assert!(!loaded.sounds.volume);
        assert!(!loaded.sounds.charger);
        assert!(!loaded.sounds.low_battery);
        assert_eq!(loaded.settings_page, Page::Sound);
        assert_eq!(loaded.keep_awake, Timed::Until(1_796_100_000));
        assert!(loaded.keep_awake_lid);
    }
}
