//! What the shell asks of the desktop around it: GNOME's settings, event
//! sounds, opening files, and the locale's units. The shell decides what
//! and when; this does it, off the UI thread.

use std::process::Stdio;

use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::model::{Command, Event};
use crate::runtime::Sink;
use crate::{gsettings, sounds};

/// Triton's metric/US units choice follows the territory of the formats
/// locale. Honor the category override even when the UI language differs.
fn imperial(locale: Option<&str>) -> bool {
    let session;
    let code = if let Some(code) = locale.filter(|s| !s.is_empty()) {
        code
    } else {
        session = ["LC_ALL", "LC_MEASUREMENT", "LANG"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|v| !v.is_empty());
        session.as_deref().unwrap_or("C")
    };
    uses_us_units(code)
}

fn uses_us_units(code: &str) -> bool {
    code.split(['.', '@'])
        .next()
        .unwrap_or_default()
        .split(['_', '-'])
        .skip(1)
        .find(|part| part.len() == 2 || part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit()))
        .is_some_and(|region| region.eq_ignore_ascii_case("US") || region == "840")
}

#[test]
fn units_follow_territory_instead_of_language() {
    for code in ["en_US.UTF-8", "es_US.utf8", "yi_US@foo", "en-Latn-US"] {
        assert!(uses_us_units(code));
    }
    for code in [
        "C",
        "POSIX",
        "en_GB.UTF-8",
        "en_IE",
        "de_DE",
        "es_PR",
        "en_GB@US",
    ] {
        assert!(!uses_us_units(code));
    }
}

pub(crate) async fn run(mut commands: mpsc::Receiver<Command>, sink: Sink) {
    while let Some(command) = commands.recv().await {
        match command {
            // In order: a later value of a key wins.
            Command::SetDesktopSetting { schema, key, value } => {
                if let Err(err) = gsettings::set(&schema, &key, &value).await {
                    warn!(%err, schema, key, "cannot change a desktop setting");
                }
            }
            Command::PlaySound { sound, volume } => {
                tokio::spawn(sounds::play(sound, volume));
            }
            Command::OpenPath(path) => {
                let opened = tokio::process::Command::new("xdg-open")
                    .arg(&path)
                    .stdin(Stdio::null())
                    .spawn();
                match opened {
                    Ok(mut child) => {
                        tokio::spawn(async move { child.wait().await });
                    }
                    Err(err) => warn!(%err, path, "cannot open"),
                }
            }
            Command::ReadMeasurement(locale) => {
                sink.event(Event::Imperial(imperial(locale.as_deref())));
            }
            other => debug!(?other, "not a desktop command"),
        }
    }
}
