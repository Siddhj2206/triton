//! `triton init`: set a session up for Triton, on any distro.
//!
//! Two targets, one set of steps:
//!
//! - **this account** (`triton init`): `~/.config` and the user's systemd.
//! - **an image or package root** (`triton init --root DIR`): run at build
//!   time with no session, no home and no running shell, as an image's
//!   Containerfile or a from-source build does. It writes the accounts' seed
//!   under `DIR/etc/skel`, enables the service for every user under
//!   `DIR/etc/systemd/user`, and points Qt at qt6ct in `DIR/usr/lib/environment.d`.
//!   New accounts then start with a complete config, binds included, and
//!   nothing has to be kept by hand in the image.
//!
//! The steps:
//!
//! - niri: a `config.kdl` when there is none (`--niri-config FILE`, or
//!   Triton's own starter with window-management binds), then Triton's owned
//!   `triton/*.kdl` (its binds, rules and colours) and its two include lines,
//!   undone if niri rejects the result.
//! - theming: qt6ct's folder, so Qt apps take the wallpaper's colours, and the
//!   session variable that points Qt at it; a check for adw-gtk3, through
//!   which GTK 3 apps take them. The colours are the shell's to write.
//! - the service: `triton.service` with niri; `--replace` masks other shells'
//!   units (this account only).
//!
//! It only adds: a file the user or the image wrote is never replaced, and
//! running it again changes nothing.
#![expect(
    clippy::disallowed_methods,
    reason = "a command of its own, with no UI to hold up"
)]

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use triton_design::color::{Scheme, Variant};

use crate::niri::owned;
use crate::state::BarMode;

/// Triton's starter niri config: a thin file over `triton/base.kdl`.
pub const STARTER: &str = include_str!("../../../dist/niri/config.kdl");

/// Where distros put the default config niri writes on its first start. A
/// `config.kdl` still the same as it was never the user's.
pub const NIRI_DEFAULTS: [&str; 3] = [
    "/usr/share/doc/niri/default-config.kdl",
    "/usr/share/niri/default-config.kdl",
    "/usr/local/share/doc/niri/default-config.kdl",
];

/// User units of other shells and daemons that take what Triton provides.
pub const OTHER_SHELLS: [&str; 8] = [
    "dms.service",
    "waybar.service",
    "swaync.service",
    "mako.service",
    "dunst.service",
    "swayidle.service",
    "hypridle.service",
    "ironbar.service",
];

/// The environment.d file `init` writes.
pub const ENV_FILE: &str = "60-triton.conf";

const ENV_TEXT: &str = "# Written by `triton init`: Qt apps take the shell's colours through qt6ct.\n\
                        QT_QPA_PLATFORMTHEME=qt6ct\n\
                        QT_QPA_PLATFORMTHEME_QT6=qt6ct\n";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    /// An image or package root instead of this account.
    pub root: Option<PathBuf>,
    /// Where `triton.service` is installed, under the root (default `/usr`).
    pub prefix: Option<PathBuf>,
    /// The niri config to start from when there is none.
    pub niri_config: Option<PathBuf>,
    /// Mask the other shells' units that are enabled.
    pub replace: bool,
    /// Leave systemd alone.
    pub no_service: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Changed something.
    Done,
    /// Already as it should be.
    Kept,
    /// Could not, or left for the user.
    Warn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub outcome: Outcome,
    pub about: &'static str,
    pub text: String,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let outcome = match self.outcome {
            Outcome::Done => "done",
            Outcome::Kept => "ok  ",
            Outcome::Warn => "warn",
        };
        write!(f, "{outcome}  {:<8} {}", self.about, self.text)
    }
}

fn step(outcome: Outcome, about: &'static str, text: impl Into<String>) -> Step {
    Step {
        outcome,
        about,
        text: text.into(),
    }
}

fn warn(about: &'static str, path: &Path, err: &std::io::Error) -> Step {
    step(Outcome::Warn, about, format!("{}: {err}", path.display()))
}

/// Do it all, for this account or for `options.root`.
pub fn run(options: &Options) -> Vec<Step> {
    let starter = match &options.niri_config {
        Some(file) => match fs::read_to_string(file) {
            Ok(text) => text,
            Err(err) => return vec![warn("niri", file, &err)],
        },
        None => STARTER.to_owned(),
    };
    match &options.root {
        Some(root) => run_image(root, options, &starter),
        None => run_user(options, &starter),
    }
}

fn run_user(options: &Options, starter: &str) -> Vec<Step> {
    let Some(config_home) = triton_services::xdg::config_home() else {
        return vec![step(
            Outcome::Warn,
            "init",
            "HOME and XDG_CONFIG_HOME are unset",
        )];
    };
    let niri_dir = config_home.join("niri");
    let mut steps = migration_steps(&config_home);
    steps.push(seed_niri_config(&niri_dir, starter));
    steps.push(include_triton(&niri_dir));
    if which("qt6ct") {
        steps.extend(prepare_theming(&config_home));
    } else {
        steps.push(qt6ct_folder(&config_home, false));
    }
    let data_dirs: Vec<PathBuf> = triton_services::xdg::data_home()
        .into_iter()
        .chain(triton_services::xdg::data_dirs())
        .collect();
    steps.push(gtk_theme(&data_dirs));
    if !options.no_service {
        steps.extend(user_service(options.replace));
    }
    steps
}

fn migration_steps(config_home: &Path) -> Vec<Step> {
    let reports = crate::migrate::run_all(config_home);
    if reports.is_empty() {
        return vec![step(
            Outcome::Kept,
            "migrate",
            format!("config schema v{}", crate::migrate::CURRENT_VERSION),
        )];
    }
    reports
        .into_iter()
        .map(|report| match report.outcome {
            crate::migrate::MigrationOutcome::Applied => step(
                if report.changed {
                    Outcome::Done
                } else {
                    Outcome::Kept
                },
                "migrate",
                format!("v{} ({}): {}", report.version, report.name, report.summary),
            ),
            crate::migrate::MigrationOutcome::Failed(err) => step(
                Outcome::Warn,
                "migrate",
                format!("v{} ({}) failed: {err}", report.version, report.name),
            ),
        })
        .collect()
}

/// What the shell does itself at start, so theming needs no `init`: qt6ct's
/// folder and Qt's session variable, when qt6ct is installed. Blocking.
pub fn prepare_theming(config_home: &Path) -> Vec<Step> {
    if !which("qt6ct") {
        return Vec::new();
    }
    let system = [
        "/etc/environment.d",
        "/usr/lib/environment.d",
        "/usr/local/lib/environment.d",
    ];
    vec![
        qt6ct_folder(config_home, true),
        qt_session(
            &config_home.join("environment.d"),
            &system.map(PathBuf::from),
        ),
    ]
}

fn run_image(root: &Path, options: &Options, starter: &str) -> Vec<Step> {
    let skel = root.join("etc/skel/.config");
    let niri_dir = skel.join("niri");
    let prefix = options
        .prefix
        .clone()
        .unwrap_or_else(|| PathBuf::from("/usr"));
    let under = |path: &Path| root.join(path.strip_prefix("/").unwrap_or(path));
    let qt =
        under(&prefix.join("bin/qt6ct")).is_file() || under(Path::new("/usr/bin/qt6ct")).is_file();
    let mut steps = vec![
        seed_niri_config(&niri_dir, starter),
        include_triton(&niri_dir),
        qt6ct_folder(&skel, qt),
    ];
    if qt {
        let system = [
            under(Path::new("/etc/environment.d")),
            under(Path::new("/usr/local/lib/environment.d")),
        ];
        steps.push(qt_session(
            &under(&prefix.join("lib/environment.d")),
            &system,
        ));
    }
    steps.push(gtk_theme(&[
        under(Path::new("/usr/share")),
        under(&prefix.join("share")),
    ]));
    if !options.no_service {
        steps.push(global_service(root, &prefix));
    }
    steps
}

/// Write `starter` as `config.kdl` when there is none, or when it is still
/// the default niri wrote on its first start (kept beside it as
/// `config.kdl.niri-default`).
pub fn seed_niri_config(niri_dir: &Path, starter: &str) -> Step {
    let defaults: Vec<String> = NIRI_DEFAULTS
        .iter()
        .filter_map(|path| fs::read_to_string(path).ok())
        .collect();
    seed_niri_config_over(niri_dir, starter, &defaults)
}

fn seed_niri_config_over(niri_dir: &Path, starter: &str, defaults: &[String]) -> Step {
    let config = niri_dir.join("config.kdl");
    let untouched = match fs::read_to_string(&config) {
        Ok(text) if defaults.contains(&text) => true,
        Ok(_) => {
            return step(
                Outcome::Kept,
                "niri",
                format!("{} is yours", config.display()),
            );
        }
        Err(_) if config.exists() => {
            return step(
                Outcome::Kept,
                "niri",
                format!("{} is there", config.display()),
            );
        }
        Err(_) => false,
    };
    if untouched {
        let aside = niri_dir.join("config.kdl.niri-default");
        if let Err(err) = fs::rename(&config, &aside) {
            return warn("niri", &config, &err);
        }
    }
    match fs::create_dir_all(niri_dir).and_then(|()| fs::write(&config, starter)) {
        Ok(()) if untouched => step(
            Outcome::Done,
            "niri",
            format!(
                "{} was niri's untouched default: Triton's now (old one beside it)",
                config.display()
            ),
        ),
        Ok(()) => step(Outcome::Done, "niri", format!("wrote {}", config.display())),
        Err(err) => warn("niri", &config, &err),
    }
}

/// Triton's owned files and include lines, as the shell writes them at start;
/// put back as it was if niri will not take it.
pub fn include_triton(niri_dir: &Path) -> Step {
    let config = niri_dir.join("config.kdl");
    let before = match fs::read_to_string(&config) {
        Ok(text) => text,
        Err(err) => return warn("include", &config, &err),
    };
    // Already set up: leave the files a running shell keeps (its colours) be.
    let mentions = |file: &str| {
        before.lines().any(|line| {
            !line.trim_start().starts_with("//") && line.contains("include") && line.contains(file)
        })
    };
    let all_present = owned::INCLUDE_LINES
        .iter()
        .all(|(file, _)| mentions(file) && niri_dir.join(file).is_file());
    if all_present {
        return step(
            Outcome::Kept,
            "include",
            "config.kdl includes Triton's files",
        );
    }
    let installed = owned::install(niri_dir, &Scheme::DARK, Variant::Dark, BarMode::default());
    if let Err(err) = installed {
        return step(Outcome::Warn, "include", err.to_string());
    }
    if let Some(why) = owned::niri_refuses(&config) {
        let _ = owned::restore(&config, &before);
        return step(
            Outcome::Warn,
            "include",
            format!("niri rejects config.kdl with Triton's files, so it is as it was: {why}"),
        );
    }
    step(
        Outcome::Done,
        "include",
        format!("wrote {}/triton and its include lines", niri_dir.display()),
    )
}

/// Qt apps take the shell's colours through qt6ct, which reads its folder.
pub fn qt6ct_folder(config_home: &Path, has_qt6ct: bool) -> Step {
    if !has_qt6ct {
        return step(
            Outcome::Warn,
            "qt",
            "no qt6ct: Qt apps keep their own colours (install qt6ct, then init again)",
        );
    }
    let dir = config_home.join("qt6ct");
    if dir.is_dir() {
        return step(Outcome::Kept, "qt", format!("{} is there", dir.display()));
    }
    match fs::create_dir_all(&dir) {
        Ok(()) => step(Outcome::Done, "qt", format!("made {}", dir.display())),
        Err(err) => warn("qt", &dir, &err),
    }
}

/// Point the session's Qt at qt6ct in `dir`, unless a file there or in
/// `others` already sets the platform theme (to qt6ct or anything else).
pub fn qt_session(dir: &Path, others: &[PathBuf]) -> Step {
    let set_by = std::iter::once(dir)
        .chain(others.iter().map(PathBuf::as_path))
        .find_map(sets_qt_theme);
    if let Some(file) = set_by {
        return step(
            Outcome::Kept,
            "session",
            format!("{} sets Qt's theme", file.display()),
        );
    }
    let file = dir.join(ENV_FILE);
    match fs::create_dir_all(dir).and_then(|()| fs::write(&file, ENV_TEXT)) {
        Ok(()) => step(
            Outcome::Done,
            "session",
            format!("wrote {} (from the next login)", file.display()),
        ),
        Err(err) => warn("session", &file, &err),
    }
}

/// The `*.conf` in `dir` that sets `QT_QPA_PLATFORMTHEME`.
fn sets_qt_theme(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|path| {
            path.extension().is_some_and(|e| e == "conf")
                && fs::read_to_string(path).is_ok_and(|text| {
                    text.lines()
                        .any(|l| l.trim_start().starts_with("QT_QPA_PLATFORMTHEME="))
                })
        })
}

/// GTK 4 takes the colours through libadwaita; GTK 3 only through adw-gtk3.
fn gtk_theme(data_dirs: &[PathBuf]) -> Step {
    if data_dirs.iter().any(|d| d.join("themes/adw-gtk3").is_dir()) {
        step(Outcome::Kept, "gtk", "adw-gtk3 is there for GTK 3 apps")
    } else {
        step(
            Outcome::Warn,
            "gtk",
            "no adw-gtk3: GTK 3 apps keep their own colours (GTK 4 apps follow)",
        )
    }
}

/// Enable the service for every user, as `systemctl --global enable` does,
/// without a running systemd.
pub fn global_service(root: &Path, prefix: &Path) -> Step {
    let unit = prefix.join("lib/systemd/user/triton.service");
    let installed = root.join(unit.strip_prefix("/").unwrap_or(&unit));
    if !installed.is_file() {
        return step(
            Outcome::Warn,
            "service",
            format!("no {}: install Triton first", installed.display()),
        );
    }
    let wants = root.join("etc/systemd/user/niri.service.wants");
    let link = wants.join("triton.service");
    if fs::read_link(&link).is_ok_and(|to| to == unit) {
        return step(Outcome::Kept, "service", "triton.service starts with niri");
    }
    let _ = fs::remove_file(&link);
    match fs::create_dir_all(&wants).and_then(|()| std::os::unix::fs::symlink(&unit, &link)) {
        Ok(()) => step(
            Outcome::Done,
            "service",
            "triton.service starts with niri for every user",
        ),
        Err(err) => warn("service", &link, &err),
    }
}

fn systemctl(args: &[&str]) -> Option<String> {
    let out = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn user_service(replace: bool) -> Vec<Step> {
    if systemctl(&["--version"]).is_none() {
        return vec![step(Outcome::Warn, "service", "no systemd user manager")];
    }
    let _ = systemctl(&["daemon-reload"]);
    let mut steps = vec![
        match systemctl(&["is-enabled", "triton.service"]).as_deref() {
            Some("enabled") => step(Outcome::Kept, "service", "triton.service is enabled"),
            _ if systemctl(&["cat", "triton.service"]).is_none() => step(
                Outcome::Warn,
                "service",
                "no triton.service: install Triton first",
            ),
            _ => match systemctl(&["enable", "triton.service"]) {
                Some(_) => step(Outcome::Done, "service", "enabled triton.service with niri"),
                None => step(Outcome::Warn, "service", "could not enable triton.service"),
            },
        },
    ];
    for unit in OTHER_SHELLS {
        let state = systemctl(&["is-enabled", unit]).unwrap_or_default();
        if !matches!(
            state.as_str(),
            "enabled" | "enabled-runtime" | "static" | "linked" | "alias"
        ) {
            continue;
        }
        steps.push(if !replace {
            step(
                Outcome::Warn,
                "replace",
                format!("{unit} starts with the session too: `triton init --replace` masks it"),
            )
        } else if systemctl(&["mask", unit]).is_some() {
            step(
                Outcome::Done,
                "replace",
                format!("masked {unit} (undo: systemctl --user unmask {unit})"),
            )
        } else {
            step(Outcome::Warn, "replace", format!("could not mask {unit}"))
        });
    }
    steps
}

fn which(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_existing_niri_config_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("config.kdl"), "// mine\n").unwrap();
        assert_eq!(seed_niri_config(dir.path(), STARTER).outcome, Outcome::Kept);
        assert_eq!(
            fs::read_to_string(dir.path().join("config.kdl")).unwrap(),
            "// mine\n"
        );
    }

    #[test]
    fn a_missing_niri_config_is_the_starter() {
        let dir = tempfile::tempdir().unwrap();
        let niri = dir.path().join("niri");
        assert_eq!(seed_niri_config(&niri, STARTER).outcome, Outcome::Done);
        assert_eq!(
            fs::read_to_string(niri.join("config.kdl")).unwrap(),
            STARTER
        );
    }

    #[test]
    fn niris_untouched_default_is_replaced_and_kept_beside() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("config.kdl"), "// niri's\n").unwrap();
        let defaults = ["// niri's\n".to_owned()];
        let done = seed_niri_config_over(dir.path(), STARTER, &defaults);
        assert_eq!(done.outcome, Outcome::Done);
        assert_eq!(
            fs::read_to_string(dir.path().join("config.kdl")).unwrap(),
            STARTER
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("config.kdl.niri-default")).unwrap(),
            "// niri's\n"
        );
        let edited = seed_niri_config_over(dir.path(), "other", &defaults);
        assert_eq!(edited.outcome, Outcome::Kept);
    }

    #[test]
    fn starter_includes_all_four_triton_files() {
        for (file, line) in owned::INCLUDE_LINES {
            assert!(STARTER.contains(line), "starter missing {file}");
        }
    }

    #[test]
    fn qt_is_pointed_at_qt6ct_once() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(qt6ct_folder(dir.path(), false).outcome, Outcome::Warn);
        assert!(!dir.path().join("qt6ct").exists());
        assert_eq!(qt6ct_folder(dir.path(), true).outcome, Outcome::Done);
        assert!(dir.path().join("qt6ct").is_dir());
        let env = dir.path().join("environment.d");
        assert_eq!(qt_session(&env, &[]).outcome, Outcome::Done);
        let text = fs::read_to_string(env.join(ENV_FILE)).unwrap();
        assert!(text.contains("QT_QPA_PLATFORMTHEME=qt6ct"));
        assert_eq!(qt_session(&env, &[]).outcome, Outcome::Kept);
    }

    #[test]
    fn a_qt_theme_set_elsewhere_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let system = dir.path().join("system");
        fs::create_dir_all(&system).unwrap();
        fs::write(system.join("90-image.conf"), "QT_QPA_PLATFORMTHEME=kde\n").unwrap();
        let env = dir.path().join("environment.d");
        assert_eq!(qt_session(&env, &[system]).outcome, Outcome::Kept);
        assert!(!env.join(ENV_FILE).exists());
    }

    #[test]
    fn the_service_is_enabled_for_everyone_once() {
        let root = tempfile::tempdir().unwrap();
        let prefix = Path::new("/usr");
        assert_eq!(global_service(root.path(), prefix).outcome, Outcome::Warn);
        let unit = root.path().join("usr/lib/systemd/user/triton.service");
        fs::create_dir_all(unit.parent().unwrap()).unwrap();
        fs::write(&unit, "").unwrap();
        assert_eq!(global_service(root.path(), prefix).outcome, Outcome::Done);
        let link = root
            .path()
            .join("etc/systemd/user/niri.service.wants/triton.service");
        assert_eq!(
            fs::read_link(link).unwrap(),
            Path::new("/usr/lib/systemd/user/triton.service")
        );
        assert_eq!(global_service(root.path(), prefix).outcome, Outcome::Kept);
    }
}
