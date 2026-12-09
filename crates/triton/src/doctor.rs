//! `triton doctor`: what the machine lacks that Triton counts on. It reads and
//! changes nothing.
#![expect(
    clippy::disallowed_methods,
    reason = "a command of its own, with no UI to hold up"
)]

use std::fmt;
use std::path::Path;
use std::process::Command;

use crate::niri::owned;
use crate::session::lock::auth;

/// The first niri with `include optional=true`.
const NIRI: (u32, u32) = (26, 4);

/// What stops working without each program.
const PROGRAMS: [(&str, &str); 7] = [
    ("pactl", "sound"),
    ("rfkill", "airplane mode"),
    ("curl", "weather and calendar links"),
    ("gsettings", "colors and fonts of GTK apps"),
    ("gapplication", "starting D-Bus activated apps"),
    ("passwd", "changing the password"),
    ("ddcutil", "brightness of external monitors"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    /// Something is missing that the shell can do without.
    Warn,
    /// The shell will not work as it should.
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub level: Level,
    pub about: &'static str,
    pub text: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = match self.level {
            Level::Ok => "ok  ",
            Level::Warn => "warn",
            Level::Fail => "FAIL",
        };
        write!(f, "{level}  {:<8} {}", self.about, self.text)
    }
}

fn finding(level: Level, about: &'static str, text: impl Into<String>) -> Finding {
    Finding {
        level,
        about,
        text: text.into(),
    }
}

/// Standard output of a command that ran and succeeded.
fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `(26, 4)` from `niri 26.04 (commit)`.
fn niri_version(text: &str) -> Option<(u32, u32)> {
    let number = text.split_whitespace().nth(1)?;
    let (year, month) = number.split_once('.')?;
    let month: String = month.chars().take_while(char::is_ascii_digit).collect();
    Some((year.parse().ok()?, month.parse().ok()?))
}

fn niri() -> Finding {
    let Some(text) = output("niri", &["--version"]) else {
        return finding(Level::Fail, "niri", "not installed");
    };
    let said = text.trim().to_owned();
    match niri_version(&said) {
        Some(version) if version >= NIRI => finding(Level::Ok, "niri", said),
        Some(_) => finding(
            Level::Fail,
            "niri",
            format!("{said}: {}.{:02} or later is needed", NIRI.0, NIRI.1),
        ),
        None => finding(Level::Warn, "niri", format!("unknown version: {said}")),
    }
}

/// Whether `config` includes Triton's `file` on a line that is not commented out.
fn includes(config: &str, file: &str) -> bool {
    config
        .lines()
        .map(str::trim)
        .any(|line| !line.starts_with("//") && line.starts_with("include") && line.contains(file))
}

fn includes_triton(config: &str) -> bool {
    owned::INCLUDE_LINES
        .iter()
        .all(|(file, _)| includes(config, file))
}

fn config(dir: &Path) -> Vec<Finding> {
    let file = dir.join("config.kdl");
    let Ok(text) = std::fs::read_to_string(&file) else {
        let missing = format!("no {}", file.display());
        return vec![finding(Level::Fail, "config", missing)];
    };
    let mut found = Vec::new();
    let missing_include = (!includes_triton(&text))
        .then(|| {
            owned::INCLUDE_LINES
                .iter()
                .find(|(f, _)| !includes(&text, f))
        })
        .flatten();
    let missing_file = owned::INCLUDE_LINES
        .iter()
        .find(|(f, _)| !dir.join(f).is_file());
    found.push(if let Some((_, line)) = missing_include {
        finding(
            Level::Fail,
            "include",
            format!("{} lacks `{line}`", file.display()),
        )
    } else if let Some((f, _)) = missing_file {
        finding(
            Level::Fail,
            "include",
            format!("{f} is missing; start the shell once"),
        )
    } else {
        finding(Level::Ok, "include", "niri reads Triton's files")
    });
    found.push(if owned::niri_accepts(&file) {
        finding(Level::Ok, "config", "niri accepts it")
    } else {
        finding(Level::Fail, "config", "niri rejects it: `niri validate`")
    });
    found
}

fn pam() -> Vec<Finding> {
    let password = match auth::service() {
        "triton-lock" => finding(Level::Ok, "pam", "the lock screen uses triton-lock"),
        "login" => finding(
            Level::Fail,
            "pam",
            "no triton-lock or password-auth: the lock screen falls back to login",
        ),
        other => finding(
            Level::Warn,
            "pam",
            format!("no /etc/pam.d/triton-lock; the lock screen uses {other}"),
        ),
    };
    let finger = match auth::finger_service() {
        Some(service) => finding(Level::Ok, "pam", format!("fingerprints through {service}")),
        None => finding(Level::Warn, "pam", "no fingerprint-auth: password only"),
    };
    vec![password, finger]
}

fn portals(data_dirs: &[&Path]) -> Finding {
    let has = |name: &str| {
        data_dirs
            .iter()
            .any(|dir| dir.join("xdg-desktop-portal/portals").join(name).is_file())
    };
    match (has("gnome.portal"), has("gtk.portal")) {
        (true, true) => finding(Level::Ok, "portals", "gnome and gtk"),
        (false, true) => finding(
            Level::Warn,
            "portals",
            "no xdg-desktop-portal-gnome: no screen sharing",
        ),
        (true, false) => finding(
            Level::Warn,
            "portals",
            "no xdg-desktop-portal-gtk: no file chooser",
        ),
        (false, false) => finding(
            Level::Fail,
            "portals",
            "install xdg-desktop-portal-gnome and -gtk",
        ),
    }
}

fn programs() -> Vec<Finding> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let missing: Vec<Finding> = PROGRAMS
        .iter()
        .filter(|(program, _)| !std::env::split_paths(&path).any(|d| d.join(program).is_file()))
        .map(|(program, what)| finding(Level::Warn, "program", format!("no {program}: no {what}")))
        .collect();
    if missing.is_empty() {
        vec![finding(Level::Ok, "program", "all that are run are there")]
    } else {
        missing
    }
}

fn units() -> Vec<Finding> {
    let enabled = |unit: &str| output("systemctl", &["--user", "is-enabled", unit]).is_some();
    let mut found = vec![if enabled("triton.service") {
        finding(Level::Ok, "unit", "triton.service is enabled")
    } else {
        finding(Level::Warn, "unit", "triton.service is not enabled")
    }];
    // Both would draw a bar and fight over notifications.
    if enabled("dms.service") {
        found.push(finding(
            Level::Warn,
            "unit",
            "dms.service is enabled too: `systemctl --user mask dms.service`",
        ));
    }
    found
}

/// Look at everything, in the order it is worth fixing.
#[must_use]
pub fn run() -> Vec<Finding> {
    let mut found = vec![niri()];
    match owned::niri_config_dir() {
        Some(dir) => found.extend(config(&dir)),
        None => found.push(finding(Level::Fail, "config", "HOME is not set")),
    }
    found.extend(pam());
    let data = triton_services::xdg::data_dirs();
    let data: Vec<&Path> = data.iter().map(AsRef::as_ref).collect();
    found.push(portals(&data));
    found.extend(programs());
    found.extend(units());
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_includes_are_read() {
        assert_eq!(niri_version("niri 26.04 (8ed0da4)"), Some((26, 4)));
        assert_eq!(niri_version("niri 25.11.1"), Some((25, 11)));
        assert_eq!(niri_version("niri"), None);
        assert!(includes_triton(
            "  include optional=true \"triton/theme.kdl\"\n\
             include optional=true \"triton/binds.kdl\"\n\
             include optional=true \"triton/window-rules.kdl\"\n\
             include optional=true \"triton/settings.kdl\"\n"
        ));
        assert!(!includes_triton("// include \"triton/theme.kdl\"\n"));
    }

    #[test]
    fn a_config_without_the_include_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(config(dir.path())[0].level, Level::Fail);
        std::fs::write(dir.path().join("config.kdl"), "binds {}\n").expect("write");
        assert_eq!(config(dir.path())[0].about, "include");
        assert_eq!(config(dir.path())[0].level, Level::Fail);
    }

    #[test]
    fn missing_portals_are_named() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(portals(&[dir.path()]).level, Level::Fail);
        let portals_dir = dir.path().join("xdg-desktop-portal/portals");
        std::fs::create_dir_all(&portals_dir).expect("dir");
        std::fs::write(portals_dir.join("gtk.portal"), "").expect("write");
        assert_eq!(portals(&[dir.path()]).level, Level::Warn);
    }
}
