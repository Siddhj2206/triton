//! What the shell asks of the desktop around it: GNOME's settings, event
//! sounds, opening files, and the locale's units. The shell decides what
//! and when; this does it, off the UI thread.

use std::process::Stdio;

use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::model::{Command, Event};
use crate::runtime::Sink;
use crate::{gsettings, sounds};

/// Whether `locale`, or else the session's, measures in Fahrenheit and miles.
async fn imperial(locale: Option<&str>) -> bool {
    let mut ask = tokio::process::Command::new("locale");
    ask.arg("measurement").stdin(Stdio::null());
    if let Some(locale) = locale {
        ask.env("LC_ALL", locale);
    }
    // 1 is metric, 2 is imperial.
    ask.output()
        .await
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "2")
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
                sink.event(Event::Imperial(imperial(locale.as_deref()).await));
            }
            other => debug!(?other, "not a desktop command"),
        }
    }
}
