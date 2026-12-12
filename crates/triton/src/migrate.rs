//! Versioned, idempotent config migrations tracked via `schema_version` in
//! `triton/config.json`.

use std::fs;
use std::path::Path;

use kdl::KdlDocument;
use serde_json::{Map, Value};
use tracing::warn;
use triton_design::color::{Scheme, Variant};

use crate::niri::binds::default_binds;
use crate::niri::files;
use crate::niri::input::Input;
use crate::niri::layout::Layout;
use crate::niri::owned::{self, GENERATED_HEADER};
use crate::niri::shortcuts::{Bind, bind_from, remove_bind, section_binds, set_bind};
use crate::niri::window_rules::{self, default_window_rules, parse_rule_node};
use crate::notice_apps::write_apps_to_map;
use crate::prefs::read_json;
use crate::state::BarMode;
use crate::util::fs_util;
pub(crate) use legacy::{load_legacy_notices_kdl, load_legacy_prefs_kdl};

/// Current config schema version.
pub const CURRENT_VERSION: u32 = 3;

/// What a single migration step produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationNote {
    pub changed: bool,
    pub summary: String,
}

/// Outcome of attempting a migration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrationOutcome {
    Applied,
    Failed(String),
}

/// Report for one migration executed by [`run_all`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub version: u32,
    pub name: &'static str,
    pub outcome: MigrationOutcome,
    pub changed: bool,
    pub summary: String,
}

/// A single versioned config migration.
pub struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub run: fn(&Path) -> Result<MigrationNote, String>,
}

/// Ordered registry of all config migrations.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "triton-config-to-json",
        run: migrate_v1,
    },
    Migration {
        version: 2,
        name: "niri-4-file-layout",
        run: migrate_v2,
    },
    Migration {
        version: 3,
        name: "niri-settings-before-window-rules",
        run: migrate_v3,
    },
];

fn config_json_path(config_root: &Path) -> std::path::PathBuf {
    config_root.join("triton/config.json")
}

fn read_schema_version(config_path: &Path) -> Result<u32, String> {
    let Some(map) =
        read_json(config_path).map_err(|err| format!("{}: {err}", config_path.display()))?
    else {
        return Ok(0);
    };
    let version = map
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    Ok(version)
}

fn write_json_map(path: &Path, map: &Map<String, Value>) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(&Value::Object(map.clone()))
        .map_err(|err| format!("serialize {}: {err}", path.display()))?;
    text.push('\n');
    fs_util::atomic_write(path, &text, "migrate")
        .map_err(|(op, p, err)| format!("{op} {}: {err}", p.display()))
}

fn set_schema_version(config_path: &Path, version: u32) -> Result<(), String> {
    let mut map = read_json(config_path)
        .map_err(|err| format!("{}: {err}", config_path.display()))?
        .unwrap_or_default();
    map.insert("schema_version".to_owned(), Value::from(version));
    write_json_map(config_path, &map)
}

/// Run all pending migrations (`m.version > current`) in order against
/// `config_root`. Stops on the first failure without bumping `schema_version`.
pub fn run_all(config_root: &Path) -> Vec<MigrationReport> {
    let config_path = config_json_path(config_root);
    let mut current = match read_schema_version(&config_path) {
        Ok(v) => v,
        Err(err) => {
            warn!(error = %err, "cannot read config.json schema_version; skipping migrations");
            if let Some(first) = MIGRATIONS.first() {
                return vec![MigrationReport {
                    version: first.version,
                    name: first.name,
                    outcome: MigrationOutcome::Failed(err.clone()),
                    changed: false,
                    summary: err,
                }];
            }
            return Vec::new();
        }
    };

    let mut reports = Vec::new();
    for m in MIGRATIONS {
        if m.version <= current {
            continue;
        }
        match (m.run)(config_root) {
            Ok(note) => {
                if let Err(err) = set_schema_version(&config_path, m.version) {
                    warn!(
                        version = m.version,
                        name = m.name,
                        error = %err,
                        "failed to update schema_version"
                    );
                    reports.push(MigrationReport {
                        version: m.version,
                        name: m.name,
                        outcome: MigrationOutcome::Failed(err.clone()),
                        changed: false,
                        summary: err,
                    });
                    break;
                }
                current = m.version;
                reports.push(MigrationReport {
                    version: m.version,
                    name: m.name,
                    outcome: MigrationOutcome::Applied,
                    changed: note.changed,
                    summary: note.summary,
                });
            }
            Err(err) => {
                warn!(
                    version = m.version,
                    name = m.name,
                    error = %err,
                    "config migration failed"
                );
                reports.push(MigrationReport {
                    version: m.version,
                    name: m.name,
                    outcome: MigrationOutcome::Failed(err.clone()),
                    changed: false,
                    summary: err,
                });
                break;
            }
        }
    }
    reports
}

/// v1: Migrate `triton/config.kdl` and `triton/notifications.kdl` into
/// `triton/config.json`, backing up legacy files (`*.pre-v1.bak`).
fn migrate_v1(config_root: &Path) -> Result<MigrationNote, String> {
    let triton_dir = config_root.join("triton");
    let json_path = triton_dir.join("config.json");
    let kdl_path = triton_dir.join("config.kdl");
    let notices_path = triton_dir.join("notifications.kdl");
    let toml_path = triton_dir.join("settings.toml");

    let mut root = read_json(&json_path)
        .map_err(|err| format!("{}: {err}", json_path.display()))?
        .unwrap_or_default();

    let mut migrated_parts: Vec<&'static str> = Vec::new();

    if kdl_path.exists() {
        if let Some(prefs) = load_legacy_prefs_kdl(&kdl_path) {
            prefs.write_missing_to_map(&mut root);
            migrated_parts.push("config.kdl");
        } else {
            warn!(path = %kdl_path.display(), "legacy config.kdl could not be parsed; backing up");
        }
    }

    if notices_path.exists() {
        let apps = load_legacy_notices_kdl(&notices_path);
        let has_apps = root
            .get("notifications")
            .and_then(Value::as_object)
            .and_then(|o| o.get("apps"))
            .is_some();
        if !apps.is_empty() && !has_apps {
            write_apps_to_map(&mut root, &apps);
            migrated_parts.push("notifications.kdl");
        }
    }

    let has_toml = toml_path.exists();
    if !migrated_parts.is_empty() {
        write_json_map(&json_path, &root)?;
    }

    if kdl_path.exists() {
        let bak = triton_dir.join("config.kdl.pre-v1.bak");
        fs::rename(&kdl_path, &bak)
            .map_err(|err| format!("backup {} to {}: {err}", kdl_path.display(), bak.display()))?;
    }
    if notices_path.exists() {
        let bak = triton_dir.join("notifications.kdl.pre-v1.bak");
        fs::rename(&notices_path, &bak).map_err(|err| {
            format!(
                "backup {} to {}: {err}",
                notices_path.display(),
                bak.display()
            )
        })?;
    }
    if has_toml {
        let bak = triton_dir.join("settings.toml.pre-v1.bak");
        fs::rename(&toml_path, &bak)
            .map_err(|err| format!("backup {} to {}: {err}", toml_path.display(), bak.display()))?;
    }

    let changed = !migrated_parts.is_empty() || has_toml;
    let summary = if migrated_parts.is_empty() {
        "initialized triton/config.json (schema v1)".to_owned()
    } else {
        format!(
            "migrated {} to triton/config.json",
            migrated_parts.join(" and ")
        )
    };
    Ok(MigrationNote { changed, summary })
}

const OBSOLETE_NIRI_FILES: &[&str] = &[
    "index.kdl",
    "base.kdl",
    "shortcuts.kdl",
    "colors.kdl",
    "layer-rules.kdl",
    "layout.kdl",
    "input.kdl",
    "cursor.kdl",
    "outputs.kdl",
];

fn is_legacy_niri_include(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.starts_with("//") || !trimmed.starts_with("include") {
        return false;
    }
    [
        "triton/window-rules.kdl",
        "triton/base.kdl",
        "triton/index.kdl",
    ]
    .iter()
    .any(|legacy| trimmed.contains(legacy))
}

fn read_legacy_cursor(path: &Path) -> Option<(String, u8)> {
    let text = fs::read_to_string(path).ok()?;
    let doc = KdlDocument::parse_v1(&text).ok()?;
    let cursor = doc.get("cursor")?;
    let mut theme = "default".to_owned();
    let mut size = 24u8;
    let mut found = false;
    for child in cursor.children().into_iter().flat_map(|c| c.nodes()) {
        let val = child.entries().first().map(kdl::KdlEntry::value);
        match (child.name().value(), val) {
            ("xcursor-theme", Some(kdl::KdlValue::String(name))) => {
                theme = name.clone();
                found = true;
            }
            ("xcursor-size", Some(kdl::KdlValue::Integer(sz))) => {
                size = u8::try_from(*sz).unwrap_or(size);
                found = true;
            }
            _ => {}
        }
    }
    found.then_some((theme, size))
}

fn read_legacy_outputs(path: &Path) -> String {
    let Ok(text) = fs::read_to_string(path) else {
        return String::new();
    };
    let Ok(doc) = KdlDocument::parse_v1(&text) else {
        return String::new();
    };
    let mut out = String::new();
    for node in doc.nodes() {
        if node.name().value() == "output" {
            out.push_str(&files::node_block(node, 0));
        }
    }
    out
}

/// v2: Collapse `niri/triton/` from 11 files + `shortcuts.kdl` down to 4 files
/// (`theme.kdl`, `binds.kdl`, `window-rules.kdl`, `settings.kdl`).
fn migrate_v2(config_root: &Path) -> Result<MigrationNote, String> {
    let niri_dir = config_root.join("niri");
    let triton_niri = niri_dir.join("triton");
    let config_kdl = niri_dir.join("config.kdl");

    let has_legacy_files = ["index.kdl", "base.kdl", "shortcuts.kdl"]
        .iter()
        .chain(OBSOLETE_NIRI_FILES.iter())
        .any(|f| triton_niri.join(f).exists());
    let has_legacy_includes = fs::read_to_string(&config_kdl).ok().is_some_and(|text| {
        text.lines().any(|l| {
            !l.trim_start().starts_with("//")
                && l.contains("include")
                && (l.contains("triton/index.kdl") || l.contains("triton/base.kdl"))
        })
    });

    if !has_legacy_files && !has_legacy_includes {
        return Ok(MigrationNote {
            changed: false,
            summary: "no legacy niri layout to migrate".to_owned(),
        });
    }

    fs::create_dir_all(&triton_niri)
        .map_err(|err| format!("mkdir {}: {err}", triton_niri.display()))?;

    // 1. Settings: layout + input + cursor + outputs -> triton/settings.kdl
    let mut layout = Layout::default();
    let mut custom_rules = Vec::new();
    let legacy_layout_path = triton_niri.join("layout.kdl");
    if let Ok(text) = fs::read_to_string(&legacy_layout_path) {
        layout.parse(&text);
        if let Ok(doc) = KdlDocument::parse_v1(&text) {
            for node in doc.nodes() {
                if node.name().value() == "window-rule"
                    && node
                        .children()
                        .is_some_and(|c| c.nodes().iter().any(|n| n.name().value() == "match"))
                    && let Some(rule) = parse_rule_node(node)
                {
                    custom_rules.push(rule);
                }
            }
        }
    }
    let input = fs::read_to_string(triton_niri.join("input.kdl"))
        .map(|text| Input::from_file_text(&text))
        .unwrap_or_default();
    let cursor = read_legacy_cursor(&triton_niri.join("cursor.kdl"));
    let outputs_kdl = read_legacy_outputs(&triton_niri.join("outputs.kdl"));
    owned::write_settings(
        &niri_dir,
        &layout,
        &input,
        cursor.as_ref().map(|(t, s)| (t.as_str(), *s)),
        &outputs_kdl,
    )
    .map_err(|err| format!("write settings.kdl: {err}"))?;

    // 2. Window rules: defaults + custom rules from legacy layout.kdl -> triton/window-rules.kdl
    let mut rules = default_window_rules();
    for rule in custom_rules {
        if !rules.contains(&rule) {
            rules.push(rule);
        }
    }
    owned::write_window_rules(&niri_dir, &rules)
        .map_err(|err| format!("write window-rules.kdl: {err}"))?;

    // 3. Binds: Dux Shell defaults + custom binds from shortcuts.kdl/binds.kdl -> triton/binds.kdl
    let mut binds = default_binds();
    let legacy_changes = if let Ok(text) = fs::read_to_string(triton_niri.join("shortcuts.kdl")) {
        LegacyChanges::parse_shortcuts_kdl(&text).unwrap_or_default()
    } else if let Ok(text) = fs::read_to_string(triton_niri.join("binds.kdl")) {
        LegacyChanges::parse_legacy_binds_kdl(&text)
    } else {
        LegacyChanges::default()
    };
    for removed in &legacy_changes.removed {
        remove_bind(&mut binds, removed);
    }
    for bind in legacy_changes.yours {
        set_bind(&mut binds, bind, None);
    }
    owned::write_binds(&niri_dir, &binds).map_err(|err| format!("write binds.kdl: {err}"))?;

    // 4. Theme: colors.kdl + layer-rules.kdl + recent-windows { off; } -> triton/theme.kdl
    let colors_path = triton_niri.join("colors.kdl");
    let layers_path = triton_niri.join("layer-rules.kdl");
    if colors_path.exists() || layers_path.exists() {
        let mut theme = String::from(GENERATED_HEADER);
        if let Ok(colors) = fs::read_to_string(&colors_path) {
            theme.push_str(colors.strip_prefix(GENERATED_HEADER).unwrap_or(&colors));
        }
        if let Ok(layers) = fs::read_to_string(&layers_path) {
            theme.push_str(layers.strip_prefix(GENERATED_HEADER).unwrap_or(&layers));
        }
        theme.push_str("recent-windows {\n    off\n}\n");
        let theme_path = triton_niri.join("theme.kdl");
        fs_util::atomic_write(&theme_path, &theme, "triton.kdl")
            .map_err(|(op, p, err)| format!("{op} {}: {err}", p.display()))?;
    } else {
        owned::write_theme(&niri_dir, &Scheme::DARK, Variant::Dark, BarMode::default())
            .map_err(|err| format!("write theme.kdl: {err}"))?;
    }

    // 5. Rewrite config.kdl replacing old includes with the 4 new include lines.
    if config_kdl.exists() {
        let before = fs::read_to_string(&config_kdl)
            .map_err(|err| format!("read {}: {err}", config_kdl.display()))?;
        let mut filtered: String = before
            .lines()
            .filter(|line| !is_legacy_niri_include(line))
            .collect::<Vec<_>>()
            .join("\n");
        if !filtered.is_empty() {
            filtered.push('\n');
        }
        fs_util::atomic_write(&config_kdl, &filtered, "triton.kdl")
            .map_err(|(op, p, err)| format!("{op} {}: {err}", p.display()))?;
        if let Err(err) = owned::ensure_include_lines(&config_kdl) {
            let _ = owned::restore(&config_kdl, &before);
            return Err(format!("update config.kdl includes: {err}"));
        }
        if let Some(why) = owned::niri_refuses(&config_kdl) {
            let _ = owned::restore(&config_kdl, &before);
            return Err(format!("niri rejected migrated config.kdl: {why}"));
        }
    }

    // 6. Delete obsolete files.
    for file in OBSOLETE_NIRI_FILES {
        let path = triton_niri.join(file);
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
    }

    // Ensure window_rules module is referenced (used above).
    let _ = window_rules::render_rules;

    Ok(MigrationNote {
        changed: true,
        summary: "migrated niri config to 4-file layout".to_owned(),
    })
}

fn is_active_include_for(line: &str, target: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.starts_with("//") && trimmed.starts_with("include") && trimmed.contains(target)
}

/// v3: Ensure `triton/settings.kdl` is included before `triton/window-rules.kdl`
/// so per-window rules override the global corner radius written to `settings.kdl`.
fn migrate_v3(config_root: &Path) -> Result<MigrationNote, String> {
    let config_kdl = config_root.join("niri").join("config.kdl");
    let Ok(before) = fs::read_to_string(&config_kdl) else {
        return Ok(MigrationNote {
            changed: false,
            summary: "no niri config.kdl to reorder".to_owned(),
        });
    };

    let mut lines: Vec<&str> = before.lines().collect();
    let rules_idx = lines
        .iter()
        .position(|l| is_active_include_for(l, "triton/window-rules.kdl"));
    let settings_idx = lines
        .iter()
        .position(|l| is_active_include_for(l, "triton/settings.kdl"));

    let (Some(r), Some(s)) = (rules_idx, settings_idx) else {
        return Ok(MigrationNote {
            changed: false,
            summary: "niri include order already up to date".to_owned(),
        });
    };
    if s < r {
        return Ok(MigrationNote {
            changed: false,
            summary: "niri include order already up to date".to_owned(),
        });
    }

    lines.swap(r, s);
    let mut after = lines.join("\n");
    if before.ends_with('\n') {
        after.push('\n');
    }

    fs_util::atomic_write(&config_kdl, &after, "triton.kdl")
        .map_err(|(op, p, err)| format!("{op} {}: {err}", p.display()))?;
    if let Some(why) = owned::niri_refuses(&config_kdl) {
        let _ = owned::restore(&config_kdl, &before);
        return Err(format!("niri rejected reordered config.kdl: {why}"));
    }

    Ok(MigrationNote {
        changed: true,
        summary: "moved triton/settings.kdl before triton/window-rules.kdl".to_owned(),
    })
}

/// How `binds.kdl` used to mark a line as the user's choice, before
/// `triton/binds.kdl` became directly editable.
const LEGACY_YOURS: &str = " // yours";
/// How it used to mark a shipped shortcut the user took away.
const LEGACY_REMOVED: &str = "// removed ";
/// What a turned-off shortcut used to do as a tombstone.
const NOTHING: &str = "spawn \"true\";";

/// Legacy `shortcuts.kdl` / `binds.kdl` changes extracted for migration v2.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct LegacyChanges {
    pub yours: Vec<Bind>,
    pub removed: Vec<String>,
}

impl LegacyChanges {
    /// Parse legacy `shortcuts.kdl`, skipping `spawn "true";` tombstones.
    pub fn parse_shortcuts_kdl(file: &str) -> Result<Self, kdl::KdlError> {
        let doc = KdlDocument::parse_v1(file)?;
        let mut changes = Self::default();
        for node in doc.nodes() {
            match node.name().value() {
                "yours" => changes.yours.extend(
                    section_binds(node).filter(|b| b.title != Some(None) || b.action != NOTHING),
                ),
                "removed" => changes.removed.extend(
                    node.entries()
                        .iter()
                        .filter(|e| e.name().is_none())
                        .filter_map(|e| e.value().as_string().map(str::to_owned)),
                ),
                other => warn!(node = other, "unknown section in legacy shortcuts.kdl"),
            }
        }
        Ok(changes)
    }

    /// Parse legacy `binds.kdl` lines marked with `// yours` or `// removed`.
    pub fn parse_legacy_binds_kdl(file: &str) -> Self {
        let mut changes = Self::default();
        for line in file.lines().map(str::trim) {
            if let Some(key) = line.strip_prefix(LEGACY_REMOVED) {
                changes.removed.push(key.to_owned());
            } else if let Some(bind) = line.strip_suffix(LEGACY_YOURS) {
                match KdlDocument::parse_v1(bind) {
                    Ok(doc) => changes.yours.extend(
                        doc.nodes()
                            .iter()
                            .map(bind_from)
                            .filter(|b| b.title != Some(None) || b.action != NOTHING),
                    ),
                    Err(err) => warn!(line = bind, error = %err, "unreadable shortcut"),
                }
            }
        }
        changes
    }
}

mod legacy {
    use super::*;
    use crate::notice_apps::{NoticeApp, urgency_from};
    use crate::prefs::*;
    use crate::schedule::Schedule;
    use crate::settings::Page;
    use kdl::KdlValue;
    use std::time::Duration;
    fn kdl_value<'a>(doc: &'a KdlDocument, section: &str, key: &str) -> Option<&'a KdlValue> {
        doc.get(section)?.children()?.get(key)?.get(0)
    }

    /// Read a legacy `triton/config.kdl` file into [`Prefs`], for v1 migration.
    /// Returns `None` if the file does not exist or cannot be parsed as KDL.
    pub(crate) fn load_legacy_prefs_kdl(path: &Path) -> Option<Prefs> {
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
        if let Some(on) = kdl_value(&doc, "appearance", "reduce-motion").and_then(KdlValue::as_bool)
        {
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
        if let Some(on) =
            kdl_value(&doc, "power", "saver-on-low-battery").and_then(KdlValue::as_bool)
        {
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

    /// Read a legacy `triton/notifications.kdl` file, for v1 migration.
    pub(crate) fn load_legacy_notices_kdl(path: &Path) -> Vec<NoticeApp> {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| text.parse::<KdlDocument>().ok())
            .map_or_else(Vec::new, |doc| read_kdl(&doc))
    }

    fn read_kdl(doc: &KdlDocument) -> Vec<NoticeApp> {
        doc.nodes()
            .iter()
            .filter(|node| node.name().value() == "app")
            .filter_map(|node| {
                let flag = |key| node.get(key).and_then(KdlValue::as_bool) != Some(false);
                Some(NoticeApp {
                    name: node.get(0)?.as_string()?.to_owned(),
                    enabled: flag("enabled"),
                    banners: flag("banners"),
                    history: flag("history"),
                    urgency: node
                        .get("urgency")
                        .and_then(KdlValue::as_string)
                        .and_then(urgency_from),
                })
            })
            .collect()
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn legacy_shortcuts_kdl_skips_tombstones() {
        let file = "yours {\n    Mod+T { spawn \"foot\"; }\n    Super+X hotkey-overlay-title=null { spawn \"true\"; }\n}\nremoved \"Super+A\"\n";
        let changes = LegacyChanges::parse_shortcuts_kdl(file).expect("parses");
        assert_eq!(changes.yours.len(), 1);
        assert_eq!(changes.yours[0].key, "Mod+T");
        assert_eq!(changes.removed, ["Super+A"]);
    }

    use super::*;
    use crate::notice_apps::NoticeApps;
    use crate::prefs::Prefs;
    use triton_design::color::Variant;
    use triton_services::Urgency;

    #[test]
    fn v0_to_v1_migrates_kdl_and_notifications_and_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let triton_dir = root.join("triton");
        fs::create_dir_all(&triton_dir).expect("mkdir");

        fs::write(
            triton_dir.join("config.kdl"),
            r#"
appearance {
    mode "light"
    reduce-motion #true
}
bar {
    mode "pinned"
    key-hints #false
}
privacy {
    lock-delay 60
}
"#,
        )
        .expect("write config.kdl");

        fs::write(
            triton_dir.join("notifications.kdl"),
            "app \"Signal\" enabled=#true banners=#false history=#true urgency=\"critical\"\n",
        )
        .expect("write notifications.kdl");

        fs::write(triton_dir.join("settings.toml"), "old = true\n").expect("write settings.toml");

        let first = run_all(root);
        assert_eq!(first.len(), 3);
        assert_eq!(first[0].version, 1);
        assert_eq!(first[0].name, "triton-config-to-json");
        assert_eq!(first[0].outcome, MigrationOutcome::Applied);
        assert!(first[0].changed);
        assert_eq!(first[1].version, 2);
        assert_eq!(first[1].name, "niri-4-file-layout");
        assert_eq!(first[1].outcome, MigrationOutcome::Applied);
        assert!(!first[1].changed);
        assert_eq!(first[2].version, 3);
        assert_eq!(first[2].name, "niri-settings-before-window-rules");
        assert_eq!(first[2].outcome, MigrationOutcome::Applied);
        assert!(!first[2].changed);

        // Legacy files were backed up.
        assert!(!triton_dir.join("config.kdl").exists());
        assert!(triton_dir.join("config.kdl.pre-v1.bak").exists());
        assert!(!triton_dir.join("notifications.kdl").exists());
        assert!(triton_dir.join("notifications.kdl.pre-v1.bak").exists());
        assert!(!triton_dir.join("settings.toml").exists());
        assert!(triton_dir.join("settings.toml.pre-v1.bak").exists());

        // config.json has schema_version: 3, prefs, and notifications.
        let json_path = triton_dir.join("config.json");
        assert!(json_path.exists());
        let raw = fs::read_to_string(&json_path).expect("read json");
        let parsed: Value = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(parsed["schema_version"], 3);

        let prefs = Prefs::load(&json_path);
        assert_eq!(prefs.variant, Variant::Light);
        assert!(prefs.reduce_motion);
        assert_eq!(prefs.bar_mode, crate::state::BarMode::Pinned);
        assert!(!prefs.key_hints);
        assert_eq!(prefs.lock_delay, 60);

        let apps = NoticeApps::load(json_path.clone());
        let signal = apps.get("Signal").expect("Signal migrated");
        assert!(signal.enabled);
        assert!(!signal.banners);
        assert!(signal.history);
        assert_eq!(signal.urgency, Some(Urgency::Critical));

        // Second run is a complete no-op.
        let second = run_all(root);
        assert!(second.is_empty());
        assert_eq!(fs::read_to_string(&json_path).expect("read"), raw);
    }

    #[test]
    fn fresh_config_root_sets_schema_version_and_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();

        let first = run_all(root);
        assert_eq!(first.len(), 3);
        assert_eq!(first[0].outcome, MigrationOutcome::Applied);
        assert!(!first[0].changed);
        assert_eq!(first[1].outcome, MigrationOutcome::Applied);
        assert!(!first[1].changed);
        assert_eq!(first[2].outcome, MigrationOutcome::Applied);
        assert!(!first[2].changed);

        let json_path = root.join("triton/config.json");
        let parsed: Value =
            serde_json::from_str(&fs::read_to_string(&json_path).expect("read")).expect("json");
        assert_eq!(parsed["schema_version"], 3);

        let second = run_all(root);
        assert!(second.is_empty());
    }

    #[test]
    fn v2_migrates_legacy_niri_files_to_4_file_layout_and_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let niri_dir = root.join("niri");
        let triton_niri = niri_dir.join("triton");
        fs::create_dir_all(&triton_niri).expect("mkdir");
        fs::create_dir_all(root.join("triton")).expect("mkdir");
        fs::write(
            root.join("triton/config.json"),
            "{\n  \"schema_version\": 1\n}\n",
        )
        .expect("write config.json");

        fs::write(
            niri_dir.join("config.kdl"),
            "include optional=true \"triton/window-rules.kdl\"\n\
             include optional=true \"triton/base.kdl\"\n\
             prefer-no-csd\n\
             include optional=true \"triton/index.kdl\"\n",
        )
        .expect("write config.kdl");

        fs::write(triton_niri.join("index.kdl"), "include \"binds.kdl\"\n").expect("index");
        fs::write(triton_niri.join("base.kdl"), "// base\n").expect("base");
        fs::write(
            triton_niri.join("colors.kdl"),
            "// Written by triton.\nlayout {\n    background-color \"transparent\"\n}\n",
        )
        .expect("colors");
        fs::write(
            triton_niri.join("layer-rules.kdl"),
            "// Written by triton.\nlayer-rule {\n    match namespace=\"^triton-bar$\"\n}\n",
        )
        .expect("layer-rules");
        fs::write(
            triton_niri.join("layout.kdl"),
            "layout {\n    gaps 20\n}\n\
             window-rule {\n    match app-id=\"^org\\\\.mozilla\\\\.firefox$\"\n    open-maximized true\n}\n",
        )
        .expect("layout");
        fs::write(
            triton_niri.join("input.kdl"),
            "input {\n    focus-follows-mouse max-scroll-amount=\"0%\"\n}\n",
        )
        .expect("input");
        fs::write(
            triton_niri.join("cursor.kdl"),
            "cursor {\n    xcursor-theme \"Adwaita\"\n    xcursor-size 32\n}\n",
        )
        .expect("cursor");
        fs::write(
            triton_niri.join("outputs.kdl"),
            "output \"eDP-1\" {\n    scale 2\n}\n",
        )
        .expect("outputs");
        fs::write(
            triton_niri.join("shortcuts.kdl"),
            "yours {\n    Mod+G { spawn \"gimp\"; }\n    Super+X hotkey-overlay-title=null { spawn \"true\"; }\n}\n\
             removed \"Mod+B\"\n",
        )
        .expect("shortcuts");

        let reports = run_all(root);
        assert_eq!(reports.len(), 2);
        assert_eq!(reports[0].version, 2);
        assert_eq!(reports[0].outcome, MigrationOutcome::Applied);
        assert!(reports[0].changed);
        assert_eq!(reports[1].version, 3);
        assert_eq!(reports[1].outcome, MigrationOutcome::Applied);
        assert!(!reports[1].changed);

        // Obsolete files are deleted.
        for obsolete in OBSOLETE_NIRI_FILES {
            assert!(
                !triton_niri.join(obsolete).exists(),
                "{obsolete} should be deleted"
            );
        }

        // The 4 new files exist and hold migrated data.
        assert!(triton_niri.join("theme.kdl").exists());
        let theme = fs::read_to_string(triton_niri.join("theme.kdl")).expect("theme");
        assert!(theme.contains("recent-windows"));
        assert!(theme.contains("triton-bar"));

        let settings = fs::read_to_string(triton_niri.join("settings.kdl")).expect("settings");
        assert!(settings.contains("gaps 20"));
        assert!(settings.contains("focus-follows-mouse"));
        assert!(settings.contains("xcursor-theme \"Adwaita\""));
        assert!(settings.contains("output \"eDP-1\""));

        let rules = fs::read_to_string(triton_niri.join("window-rules.kdl")).expect("rules");
        assert!(rules.contains("firefox"));
        assert!(rules.contains(&crate::settings::APP_ID.replace('.', r"\\.")));

        let binds = fs::read_to_string(triton_niri.join("binds.kdl")).expect("binds");
        assert!(binds.contains("Mod+G"));
        assert!(binds.contains("spawn \"gimp\";"));
        assert!(!binds.contains("spawn \"true\";"));
        assert!(!binds.contains("Mod+B {"));

        let cfg = fs::read_to_string(niri_dir.join("config.kdl")).expect("config.kdl");
        assert!(!cfg.contains("triton/index.kdl"));
        assert!(!cfg.contains("triton/base.kdl"));
        for (file, _) in owned::INCLUDE_LINES {
            assert!(cfg.contains(file), "missing include for {file}");
        }
        assert!(
            owned::niri_accepts(&niri_dir.join("config.kdl")),
            "migrated config.kdl must pass niri validate:\n{cfg}"
        );

        // Idempotent on second run.
        let second = run_all(root);
        assert!(second.is_empty());
    }

    #[test]
    fn v3_reorders_settings_before_window_rules_and_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let niri_dir = root.join("niri");
        fs::create_dir_all(&niri_dir).expect("mkdir niri");
        fs::create_dir_all(root.join("triton")).expect("mkdir triton");
        fs::write(
            root.join("triton/config.json"),
            "{\n  \"schema_version\": 2\n}\n",
        )
        .expect("write config.json");
        fs::write(
            niri_dir.join("config.kdl"),
            "prefer-no-csd\n\
             include optional=true \"triton/theme.kdl\"\n\
             include optional=true \"triton/binds.kdl\"\n\
             include optional=true \"triton/window-rules.kdl\"\n\
             include optional=true \"triton/settings.kdl\"\n",
        )
        .expect("write config.kdl");

        let reports = run_all(root);
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].version, 3);
        assert_eq!(reports[0].outcome, MigrationOutcome::Applied);
        assert!(reports[0].changed);

        let cfg = fs::read_to_string(niri_dir.join("config.kdl")).expect("read");
        let settings_pos = cfg.find("triton/settings.kdl").expect("settings");
        let rules_pos = cfg.find("triton/window-rules.kdl").expect("window-rules");
        assert!(
            settings_pos < rules_pos,
            "settings.kdl must precede window-rules.kdl:\n{cfg}"
        );
        assert!(owned::niri_accepts(&niri_dir.join("config.kdl")));

        // Idempotent on second run.
        assert!(run_all(root).is_empty());
    }

    #[test]
    fn corrupt_config_json_stops_without_overwriting() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let triton_dir = root.join("triton");
        fs::create_dir_all(&triton_dir).expect("mkdir");
        let json_path = triton_dir.join("config.json");
        fs::write(&json_path, "{broken json").expect("write");

        let reports = run_all(root);
        assert_eq!(reports.len(), 1);
        assert!(matches!(reports[0].outcome, MigrationOutcome::Failed(_)));
        assert_eq!(
            fs::read_to_string(&json_path).expect("read"),
            "{broken json"
        );
    }
}
