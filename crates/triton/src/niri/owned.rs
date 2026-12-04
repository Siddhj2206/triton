//! The niri files Triton owns, and the one write to the user's `config.kdl`.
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

use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;
use triton_design::color::{Scheme, Variant};

use super::binds::render_binds_with;
use super::files;
use super::input::Input;
use super::layout::Layout;
use super::outputs;
use super::rules::{render_colors, render_layer_rules, render_window_rules};
use super::shortcuts::{Changes, Config};
use crate::displays::Display;
use crate::state::BarMode;
use crate::util::fs_util;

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

/// Triton's defaults for niri (input, layout, window management keys), written
/// to `triton/base.kdl` at every start so they follow Triton's updates. Only a
/// `config.kdl` that Triton started includes it, first, so the user's own
/// settings win.
pub const BASE: &str = include_str!("../../../../dist/niri/base.kdl");

pub(crate) const GENERATED_HEADER: &str =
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

/// Where the user's shortcut changes are kept. niri does not read it.
const CHANGES_FILE: &str = "shortcuts.kdl";

/// The user's shortcut changes: `shortcuts.kdl`, or, before that file
/// existed, the lines `binds.kdl` marked as theirs. A `shortcuts.kdl` that
/// does not parse is set aside as `shortcuts.kdl.unreadable`, so the next
/// change does not write over it.
pub fn read_changes(config_dir: &Path) -> Changes {
    let owned = config_dir.join(OWNED_DIR);
    let path = owned.join(CHANGES_FILE);
    match fs::read_to_string(&path) {
        Ok(file) => Changes::parse(&file).unwrap_or_else(|err| {
            tracing::warn!(%err, path = %path.display(), "unreadable shortcuts; set aside");
            let aside = owned.join(format!("{CHANGES_FILE}.unreadable"));
            if !aside.exists() {
                let _ = fs::rename(&path, aside);
            }
            Changes::default()
        }),
        Err(_) => fs::read_to_string(owned.join("binds.kdl"))
            .map_or_else(|_| Changes::default(), |file| Changes::parse_legacy(&file)),
    }
}

/// Keep these shortcut changes, if niri accepts the file they make: the
/// changes are saved first, then `binds.kdl` is written from them.
pub fn write_binds(config_dir: &Path, changes: &Changes) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let binds = render_binds_with(changes, &Config::read(config_dir));
    let path = owned.join("binds.kdl");
    if !unchanged(&path, &binds) {
        check(&path, &binds)?;
    }
    atomic_write(&owned.join(CHANGES_FILE), &changes.render())?;
    atomic_write(&path, &binds)
}

/// Replace `path` only with something niri accepts: a file it refuses would
/// take the whole config with it.
fn write_checked(path: &Path, contents: &str) -> Result<(), NiriConfigError> {
    if unchanged(path, contents) {
        return Ok(());
    }
    check(path, contents)?;
    atomic_write(path, contents)
}

/// Whether niri would take `contents` in place of `path`.
fn check(path: &Path, contents: &str) -> Result<(), NiriConfigError> {
    let trial = path.with_extension("kdl.check");
    atomic_write(&trial, contents)?;
    let accepted = niri_accepts(&trial);
    let _ = fs::remove_file(&trial);
    if accepted {
        Ok(())
    } else {
        Err(NiriConfigError::Rejected(path.to_path_buf()))
    }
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
    atomic_write(
        &owned.join("base.kdl"),
        &format!("{GENERATED_HEADER}{BASE}"),
    )?;
    // Changes still marked in an old `binds.kdl` get their own file before
    // it is written over without them.
    let changes = read_changes(config_dir);
    let kept = owned.join(CHANGES_FILE);
    if !kept.exists() && !changes.is_empty() {
        atomic_write(&kept, &changes.render())?;
        tracing::info!(path = %kept.display(), "moved your shortcut changes out of binds.kdl");
    }
    let binds = render_binds_with(&changes, &Config::read(config_dir));
    // A shortcut of the user's that niri no longer takes would take the
    // whole config with it.
    write_checked(&owned.join("binds.kdl"), &binds)?;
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
    files::walk(config_dir, &ours, &mut |found| {
        if let files::Found::Node(_, node) = found {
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
    let theme = files::quoted(theme);
    format!("{GENERATED_HEADER}cursor {{\n    xcursor-theme {theme}\n    xcursor-size {size}\n}}\n")
}

/// Keep this cursor, if niri accepts the file.
pub fn write_cursor(config_dir: &Path, theme: &str, size: u8) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    write_checked(&owned.join("cursor.kdl"), &render_cursor(theme, size))
}

/// Keep these input settings, if niri accepts them.
pub fn write_input(config_dir: &Path, input: &Input) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    write_checked(&owned.join("input.kdl"), &input.render(GENERATED_HEADER))
}

pub fn write_layout(config_dir: &Path, layout: &Layout) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    write_checked(&owned.join("layout.kdl"), &layout.render(GENERATED_HEADER))
}

/// Keep this display setup: rewrite `triton/outputs.kdl`, with the screens
/// that are away left as they were.
pub fn write_outputs(config_dir: &Path, displays: &[Display]) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let path = owned.join("outputs.kdl");
    let before = fs::read_to_string(&path).unwrap_or_default();
    let after = outputs::render(GENERATED_HEADER, displays, &before);
    write_checked(&path, &after)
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

/// One-time startup install: write all owned files and append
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
pub fn niri_accepts(path: &Path) -> bool {
    niri_refuses(path).is_none()
}

/// What `niri validate` says is wrong with the config at `path`; `None` when
/// it takes it, or cannot be asked.
#[expect(
    clippy::disallowed_methods,
    reason = "at start, from `triton doctor`, and on the writer thread; never the event loop"
)]
pub fn niri_refuses(path: &Path) -> Option<String> {
    let out = std::process::Command::new("niri")
        .args(["validate", "--config"])
        .arg(path)
        .output()
        .ok()?;
    if out.status.success() {
        return None;
    }
    Some(reason(&String::from_utf8_lossy(&out.stderr)))
}

/// What niri's error output says last, which is the most exact, and in
/// which file: `unexpected node `x` in input.kdl`.
fn reason(said: &str) -> String {
    let mut found = None;
    let mut lines = said.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((_, why)) = line.split_once('×') else {
            continue;
        };
        let file = lines
            .peek()
            .and_then(|next| next.split_once("─[")?.1.split_once(':'))
            .map(|(file, _)| file.rsplit('/').next().unwrap_or(file).to_owned());
        found = Some(match file {
            Some(file) => format!("{} in {file}", why.trim()),
            None => why.trim().to_owned(),
        });
    }
    found.unwrap_or_else(|| {
        said.lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("niri gives no reason")
            .to_owned()
    })
}

/// Whether `path` already holds `contents`: writing it again would only make
/// niri load its config again.
/// Whether `path` already holds `contents`, so niri need not check them.
fn unchanged(path: &Path, contents: &str) -> bool {
    fs::read(path).is_ok_and(|held| held == contents.as_bytes())
}

/// Write `contents` to `path` atomically: temp file in the same directory,
/// `fsync`, rename. niri watches the directory so the rename is the reload
/// trigger — a half-written file is never observed.
fn atomic_write(path: &Path, contents: &str) -> Result<(), NiriConfigError> {
    fs_util::atomic_write(path, contents, "triton.kdl")
        .map_err(|(op, path, source)| NiriConfigError::Io { op, path, source })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn niris_complaint_is_put_in_a_line() {
        let said = "Error:   × error loading config\n  ├─▶ error parsing\n\n\
                    Error:   × unexpected node `bogus-thing`\n   \
                    ╭─[/home/u/.config/niri/triton/input.kdl:1:1]\n 1 │ input {\n";
        assert_eq!(reason(said), "unexpected node `bogus-thing` in input.kdl");
        assert_eq!(reason("\nsomething broke\n"), "something broke");
    }

    #[test]
    fn a_file_that_already_says_it_is_not_written_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("index.kdl");
        atomic_write(&path, "a").expect("write");
        let at = fs::metadata(&path)
            .and_then(|m| m.modified())
            .expect("mtime");
        std::thread::yield_now();
        atomic_write(&path, "a").expect("write");
        let inode = |p: &Path| std::os::unix::fs::MetadataExt::ino(&fs::metadata(p).expect("meta"));
        let first = inode(&path);
        atomic_write(&path, "a").expect("write");
        assert_eq!(inode(&path), first, "not replaced");
        assert_eq!(
            fs::metadata(&path)
                .and_then(|m| m.modified())
                .expect("mtime"),
            at
        );
    }
}
