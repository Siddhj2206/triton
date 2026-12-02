//! Triton's owned niri config writer (ADR-0004).
//!
//! Triton configures niri exclusively through generated files it owns under
//! `<niri config dir>/triton/`: `index.kdl` (the entry point the user's
//! `config.kdl` includes), `binds.kdl`, `colors.kdl`, `layer-rules.kdl`, `window-rules.kdl`, `layout.kdl` and others.
//! The user's hand-written `config.kdl` is touched once at most — `install`
//! appends `include optional=true "triton/index.kdl"` and puts
//! [`DEFAULTS_LINE`] at the top — and every later mutation only regenerates
//! owned files, which niri watches and live-reloads.
//!
//! Generated files are deterministic renders written atomically (temp file in
//! the same directory, `fsync`, `rename`), so no validate/swap/rollback
//! transaction is needed; `niri validate -c` is the dev-time oracle.
//!
//! Every function takes an explicit target directory so tests and the isolated
//! nested session run against scratch roots and never touch the host's
//! `~/.config/niri`.

use crate::displays::{self, Display};
use crate::niri_files;
use crate::niri_input::Input;
use crate::niri_layout::Layout;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;
use triton_design::color::{Color, Scheme, Variant, with_alpha};
use triton_design::material::Material;

use crate::fs_util;
use crate::panel::PanelKind;
use crate::shortcuts::{Bind, Changes, Config};
use crate::state::{BarMode, SurfaceRole};

/// Directory inside the niri config dir that Triton owns outright.
pub const OWNED_DIR: &str = "triton";

/// The line Triton appends to the user's `config.kdl`: its settings come last
/// and win.
///
/// `optional=true` requires niri 26.04+; the include survives a missing
/// `triton/` directory so a broken generation can never wedge the session.
pub const INCLUDE_LINE: &str = "include optional=true \"triton/index.kdl\"";

/// The line Triton puts at the top of the user's `config.kdl`: its default
/// window rules come first, so the user's own rules win over them.
pub const DEFAULTS_LINE: &str = "include optional=true \"triton/window-rules.kdl\"";

const GENERATED_HEADER: &str =
    "// Written by triton. Changes here are overwritten; use the settings app.\n";

/// Errors produced while writing owned files or installing the include line.
#[derive(Debug, Error)]
pub enum NiriConfigError {
    /// A filesystem operation failed; `path` is the file or directory involved.
    #[error("{op} failed for {}: {source}", path.display())]
    Io {
        /// What was attempted (`"create directory"`, `"read"`, `"write"`, `"rename"`).
        op: &'static str,
        /// The file or directory the operation targeted.
        path: PathBuf,
        /// The underlying IO error.
        source: std::io::Error,
    },
    /// What was about to be written does not pass `niri validate`.
    #[error("niri does not accept the new {}", .0.display())]
    Rejected(PathBuf),
}

impl NiriConfigError {
    fn io(op: &'static str, path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { op, path, source }
    }
}

/// Resolve the niri config directory: `$XDG_CONFIG_HOME/niri`, falling back to
/// `~/.config/niri`. `None` when neither variable is set.
///
/// Callers that need an explicit dir (tests, the nested dev session) should
/// pass their own path to the writers instead of calling this.
pub fn niri_config_dir() -> Option<PathBuf> {
    triton_services::xdg::config_home().map(|dir| dir.join("niri"))
}

/// Render `triton/index.kdl`: the entry point included by `config.kdl`.
///
/// Nested includes resolve relative to `index.kdl`'s own directory and are
/// `optional` so one bad file can never block the rest.
pub fn render_index() -> String {
    format!(
        "{GENERATED_HEADER}\
include optional=true \"layer-rules.kdl\"\n\
include optional=true \"layout.kdl\"\n\
include optional=true \"binds.kdl\"\n\
include optional=true \"colors.kdl\"\n\
include optional=true \"outputs.kdl\"\n\
include optional=true \"input.kdl\"\n\
include optional=true \"cursor.kdl\"\n"
    )
}

/// The shortcuts Triton ships with.
pub fn shipped_binds() -> Vec<Bind> {
    BINDS
        .iter()
        .map(|bind| {
            let action = match bind.action {
                Action::Spawn(argv) => {
                    let args: String = argv.iter().map(|arg| format!(" \"{arg}\"")).collect();
                    format!("spawn{args};")
                }
                Action::Niri(action) => format!("{action};"),
            };
            // Hardware keys work behind a lock screen too, and so does asking
            // for the lock again, the way back if the lock screen has died.
            // `triton msg lock` locks by itself when no shell answers.
            let locked = bind.key.starts_with("XF86") || bind.key == "Super+Alt+L";
            Bind {
                title: bind.overlay_title.map(|title| Some(title.to_owned())),
                options: if locked {
                    "allow-when-locked=true".to_owned()
                } else {
                    String::new()
                },
                ..Bind::new(bind.key, action)
            }
        })
        .collect()
}

/// Render `triton/binds.kdl` as Triton ships it.
///
/// `Super+B` toggles the bar and `Super+V` opens clipboard history through
/// `triton msg`; `Super+Shift+V` toggles niri's floating window mode natively.
pub fn render_binds() -> String {
    render_binds_with(&Changes::default(), &Config::default())
}

/// Render `triton/binds.kdl` with the user's changes.
pub fn render_binds_with(changes: &Changes, config: &Config) -> String {
    let mut out = String::from(GENERATED_HEADER);
    out.push_str("binds {\n");
    out.push_str(&changes.lines(&shipped_binds(), config));
    out.push_str("}\n");
    // Alt+Tab is Triton's switcher, not niri's.
    out.push_str("recent-windows {\n    off\n}\n");
    out
}

/// The user's changes as `binds.kdl` holds them.
pub fn read_changes(config_dir: &Path) -> Changes {
    fs::read_to_string(config_dir.join(OWNED_DIR).join("binds.kdl"))
        .map_or_else(|_| Changes::default(), |file| Changes::parse(&file))
}

/// Keep these shortcut changes, if niri accepts the file they make.
pub fn write_binds(config_dir: &Path, changes: &Changes) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let binds = render_binds_with(changes, &Config::read(config_dir));
    write_checked(&owned.join("binds.kdl"), &binds)
}

/// Replace `path` only with something niri accepts: a file it refuses would
/// take the whole config with it.
fn write_checked(path: &Path, contents: &str) -> Result<(), NiriConfigError> {
    let trial = path.with_extension("kdl.check");
    atomic_write(&trial, contents)?;
    let accepted = niri_accepts(&trial);
    let _ = fs::remove_file(&trial);
    if !accepted {
        return Err(NiriConfigError::Rejected(path.to_path_buf()));
    }
    atomic_write(path, contents)
}

/// Render `triton/colors.kdl` from a [`Scheme`]: niri's accent, shadow, and
/// backdrop colors harmonized with the live Material 3 theme.
///
/// Focus ring, border, and tab indicators take `primary`/`outline`/`error`,
/// window shadows take the floating-material shadow color, the insert hint is
/// a translucent `primary`, and the overview backdrop takes `surface`.
pub fn render_colors(scheme: &Scheme) -> String {
    let active = hex8(scheme.primary);
    let inactive = hex8(scheme.outline);
    let urgent = hex8(scheme.error);
    let hint = hex8(with_alpha(scheme.primary, 0.5));
    let shadow = Material::Glass
        .shadow()
        .map_or_else(|| hex8(Color::BLACK), |token| hex8(token.color));
    let backdrop = hex8(scheme.surface);

    format!(
        "{GENERATED_HEADER}\
layout {{
    background-color \"transparent\"
    focus-ring {{
        active-color \"{active}\"
        inactive-color \"{inactive}\"
        urgent-color \"{urgent}\"
    }}
    border {{
        active-color \"{active}\"
        inactive-color \"{inactive}\"
        urgent-color \"{urgent}\"
    }}
    tab-indicator {{
        active-color \"{active}\"
        inactive-color \"{inactive}\"
        urgent-color \"{urgent}\"
    }}
    shadow {{
        color \"{shadow}\"
    }}
    insert-hint {{
        color \"{hint}\"
    }}
}}
overview {{
    backdrop-color \"{backdrop}\"
    workspace-shadow {{
        off
    }}
}}
"
    )
}

/// Render `triton/layer-rules.kdl` from [`triton_design::MaterialSpec`] values.
///
/// Each Triton layer-shell namespace gets `xray` from its material's spec
/// (Mica `true`, Glass/Thick `false`) and nothing else. Rule-side
/// `blur` is never emitted: blur regions are submitted per-surface via
/// `ext-background-effect-v1`, which niri follows exactly. A rule's blur would
/// follow the layer surface's rectangle instead, shadow margins included
/// (niri's `docs/wiki/Window-Effects.md`).
///
/// `bar_mode` selects the bar's material: `Pinned` is a Mica strip while
/// `Autohide` is floating Glass islands; `Hidden` leaves the (unmounted) Glass
/// rule in place.
pub fn render_layer_rules(variant: Variant, bar_mode: BarMode) -> String {
    let bar_material = match bar_mode {
        BarMode::Pinned => Material::Mica,
        BarMode::Autohide | BarMode::Hidden => Material::Glass,
    };
    let panels = PanelKind::ALL
        .into_iter()
        .filter(|kind| !kind.hangs())
        .map(|kind| (kind.namespace(), kind.material()));
    let surfaces = [
        (SurfaceRole::Bar.namespace(), bar_material),
        (SurfaceRole::Osd.namespace(), Material::Glass),
        (SurfaceRole::Preview.namespace(), Material::Glass),
        (SurfaceRole::Switcher.namespace(), Material::Thick),
        (SurfaceRole::Popout.namespace(), Material::Glass),
    ]
    .into_iter()
    .chain(panels);

    let mut out = String::from(GENERATED_HEADER);
    // The wallpaper stays put behind the workspaces, and fills the overview.
    let _ = write!(
        out,
        "layer-rule {{\n    match namespace=\"^{}$\"\n    place-within-backdrop true\n}}\n",
        SurfaceRole::Background.namespace()
    );
    for (namespace, material) in surfaces {
        render_layer_rule(&mut out, namespace, material, variant);
    }
    out
}

/// Render `triton/window-rules.kdl`: blur behind whatever a window leaves
/// see-through (GTK apps' glass), and Settings and the System Monitor
/// floating at their own size. These
/// are defaults: it is an app like any other, so `config.kdl` includes this file
/// first ([`DEFAULTS_LINE`]), before the user's window rules, and its shape is
/// left to them.
pub fn render_window_rules() -> String {
    let mut out = format!(
        "{GENERATED_HEADER}window-rule {{\n    draw-border-with-background false\n    \
         background-effect {{\n        blur true\n    }}\n}}\n"
    );
    // Triton's own windows float at their own size.
    let monitor = (
        triton_design::metric::system_monitor::WIDTH as u32,
        triton_design::metric::system_monitor::HEIGHT as u32,
    );
    for (app_id, (width, height)) in [
        (crate::settings::APP_ID, crate::settings::SIZE),
        (crate::system_monitor::APP_ID, monitor),
    ] {
        let _ = write!(
            out,
            "window-rule {{\n    match app-id=\"^{}$\"\n    \
             open-floating true\n    default-column-width {{ fixed {width}; }}\n    \
             default-window-height {{ fixed {height}; }}\n}}\n",
            app_id.replace('.', r"\\."),
        );
    }
    out
}

/// Atomically write all five owned files under `<config_dir>/triton/`.
///
/// Returns the owned directory. Creates `config_dir` (and parents) if missing.
pub fn write_owned_files(
    config_dir: &Path,
    scheme: &Scheme,
    variant: Variant,
    bar_mode: BarMode,
) -> Result<PathBuf, NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    atomic_write(&owned.join("index.kdl"), &render_index())?;
    // The user's shortcuts live in this file; carry them over.
    let binds = render_binds_with(&read_changes(config_dir), &Config::read(config_dir));
    atomic_write(&owned.join("binds.kdl"), &binds)?;
    atomic_write(&owned.join("window-rules.kdl"), &render_window_rules())?;
    atomic_write(&owned.join("colors.kdl"), &render_colors(scheme))?;
    atomic_write(
        &owned.join("layer-rules.kdl"),
        &render_layer_rules(variant, bar_mode),
    )?;
    // Written when a display setup is kept; nothing to say until then.
    let outputs = owned.join("outputs.kdl");
    if !outputs.exists() {
        atomic_write(&outputs, GENERATED_HEADER)?;
    }
    let cursor = owned.join("cursor.kdl");
    if !cursor.exists() {
        atomic_write(&cursor, GENERATED_HEADER)?;
    }
    // As is this, with the first input setting changed.
    for later in ["input.kdl", "layout.kdl"] {
        let path = owned.join(later);
        if !path.exists() {
            atomic_write(&path, GENERATED_HEADER)?;
        }
    }
    Ok(owned)
}

/// The cursor theme and size niri is told, or its defaults.
pub fn read_cursor(config_dir: &Path) -> (String, u8) {
    let mut cursor = ("default".to_owned(), 24);
    // The file Triton writes comes last, wherever it is included.
    let ours = config_dir.join(OWNED_DIR).join("cursor.kdl");
    let mut take = |node: &kdl::KdlNode| {
        if node.name().value() != "cursor" {
            return;
        }
        for child in node.children().into_iter().flat_map(|c| c.nodes()) {
            let value = child.entries().first().map(kdl::KdlEntry::value);
            match (child.name().value(), value) {
                ("xcursor-theme", Some(kdl::KdlValue::String(name))) => cursor.0.clone_from(name),
                ("xcursor-size", Some(kdl::KdlValue::Integer(size))) => {
                    cursor.1 = u8::try_from(*size).unwrap_or(cursor.1);
                }
                _ => {}
            }
        }
    };
    niri_files::walk(config_dir, &ours, &mut |found| {
        if let niri_files::Found::Node(_, node) = found {
            take(node);
        }
    });
    let text = fs::read_to_string(&ours).unwrap_or_default();
    if let Ok(doc) = kdl::KdlDocument::parse_v1(&text) {
        doc.nodes().iter().for_each(take);
    }
    cursor
}

fn render_cursor(theme: &str, size: u8) -> String {
    let theme = niri_files::quoted(theme);
    format!("{GENERATED_HEADER}cursor {{\n    xcursor-theme {theme}\n    xcursor-size {size}\n}}\n")
}

/// Keep this cursor, if niri accepts the file.
pub fn write_cursor(config_dir: &Path, theme: &str, size: u8) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    write_checked(&owned.join("cursor.kdl"), &render_cursor(theme, size))?;
    atomic_write(&owned.join("index.kdl"), &render_index())
}

/// Keep these input settings, if niri accepts them.
pub fn write_input(config_dir: &Path, input: &Input) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    write_checked(&owned.join("input.kdl"), &input.render(GENERATED_HEADER))?;
    atomic_write(&owned.join("index.kdl"), &render_index())
}

pub fn write_layout(config_dir: &Path, layout: &Layout) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    write_checked(&owned.join("layout.kdl"), &layout.render(GENERATED_HEADER))?;
    atomic_write(&owned.join("index.kdl"), &render_index())
}

/// Keep this display setup: rewrite `triton/outputs.kdl`, with the screens
/// that are away left as they were.
pub fn write_outputs(config_dir: &Path, displays: &[Display]) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let path = owned.join("outputs.kdl");
    let before = fs::read_to_string(&path).unwrap_or_default();
    let after = displays::render(GENERATED_HEADER, displays, &before);
    write_checked(&path, &after)?;
    atomic_write(&owned.join("index.kdl"), &render_index())
}

/// Regenerate only `triton/colors.kdl` — the live-theming seam used when a new
/// [`Scheme`] is extracted from the wallpaper.
pub fn write_colors(config_dir: &Path, scheme: &Scheme) -> Result<PathBuf, NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let path = owned.join("colors.kdl");
    atomic_write(&path, &render_colors(scheme))?;
    Ok(path)
}

/// Regenerate only `triton/layer-rules.kdl` — e.g. when the bar mode changes
/// between Mica (`Pinned`) and Glass (`Autohide`) materials.
pub fn write_layer_rules(
    config_dir: &Path,
    variant: Variant,
    bar_mode: BarMode,
) -> Result<PathBuf, NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let path = owned.join("layer-rules.kdl");
    atomic_write(&path, &render_layer_rules(variant, bar_mode))?;
    Ok(path)
}

/// One-time startup install (ADR-0004): write all owned files and append
/// [`INCLUDE_LINE`] to `config.kdl` at most once.
///
/// Idempotent: if any line already references `triton/index.kdl` — including a
/// commented-out one the user disabled on purpose — nothing is appended and
/// every other byte of the user's file is preserved verbatim.
pub fn install(
    config_dir: &Path,
    scheme: &Scheme,
    variant: Variant,
    bar_mode: BarMode,
) -> Result<(), NiriConfigError> {
    write_owned_files(config_dir, scheme, variant, bar_mode)?;
    ensure_include_line(&config_dir.join("config.kdl"))
}

/// Resolved board shortcuts rendered into `triton/binds.kdl`.
const BINDS: &[Shipped] = &[
    Shipped {
        key: "Super+X",
        overlay_title: Some("Triton: Power Menu"),
        action: Action::Spawn(&["triton", "msg", "panel", "power-menu"]),
    },
    Shipped {
        key: "Super+Space",
        overlay_title: Some("Triton: Launcher"),
        action: Action::Spawn(&["triton", "msg", "panel", "launcher"]),
    },
    Shipped {
        key: "Super+A",
        overlay_title: Some("Triton: Quick Settings"),
        action: Action::Spawn(&["triton", "msg", "panel", "quick-settings"]),
    },
    Shipped {
        key: "Super+N",
        overlay_title: Some("Triton: Notifications"),
        action: Action::Spawn(&["triton", "msg", "panel", "notifications"]),
    },
    Shipped {
        key: "Alt+Tab",
        overlay_title: Some("Triton: Switch Window"),
        action: Action::Spawn(&["triton", "msg", "switcher", "next"]),
    },
    Shipped {
        key: "Alt+Shift+Tab",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "switcher", "previous"]),
    },
    Shipped {
        key: "Alt+Grave",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "switcher", "same-app"]),
    },
    Shipped {
        key: "Super+Comma",
        overlay_title: Some("Triton: Settings"),
        action: Action::Spawn(&["triton", "msg", "settings"]),
    },
    Shipped {
        key: "Super+Alt+L",
        overlay_title: Some("Triton: Lock"),
        action: Action::Spawn(&["triton", "msg", "lock"]),
    },
    Shipped {
        key: "XF86AudioRaiseVolume",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "volume", "up"]),
    },
    Shipped {
        key: "XF86AudioLowerVolume",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "volume", "down"]),
    },
    Shipped {
        key: "XF86AudioMute",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "volume", "mute"]),
    },
    Shipped {
        key: "XF86AudioMicMute",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "mic-mute"]),
    },
    Shipped {
        key: "XF86MonBrightnessUp",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "brightness", "up"]),
    },
    Shipped {
        key: "XF86MonBrightnessDown",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "brightness", "down"]),
    },
    Shipped {
        key: "XF86AudioPlay",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "media", "play-pause"]),
    },
    Shipped {
        key: "XF86AudioNext",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "media", "next"]),
    },
    Shipped {
        key: "XF86AudioPrev",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "media", "previous"]),
    },
    Shipped {
        key: "Super+B",
        overlay_title: Some("Triton: Toggle Bar"),
        action: Action::Spawn(&["triton", "msg", "bar", "toggle"]),
    },
    Shipped {
        key: "Super+V",
        overlay_title: Some("Triton: Clipboard History"),
        action: Action::Spawn(&["triton", "msg", "panel", "clipboard"]),
    },
    Shipped {
        key: "Super+Shift+W",
        overlay_title: Some("Triton: Wallpapers"),
        action: Action::Spawn(&["triton", "msg", "panel", "wallpapers"]),
    },
    Shipped {
        key: "Ctrl+Alt+Delete",
        overlay_title: Some("Triton: System Monitor"),
        action: Action::Spawn(&["triton", "msg", "monitor"]),
    },
    Shipped {
        key: "Alt+Shift+R",
        overlay_title: Some("Triton: Rename Workspace"),
        action: Action::Spawn(&["triton", "msg", "panel", "rename"]),
    },
    Shipped {
        key: "Super+Shift+V",
        overlay_title: None,
        action: Action::Niri("toggle-window-floating"),
    },
    // The list of all of these.
    Shipped {
        key: "Super+Slash",
        overlay_title: None,
        action: Action::Niri("show-hotkey-overlay"),
    },
];

/// One generated keybind line inside `binds { ... }`.
#[derive(Debug)]
struct Shipped {
    /// niri key syntax, e.g. `Super+Shift+V`.
    key: &'static str,
    /// Shown in niri's hotkey overlay (`Super+/`).
    overlay_title: Option<&'static str>,
    action: Action,
}

#[derive(Debug)]
enum Action {
    /// `spawn` with an argv, each element quoted.
    Spawn(&'static [&'static str]),
    /// A native niri action such as `toggle-window-floating`.
    Niri(&'static str),
}

/// Render one `layer-rule` block for a namespace styled with `material`.
///
/// No `shadow` or `geometry-corner-radius`: niri draws those around the whole
/// layer surface, which is larger than anything Triton paints on it, and every
/// surface already draws its own shadows.
fn render_layer_rule(out: &mut String, namespace: &str, material: Material, variant: Variant) {
    out.push_str("layer-rule {\n");
    let _ = writeln!(out, "    match namespace=\"^{namespace}$\"");
    // The power menu covers the screen: what blurs behind it is what was
    // there, not niri's default of the wallpaper alone.
    let xray = if namespace == PanelKind::PowerMenu.namespace() {
        Some(false)
    } else {
        material.spec(variant).and_then(|spec| spec.xray)
    };
    if let Some(xray) = xray {
        out.push_str("    background-effect {\n");
        let _ = writeln!(out, "        xray {xray}");
        out.push_str("    }\n");
    }
    out.push_str("}\n");
}

/// Create `<config_dir>/triton/` (and parents) if missing.
fn ensure_owned_dir(config_dir: &Path) -> Result<PathBuf, NiriConfigError> {
    let owned = config_dir.join(OWNED_DIR);
    fs::create_dir_all(&owned).map_err(NiriConfigError::io("create directory", owned.clone()))?;
    Ok(owned)
}

/// Append [`INCLUDE_LINE`] to `config.kdl` unless a line already references
/// `triton/index.kdl`, and put [`DEFAULTS_LINE`] at the top unless a line
/// references `triton/window-rules.kdl` or the user commented Triton out.
/// Rewrites atomically so a crash can never leave a half-appended line; all
/// other bytes are preserved verbatim.
fn ensure_include_line(config_path: &Path) -> Result<(), NiriConfigError> {
    let existing = match fs::read_to_string(config_path) {
        Ok(contents) => contents,
        // A file holding only the include would replace niri's own defaults.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            tracing::warn!(path = %config_path.display(), "no niri config to include from");
            return Ok(());
        }
        Err(source) => {
            return Err(NiriConfigError::Io {
                op: "read",
                path: config_path.to_path_buf(),
                source,
            });
        }
    };

    // Any mention of our index on an include-ish line counts — plain
    // `include "triton/index.kdl"`, our `optional=true` spelling, or a line
    // the user commented out to disable Triton on purpose.
    let mentions = |file: &str| {
        existing
            .lines()
            .filter(|line| line.contains("include") && line.contains(file))
            .map(|line| !line.trim_start().starts_with("//"))
            .reduce(|a, b| a || b)
    };
    let index = mentions("triton/index.kdl");
    let wants_defaults = index != Some(false) && mentions("triton/window-rules.kdl").is_none();
    if index.is_some() && !wants_defaults {
        return Ok(());
    }

    let mut updated = String::with_capacity(existing.len() + 96);
    if wants_defaults {
        updated.push_str(DEFAULTS_LINE);
        updated.push('\n');
    }
    updated.push_str(&existing);
    if index.is_none() {
        if !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(INCLUDE_LINE);
        updated.push('\n');
    }
    atomic_write(config_path, &updated)
}

/// Put `config.kdl` back as it was, atomically: niri reloads whatever it sees,
/// and an empty file is a valid config of bare defaults.
pub fn restore(path: &Path, contents: &str) -> Result<(), NiriConfigError> {
    atomic_write(path, contents)
}

/// Whether niri takes the config at `path`. Assumed so if niri cannot be asked.
#[expect(
    clippy::disallowed_methods,
    reason = "at start, from `triton doctor`, and on the niri config writer thread; never the event loop"
)]
pub fn niri_accepts(path: &Path) -> bool {
    std::process::Command::new("niri")
        .args(["validate", "--config"])
        .arg(path)
        .output()
        .map_or(true, |out| out.status.success())
}

/// Write `contents` to `path` atomically: temp file in the same directory,
/// `fsync`, rename. niri watches the directory so the rename is the reload
/// trigger — a half-written file is never observed.
fn atomic_write(path: &Path, contents: &str) -> Result<(), NiriConfigError> {
    fs_util::atomic_write(path, contents, "triton.kdl")
        .map_err(|(op, path, source)| NiriConfigError::Io { op, path, source })
}

/// Format a [`Color`] as an 8-digit RGBA hex literal (`#rrggbbaa`), matching
/// the form niri accepts in `*-color` properties.
fn hex8(color: Color) -> String {
    fn channel(v: f32) -> u8 {
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    }
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        channel(color.r),
        channel(color.g),
        channel(color.b),
        channel(color.a)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bind that does not parse is a key that does nothing.
    #[test]
    fn every_default_bind_parses() {
        for bind in BINDS {
            if let Action::Spawn(["triton", args @ ..]) = bind.action {
                assert!(crate::parse_args(args.iter().copied()).is_ok(), "{args:?}");
            }
        }
    }
}
