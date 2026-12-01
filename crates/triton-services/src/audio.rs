//! `PipeWire` through its `PulseAudio` interface, using `pactl` off the UI thread:
//! `pactl subscribe` reports changes, JSON listings give the state.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::model::{Audio, AudioDevice, AudioStream, Command, Update};
use crate::runtime::{Event, Failure, Sink, drain_latest};

/// Collect a burst of events (a volume drag) before re-reading.
const SETTLE: Duration = Duration::from_millis(60);
/// `PulseAudio`'s 100 % volume value.
const NORM: f64 = 65_536.0;

#[derive(Debug, Deserialize)]
struct Channel {
    value: u32,
}

#[derive(Debug, Deserialize)]
struct Device {
    index: u32,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    mute: bool,
    #[serde(default)]
    volume: std::collections::BTreeMap<String, Channel>,
}

impl Device {
    fn percent(&self) -> u8 {
        let loudest = self.volume.values().map(|c| c.value).max().unwrap_or(0);
        (f64::from(loudest) * 100.0 / NORM)
            .round()
            .clamp(0.0, 255.0) as u8
    }

    fn is_monitor(&self) -> bool {
        self.name.ends_with(".monitor")
    }

    fn summary(&self, default: &str) -> AudioDevice {
        AudioDevice {
            id: self.name.clone(),
            label: if self.description.is_empty() {
                self.name.clone()
            } else {
                self.description.clone()
            },
            is_default: self.name == default,
        }
    }
}

#[derive(Debug, Deserialize)]
struct Recorder {
    source: u32,
    #[serde(default)]
    corked: bool,
    #[serde(default)]
    properties: std::collections::BTreeMap<String, serde_json::Value>,
}

impl Recorder {
    fn app(&self) -> String {
        self.properties
            .get("application.name")
            .and_then(serde_json::Value::as_str)
            .filter(|name| !name.is_empty())
            .map_or_else(|| "Microphone".to_owned(), str::to_owned)
    }
}

#[derive(Debug, Deserialize)]
struct Player {
    index: u32,
    #[serde(default)]
    mute: bool,
    #[serde(default)]
    volume: std::collections::BTreeMap<String, Channel>,
    #[serde(default)]
    properties: std::collections::BTreeMap<String, serde_json::Value>,
}

impl Player {
    /// `None` for sounds that are not an application's, such as event sounds.
    fn stream(&self) -> Option<AudioStream> {
        let text = |key| self.properties.get(key).and_then(serde_json::Value::as_str);
        if text("media.role") == Some("event") {
            return None;
        }
        let loudest = self.volume.values().map(|c| c.value).max().unwrap_or(0);
        Some(AudioStream {
            index: self.index,
            app: text("application.name")
                .filter(|n| !n.is_empty())
                .or_else(|| text("media.name"))
                .unwrap_or("Application")
                .to_owned(),
            volume: (f64::from(loudest) * 100.0 / NORM)
                .round()
                .clamp(0.0, 255.0) as u8,
            muted: self.mute,
        })
    }
}

/// The raw replies of one read.
struct Listing<'a> {
    sinks: &'a [u8],
    sources: &'a [u8],
    recorders: &'a [u8],
    players: &'a [u8],
    default_sink: &'a str,
    default_source: &'a str,
}

fn parse(listing: &Listing<'_>) -> Result<Audio, serde_json::Error> {
    let sinks: Vec<Device> = serde_json::from_slice(listing.sinks)?;
    let sources: Vec<Device> = serde_json::from_slice(listing.sources)?;
    let recorders: Vec<Recorder> = serde_json::from_slice(listing.recorders)?;
    let players: Vec<Player> = serde_json::from_slice(listing.players)?;
    let sink = sinks.iter().find(|d| d.name == listing.default_sink);
    let source = sources
        .iter()
        .find(|d| d.name == listing.default_source && !d.is_monitor());
    let recording = recorders.iter().find(|r| {
        !r.corked
            && sources
                .iter()
                .any(|s| s.index == r.source && !s.is_monitor())
    });
    let mic_app = recording.map(Recorder::app);
    Ok(Audio {
        available: !sinks.is_empty(),
        volume: sink.map_or(0, Device::percent),
        muted: sink.is_some_and(|d| d.mute),
        mic_volume: source.map_or(0, Device::percent),
        mic_muted: source.is_some_and(|d| d.mute),
        mic_app,
        outputs: sinks
            .iter()
            .map(|d| d.summary(listing.default_sink))
            .collect(),
        inputs: sources
            .iter()
            .filter(|d| !d.is_monitor())
            .map(|d| d.summary(listing.default_source))
            .collect(),
        streams: players.iter().filter_map(Player::stream).collect(),
    })
}

async fn run_pactl(pactl: &Path, args: &[&str]) -> std::io::Result<Vec<u8>> {
    // Awaited on the services thread, never the UI thread.
    let output = tokio::process::Command::new(pactl)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .await?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

async fn read(pactl: &Path) -> Audio {
    let read = async {
        let sinks = run_pactl(pactl, &["-f", "json", "list", "sinks"]).await?;
        let sources = run_pactl(pactl, &["-f", "json", "list", "sources"]).await?;
        let recorders = run_pactl(pactl, &["-f", "json", "list", "source-outputs"]).await?;
        let players = run_pactl(pactl, &["-f", "json", "list", "sink-inputs"]).await?;
        let default_sink = run_pactl(pactl, &["get-default-sink"]).await?;
        let default_source = run_pactl(pactl, &["get-default-source"]).await?;
        parse(&Listing {
            sinks: &sinks,
            sources: &sources,
            recorders: &recorders,
            players: &players,
            default_sink: String::from_utf8_lossy(&default_sink).trim(),
            default_source: String::from_utf8_lossy(&default_source).trim(),
        })
        .map_err(std::io::Error::other)
    };
    read.await.unwrap_or_else(|err: std::io::Error| {
        debug!(%err, "audio unavailable");
        Audio::default()
    })
}

fn arguments(command: &Command) -> Option<[String; 3]> {
    let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
    let args =
        |verb: &str, target: &str, value: String| [verb.to_owned(), target.to_owned(), value];
    Some(match command {
        Command::SetVolume(v) => args("set-sink-volume", "@DEFAULT_SINK@", format!("{v}%")),
        Command::SetMuted(m) => args("set-sink-mute", "@DEFAULT_SINK@", flag(*m)),
        Command::SetMicVolume(v) => args("set-source-volume", "@DEFAULT_SOURCE@", format!("{v}%")),
        Command::SetMicMuted(m) => args("set-source-mute", "@DEFAULT_SOURCE@", flag(*m)),
        _ => return None,
    })
}

async fn run_command(pactl: &Path, command: &Command) -> std::io::Result<()> {
    match command {
        Command::SetStreamVolume(index, v) => {
            let (index, v) = (index.to_string(), format!("{v}%"));
            run_pactl(pactl, &["set-sink-input-volume", &index, &v])
                .await
                .map(drop)
        }
        Command::SetStreamMuted(index, muted) => {
            let (index, muted) = (index.to_string(), if *muted { "1" } else { "0" });
            run_pactl(pactl, &["set-sink-input-mute", &index, muted])
                .await
                .map(drop)
        }
        Command::SetOutput(id) => run_pactl(pactl, &["set-default-sink", id]).await.map(drop),
        Command::SetInput(id) => run_pactl(pactl, &["set-default-source", id])
            .await
            .map(drop),
        // Setting a volume on a muted device should be audible.
        Command::SetVolume(_) => {
            run_pactl(pactl, &["set-sink-mute", "@DEFAULT_SINK@", "0"]).await?;
            let [a, b, c] = arguments(command).unwrap_or_default();
            run_pactl(pactl, &[&a, &b, &c]).await.map(drop)
        }
        _ => {
            let Some([a, b, c]) = arguments(command) else {
                return Ok(());
            };
            run_pactl(pactl, &[&a, &b, &c]).await.map(drop)
        }
    }
}

/// The running `pactl subscribe`; killed when dropped.
struct Subscription {
    _child: Child,
    lines: Lines<BufReader<ChildStdout>>,
}

fn subscribe(pactl: &Path) -> std::io::Result<Subscription> {
    let mut child = tokio::process::Command::new(pactl)
        .arg("subscribe")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("pactl subscribe has no stdout"))?;
    Ok(Subscription {
        _child: child,
        lines: BufReader::new(stdout).lines(),
    })
}

/// `true` for events that can change what is shown.
fn is_relevant(line: &str) -> bool {
    [
        " on sink ",
        " on sink-input ",
        " on source",
        " on server",
        " on card ",
    ]
    .iter()
    .any(|what| line.contains(what))
}

/// Next relevant event; `None` once the subscription ends.
async fn next_event(subscription: &mut Option<Subscription>) -> Option<()> {
    let Some(sub) = subscription else {
        return std::future::pending().await;
    };
    loop {
        let line = sub.lines.next_line().await.ok()??;
        if is_relevant(&line) {
            return Some(());
        }
    }
}

/// Waits before subscribing again, doubling while the sound server stays away.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);

pub(crate) async fn run(pactl: PathBuf, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let mut subscription = None;
    let mut retry = RETRY_FIRST;
    let mut retry_at = Some(tokio::time::Instant::now());
    let mut state = None;

    loop {
        tokio::select! {
            () = tokio::time::sleep_until(retry_at.unwrap_or_else(tokio::time::Instant::now)),
                if retry_at.is_some() =>
            {
                retry_at = None;
                match subscribe(&pactl) {
                    Ok(sub) => subscription = Some(sub),
                    // Not installed: asking again will not help.
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        warn!(%err, "pactl is not installed; no audio");
                    }
                    Err(err) => {
                        warn!(%err, "cannot watch audio");
                        retry_at = Some(tokio::time::Instant::now() + retry);
                        retry = (retry * 2).min(RETRY_MAX);
                    }
                }
            }
            event = next_event(&mut subscription) => {
                if event.is_none() {
                    // The sound server went away or restarted.
                    warn!(?retry, "pactl subscribe ended; trying again");
                    subscription = None;
                    retry_at = Some(tokio::time::Instant::now() + retry);
                    retry = (retry * 2).min(RETRY_MAX);
                } else {
                    retry = RETRY_FIRST;
                    let deadline = tokio::time::Instant::now() + SETTLE;
                    while let Ok(Some(())) =
                        tokio::time::timeout_at(deadline, next_event(&mut subscription)).await
                    {}
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                for command in drain_latest(command, &mut commands) {
                    if let Err(err) = run_command(&pactl, &command).await {
                        warn!(%err, ?command, "audio command failed");
                        sink.event(Event::Failed(Failure::Sound));
                    }
                }
            }
        }
        let next = read(&pactl).await;
        if state.as_ref() != Some(&next) {
            state = Some(next.clone());
            sink.update(Update::Audio(next));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SINKS: &str = r#"[
        {"index":54,"name":"speakers","description":"Built-in Speaker","mute":false,
         "volume":{"front-left":{"value":32768},"front-right":{"value":42598}}},
        {"index":55,"name":"headset","description":"","mute":true,"volume":{}}
    ]"#;
    const SOURCES: &str = r#"[
        {"index":60,"name":"speakers.monitor","mute":false,"volume":{}},
        {"index":61,"name":"mic","description":"Mic","mute":true,"volume":{"mono":{"value":65536}}}
    ]"#;

    fn listing(recorders: &str) -> Listing<'_> {
        Listing {
            sinks: SINKS.as_bytes(),
            sources: SOURCES.as_bytes(),
            recorders: recorders.as_bytes(),
            players: br#"[{"index":7,"properties":{"application.name":"Music"},
                "volume":{"mono":{"value":32768}}},
                {"index":8,"properties":{"media.role":"event"}}]"#,
            default_sink: "speakers",
            default_source: "mic",
        }
    }

    #[test]
    fn parses_default_devices_and_skips_monitors() {
        let audio = parse(&listing("[]")).expect("parse");
        assert!(audio.available);
        assert_eq!(audio.volume, 65, "the loudest channel");
        assert!(!audio.muted);
        assert_eq!((audio.mic_volume, audio.mic_muted), (100, true));
        assert_eq!(audio.inputs.len(), 1);
        assert_eq!(audio.outputs[1].label, "headset", "falls back to the name");
        assert!(audio.outputs[0].is_default);
        assert_eq!(audio.mic_app, None);
        assert_eq!(audio.streams.len(), 1);
        assert_eq!(
            (audio.streams[0].app.as_str(), audio.streams[0].volume),
            ("Music", 50)
        );
    }

    #[test]
    fn only_live_recording_from_a_real_source_counts() {
        let app = |json| parse(&listing(json)).expect("parse").mic_app;
        let named = r#"[{"source":61,"corked":false,"properties":{"application.name":"Meet"}}]"#;
        assert_eq!(app(named).as_deref(), Some("Meet"));
        assert_eq!(
            app(r#"[{"source":61,"corked":false}]"#).as_deref(),
            Some("Microphone")
        );
        assert_eq!(app(r#"[{"source":61,"corked":true}]"#), None);
        assert_eq!(app(r#"[{"source":60,"corked":false}]"#), None, "monitor");
    }

    #[test]
    fn events_that_matter() {
        assert!(is_relevant("Event 'change' on sink #54"));
        assert!(is_relevant("Event 'new' on source-output #6"));
        assert!(is_relevant("Event 'change' on server #-1"));
        assert!(!is_relevant("Event 'new' on client #627"));
    }
}
