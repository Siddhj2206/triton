//! The 4 niri files Triton owns under `<niri config dir>/triton/`, and the
//! include lines in `config.kdl`.
//!
//! - `triton/theme.kdl`: auto-regenerated on theme/bar changes (colors, layer
//!   rules, `recent-windows { off; }`).
//! - `triton/binds.kdl`: seeded once if missing, then edited directly in place
//!   by Settings.
//! - `triton/window-rules.kdl`: seeded once if missing, then edited directly in
//!   place by Settings.
//! - `triton/settings.kdl`: written by Settings (`layout`, `input`, `cursor`,
//!   `output`).
//!
//! Every file write is atomic (temp file in the same directory, `fsync`,
//! `rename`), and user-editable / Settings files are validated with
//! `niri validate -c` before replacing the target.

use std::fs;
use std::path::{Path, PathBuf};

use kdl::KdlDocument;
use thiserror::Error;
use triton_design::color::{Scheme, Variant};

use super::binds::{default_binds, render_binds};
use super::files;
use super::input::Input;
use super::layout::Layout;
use super::outputs;
use super::rules::render_theme;
use super::shortcuts::{Bind, parse_binds};
use super::window_rules::{WindowRule, default_window_rules, render_rules};
use crate::displays::Display;
use crate::state::BarMode;
use crate::util::fs_util;

/// Directory inside the niri config dir that Triton owns outright.
pub const OWNED_DIR: &str = "triton";

/// The 4 include lines Triton appends to `config.kdl` so its files load last
/// and win.
///
/// `optional=true` requires niri 26.04+; the include survives a missing
/// `triton/` directory so a broken generation can never wedge the session.
pub const INCLUDE_LINES: [(&str, &str); 4] = [
    (
        "triton/theme.kdl",
        "include optional=true \"triton/theme.kdl\"",
    ),
    (
        "triton/binds.kdl",
        "include optional=true \"triton/binds.kdl\"",
    ),
    // `settings.kdl` holds the global corner-radius window-rule, so it must
    // precede `window-rules.kdl` where per-window overrides live (later wins).
    (
        "triton/settings.kdl",
        "include optional=true \"triton/settings.kdl\"",
    ),
    (
        "triton/window-rules.kdl",
        "include optional=true \"triton/window-rules.kdl\"",
    ),
];

pub(crate) const GENERATED_HEADER: &str =
    "// Written by triton. Changes here are overwritten; use the settings app.\n";

/// Errors produced while writing owned files or installing include lines.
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
pub fn niri_config_dir() -> Option<PathBuf> {
    triton_services::xdg::config_home().map(|dir| dir.join("niri"))
}

/// Read the binds in `triton/binds.kdl`. Returns empty if missing or unreadable.
pub fn read_binds(config_dir: &Path) -> Vec<Bind> {
    let path = config_dir.join(OWNED_DIR).join("binds.kdl");
    let Ok(text) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    parse_binds(&text).unwrap_or_else(|err| {
        tracing::warn!(%err, path = %path.display(), "unreadable binds.kdl");
        Vec::new()
    })
}

/// Write `triton/binds.kdl` from `binds`, validated with `niri validate`.
pub fn write_binds(config_dir: &Path, binds: &[Bind]) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let contents = render_binds(binds);
    write_checked(&owned.join("binds.kdl"), &contents)
}

/// Write `triton/window-rules.kdl` from `rules`, validated with `niri validate`.
pub fn write_window_rules(config_dir: &Path, rules: &[WindowRule]) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let contents = render_rules(rules);
    write_checked(&owned.join("window-rules.kdl"), &contents)
}

/// Regenerate `triton/theme.kdl` (colors, layer rules, `recent-windows { off; }`).
pub fn write_theme(
    config_dir: &Path,
    scheme: &Scheme,
    variant: Variant,
    bar_mode: BarMode,
) -> Result<PathBuf, NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let path = owned.join("theme.kdl");
    atomic_write(&path, &render_theme(scheme, variant, bar_mode))?;
    Ok(path)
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

/// Ensure all 4 owned files exist under `<config_dir>/triton/`:
/// `theme.kdl` is always regenerated; `binds.kdl`, `window-rules.kdl`, and
/// `settings.kdl` are seeded only if missing.
pub fn write_owned_files(
    config_dir: &Path,
    scheme: &Scheme,
    variant: Variant,
    bar_mode: BarMode,
) -> Result<PathBuf, NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    write_theme(config_dir, scheme, variant, bar_mode)?;

    let binds_path = owned.join("binds.kdl");
    if !binds_path.exists() {
        let binds = render_binds(&default_binds());
        write_checked(&binds_path, &binds)?;
    }

    let rules_path = owned.join("window-rules.kdl");
    if !rules_path.exists() {
        let rules = render_rules(&default_window_rules());
        write_checked(&rules_path, &rules)?;
    }

    let settings_path = owned.join("settings.kdl");
    if !settings_path.exists() {
        atomic_write(&settings_path, GENERATED_HEADER)?;
    }

    Ok(owned)
}

/// The cursor theme and size niri is told, or its defaults.
pub fn read_cursor(config_dir: &Path) -> (String, u8) {
    let mut cursor = ("default".to_owned(), 24);
    let ours = config_dir.join(OWNED_DIR).join("settings.kdl");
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
    if let Ok(doc) = KdlDocument::parse_v1(&text) {
        doc.nodes().iter().for_each(take);
    }
    cursor
}

fn render_cursor_section(theme: &str, size: u8) -> String {
    let theme = files::quoted(theme);
    format!("cursor {{\n    xcursor-theme {theme}\n    xcursor-size {size}\n}}\n")
}

/// Update `triton/settings.kdl` replacing nodes in `replace_nodes` with `replacement`.
fn update_settings_section(
    config_dir: &Path,
    replace_nodes: &[&str],
    replacement: &str,
) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let path = owned.join("settings.kdl");
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mut out = String::from(GENERATED_HEADER);
    if let Ok(doc) = KdlDocument::parse_v1(&existing) {
        for node in doc.nodes() {
            if !replace_nodes.contains(&node.name().value()) {
                out.push_str(&files::node_block(node, 0));
            }
        }
    }
    out.push_str(replacement);
    write_checked(&path, &out)
}

/// Keep this cursor in `triton/settings.kdl`, if niri accepts the file.
pub fn write_cursor(config_dir: &Path, theme: &str, size: u8) -> Result<(), NiriConfigError> {
    update_settings_section(config_dir, &["cursor"], &render_cursor_section(theme, size))
}

/// Keep these input settings in `triton/settings.kdl`, if niri accepts them.
pub fn write_input(config_dir: &Path, input: &Input) -> Result<(), NiriConfigError> {
    // `Input::render` also emits `binds { XF86PowerOff ... }` when power-key
    // handling is set to PowerMenu, so replace both `input` and `binds`.
    update_settings_section(config_dir, &["input", "binds"], &input.render(""))
}

/// Keep these layout settings in `triton/settings.kdl`, if niri accepts them.
pub fn write_layout(config_dir: &Path, layout: &Layout) -> Result<(), NiriConfigError> {
    update_settings_section(config_dir, &["layout", "window-rule"], &layout.render(""))
}

/// Keep this display setup in `triton/settings.kdl`, with disconnected screens
/// left as they were.
pub fn write_outputs(config_dir: &Path, displays: &[Display]) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let path = owned.join("settings.kdl");
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mut kept_outputs = String::new();
    let mut other = String::from(GENERATED_HEADER);
    if let Ok(doc) = KdlDocument::parse_v1(&existing) {
        for node in doc.nodes() {
            if node.name().value() == "output" {
                kept_outputs.push_str(&files::node_block(node, 0));
            } else {
                other.push_str(&files::node_block(node, 0));
            }
        }
    }
    other.push_str(&outputs::render("", displays, &kept_outputs));
    write_checked(&path, &other)
}

/// Write all sections of `triton/settings.kdl` at once, validated with `niri validate`.
pub fn write_settings(
    config_dir: &Path,
    layout: &Layout,
    input: &Input,
    cursor: Option<(&str, u8)>,
    outputs_kdl: &str,
) -> Result<(), NiriConfigError> {
    let owned = ensure_owned_dir(config_dir)?;
    let path = owned.join("settings.kdl");
    let mut out = String::from(GENERATED_HEADER);
    out.push_str(&layout.render(""));
    out.push_str(&input.render(""));
    if let Some((theme, size)) = cursor {
        out.push_str(&render_cursor_section(theme, size));
    }
    out.push_str(outputs_kdl);
    write_checked(&path, &out)
}

/// One-time startup install: write all owned files and append missing
/// [`INCLUDE_LINES`] to `config.kdl`.
///
/// Idempotent: if any line already references a file — including a
/// commented-out one the user disabled on purpose — that line is not appended
/// and every other byte of the user's file is preserved verbatim.
pub fn install(
    config_dir: &Path,
    scheme: &Scheme,
    variant: Variant,
    bar_mode: BarMode,
) -> Result<(), NiriConfigError> {
    write_owned_files(config_dir, scheme, variant, bar_mode)?;
    ensure_include_lines(&config_dir.join("config.kdl"))
}

/// Create `<config_dir>/triton/` (and parents) if missing.
fn ensure_owned_dir(config_dir: &Path) -> Result<PathBuf, NiriConfigError> {
    let owned = config_dir.join(OWNED_DIR);
    fs::create_dir_all(&owned).map_err(NiriConfigError::io("create directory", owned.clone()))?;
    Ok(owned)
}

/// Strip `/* ... */` block comments so they don't count as include lines.
fn strip_block_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut depth = 0usize;
    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            depth += 1;
        } else if c == '*' && chars.peek() == Some(&'/') && depth > 0 {
            chars.next();
            depth -= 1;
        } else if depth == 0 {
            out.push(c);
        }
    }
    out
}

/// Append any missing [`INCLUDE_LINES`] to `config.kdl`. Respects commented-out
/// `// include ... "triton/..."` disables.
pub fn ensure_include_lines(config_path: &Path) -> Result<(), NiriConfigError> {
    let existing = match fs::read_to_string(config_path) {
        Ok(contents) => contents,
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

    let uncommented_blocks = strip_block_comments(&existing);
    let mentions = |file: &str| {
        uncommented_blocks
            .lines()
            .any(|line| line.contains("include") && line.contains(file))
    };

    let missing: Vec<&str> = INCLUDE_LINES
        .iter()
        .filter(|(file, _)| !mentions(file))
        .map(|(_, line)| *line)
        .collect();

    if missing.is_empty() {
        return Ok(());
    }

    let mut updated = String::with_capacity(existing.len() + 256);
    updated.push_str(&existing);
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    for line in missing {
        updated.push_str(line);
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
/// which file: `unexpected node `x` in settings.kdl`.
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

/// Whether `path` already holds `contents`.
fn unchanged(path: &Path, contents: &str) -> bool {
    fs::read(path).is_ok_and(|held| held == contents.as_bytes())
}

/// Write `contents` to `path` atomically: temp file in the same directory,
/// `fsync`, rename.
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
                    ╭─[/home/u/.config/niri/triton/settings.kdl:1:1]\n 1 │ input {\n";
        assert_eq!(
            reason(said),
            "unexpected node `bogus-thing` in settings.kdl"
        );
        assert_eq!(reason("\nsomething broke\n"), "something broke");
    }

    #[test]
    fn a_file_that_already_says_it_is_not_written_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("theme.kdl");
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

    #[test]
    fn write_input_replaces_existing_power_key_binds_block() {
        let dir = tempfile::tempdir().expect("tempdir");
        let owned = dir.path().join(OWNED_DIR);
        fs::create_dir_all(&owned).expect("dir");
        fs::write(
            owned.join("settings.kdl"),
            "input {\n    disable-power-key-handling\n}\n\
             binds {\n    XF86PowerOff { spawn \"triton\" \"msg\" \"panel\" \"power-menu\"; }\n}\n",
        )
        .expect("seed");
        let mut input = Input::read(dir.path());
        input.power_key = crate::niri::input::PowerKey::Menu;
        write_input(dir.path(), &input).expect("first write");
        write_input(dir.path(), &input).expect("second write");
        let text = fs::read_to_string(owned.join("settings.kdl")).expect("read");
        assert_eq!(
            text.matches("binds {").count(),
            1,
            "no duplicate binds:\n{text}"
        );
    }
}
