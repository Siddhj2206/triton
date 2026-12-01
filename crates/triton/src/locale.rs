//! The user's language and formats, set for their own session in
//! `environment.d`, which the next sign-in reads.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tracing::warn;

use crate::fs_util::atomic_write;

/// The categories that say how numbers, dates and the like are written.
const FORMATS: [&str; 5] = [
    "LC_NUMERIC",
    "LC_TIME",
    "LC_MONETARY",
    "LC_MEASUREMENT",
    "LC_PAPER",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Locales {
    /// Every installed UTF-8 locale and what to call it.
    pub all: Vec<(String, String)>,
    pub language: String,
    pub formats: String,
}

impl Locales {
    pub fn name(&self, code: &str) -> String {
        self.all
            .iter()
            .find(|(c, _)| c == code)
            .map_or_else(|| code.to_owned(), |(_, name)| name.clone())
    }

    /// What is installed and what `config_home` or the environment chooses.
    /// Blocking, briefly.
    #[expect(clippy::disallowed_methods, reason = "once, when the page is opened")]
    pub fn read(config_home: &Path) -> Self {
        let installed = Command::new("localectl")
            .arg("list-locales")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
            .unwrap_or_default();
        let languages = iso_names("639-2", "alpha_2");
        let countries = iso_names("3166-1", "alpha_2");
        let all = installed
            .lines()
            .map(str::trim)
            .filter(|code| code.ends_with(".UTF-8"))
            .map(|code| (code.to_owned(), describe(code, &languages, &countries)))
            .collect();
        let held = std::fs::read_to_string(file(config_home)).unwrap_or_default();
        let value = |key: &str| {
            let ours = held
                .lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .map(str::to_owned);
            ours.or_else(|| std::env::var(key).ok().filter(|v| !v.is_empty()))
        };
        let language = value("LANG").unwrap_or_else(|| "en_US.UTF-8".to_owned());
        let formats = value("LC_TIME").unwrap_or_else(|| language.clone());
        Self {
            all,
            language,
            formats,
        }
    }

    pub fn save(&self, config_home: &Path) -> bool {
        let mut text = format!("LANG={}\n", self.language);
        for key in FORMATS {
            text += &format!("{key}={}\n", self.formats);
        }
        atomic_write(&file(config_home), &text, "locale")
            .inspect_err(|(op, path, err)| {
                warn!(op, %err, path = %path.display(), "cannot save the language");
            })
            .is_ok()
    }
}

fn file(config_home: &Path) -> PathBuf {
    config_home.join("environment.d/triton-locale.conf")
}

/// Codes and names from the iso-codes package, if it is installed.
fn iso_names(standard: &str, key: &str) -> Vec<(String, String)> {
    let path = format!("/usr/share/iso-codes/json/iso_{standard}.json");
    let Some(json) = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    else {
        return Vec::new();
    };
    json.get(standard)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let code = entry.get(key)?.as_str()?;
            let name = entry.get("name")?.as_str()?;
            Some((code.to_owned(), name.to_owned()))
        })
        .collect()
}

/// `en_GB.UTF-8` as `English (United Kingdom)`.
fn describe(code: &str, languages: &[(String, String)], countries: &[(String, String)]) -> String {
    let bare = code.split(['.', '@']).next().unwrap_or(code);
    let (language, country) = bare.split_once('_').unwrap_or((bare, ""));
    let find = |list: &[(String, String)], code: &str| {
        list.iter()
            .find(|(c, _)| c == code)
            .map(|(_, name)| name.split(';').next().unwrap_or(name).to_owned())
    };
    let Some(language) = find(languages, language) else {
        return code.to_owned();
    };
    match find(countries, country) {
        Some(country) => format!("{language} ({country})"),
        None => language,
    }
}

/// Whether the locale measures in Fahrenheit and miles.
#[expect(clippy::disallowed_methods, reason = "once, before the shell starts")]
pub(crate) fn imperial() -> bool {
    let out = std::process::Command::new("locale")
        .arg("measurement")
        .output();
    // 1 is metric, 2 is imperial.
    out.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "2")
}

/// The day the locale starts its week on, 0 for Sunday, worked out as GNOME
/// does from the C library's `week-1stday` and `first_weekday`.
#[expect(clippy::disallowed_methods, reason = "once, before the shell starts")]
pub(crate) fn week_start() -> Option<u8> {
    let out = std::process::Command::new("locale")
        .args(["week-1stday", "first_weekday"])
        .output()
        .ok()?;
    week_start_of(&String::from_utf8_lossy(&out.stdout))
}

fn week_start_of(said: &str) -> Option<u8> {
    let mut lines = said.lines();
    let first_week_day: jiff::civil::Date =
        jiff::fmt::strtime::parse("%Y%m%d", lines.next()?.trim())
            .ok()?
            .to_date()
            .ok()?;
    let first: u8 = lines.next()?.trim().parse().ok()?;
    let base = first_week_day
        .weekday()
        .to_sunday_zero_offset()
        .unsigned_abs();
    Some((base + first.checked_sub(1)?) % 7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_week_starts_where_the_c_library_says() {
        // en_GB: Monday. en_US: Sunday.
        assert_eq!(week_start_of("19971130\n2\n"), Some(1));
        assert_eq!(week_start_of("19971130\n1\n"), Some(0));
        assert_eq!(week_start_of(""), None);
    }

    #[test]
    fn a_choice_is_written_for_the_next_session_and_read_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let chosen = Locales {
            all: Vec::new(),
            language: "en_GB.UTF-8".to_owned(),
            formats: "de_DE.UTF-8".to_owned(),
        };
        assert!(chosen.save(dir.path()));
        let back = Locales::read(dir.path());
        assert_eq!(
            (back.language, back.formats),
            (chosen.language, chosen.formats)
        );
        let languages = [("en".to_owned(), "English".to_owned())];
        let countries = [("GB".to_owned(), "United Kingdom".to_owned())];
        assert_eq!(
            describe("en_GB.UTF-8", &languages, &countries),
            "English (United Kingdom)"
        );
    }
}
