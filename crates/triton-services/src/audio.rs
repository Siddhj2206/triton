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

use crate::dbus;
use crate::model::{
    Audio, AudioCard, AudioDevice, AudioPort, AudioStream, CardProfile, ComboJack, Command,
    JackUse, Update,
};
use crate::model::{Event, Failure};
use crate::runtime::{Sink, drain_latest};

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
    /// The speaker positions in order, comma separated.
    #[serde(default)]
    channel_map: String,
    #[serde(default)]
    properties: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    ports: Vec<Port>,
    #[serde(default)]
    active_port: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Port {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    availability: String,
}

#[derive(Debug, Deserialize)]
struct CardProfileEntry {
    #[serde(default)]
    description: String,
    #[serde(default)]
    available: bool,
}

#[derive(Debug, Deserialize)]
struct CardPort {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    availability_group: String,
    #[serde(default)]
    availability: String,
}

#[derive(Debug, Deserialize)]
struct Card {
    name: String,
    #[serde(default)]
    properties: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    profiles: std::collections::BTreeMap<String, CardProfileEntry>,
    #[serde(default)]
    active_profile: String,
    #[serde(default)]
    ports: std::collections::BTreeMap<String, CardPort>,
}

/// A card's ports that matter to a combo jack, by name, found as gvc's
/// `get_headset_ports` finds them: the headphones with an availability
/// group, the inputs sharing that group, and the built-in speaker and mic.
#[derive(Debug, Default, PartialEq, Eq)]
struct JackPorts<'a> {
    headphones: Option<&'a str>,
    headset_mic: Option<&'a str>,
    headphone_mic: Option<&'a str>,
    speaker: Option<&'a str>,
    internal_mic: Option<&'a str>,
}

/// `PulseAudio` names inputs `analog-input-…`, `PipeWire` `[In] …`.
fn is_input(port: &str) -> bool {
    port.starts_with("[In]") || port.contains("input")
}

impl Card {
    fn jack_ports(&self) -> JackPorts<'_> {
        let mut found = JackPorts::default();
        for (name, port) in &self.ports {
            match port.kind.as_str() {
                "Headphones" if !port.availability_group.is_empty() => {
                    found.headphones.get_or_insert(name);
                }
                "Speaker" => {
                    found.speaker.get_or_insert(name);
                }
                "Mic" if port.availability_group.is_empty() && is_input(name) => {
                    found.internal_mic.get_or_insert(name);
                }
                _ => {}
            }
        }
        let group = found
            .headphones
            .and_then(|h| self.ports.get(h))
            .map(|h| h.availability_group.as_str());
        for (name, port) in &self.ports {
            if Some(port.availability_group.as_str()) != group || !is_input(name) {
                continue;
            }
            match port.kind.as_str() {
                "Headset" => {
                    found.headset_mic.get_or_insert(name);
                }
                "Mic" => {
                    found.headphone_mic.get_or_insert(name);
                }
                _ => {}
            }
        }
        found
    }

    fn jack(&self) -> Option<ComboJack> {
        let ports = self.jack_ports();
        let headphones = self.ports.get(ports.headphones?)?;
        (ports.headset_mic.is_some() || ports.headphone_mic.is_some()).then(|| ComboJack {
            plugged: headphones.availability != "not available",
            headset: ports.headset_mic.is_some(),
            mic: ports.headphone_mic.is_some(),
        })
    }
}

/// The `pactl` calls that make `card` use its jack for `what`, as gvc's
/// `gvc_mixer_control_set_headset_port` does: the port on whichever of the
/// card's outputs and inputs has it, and that device made the default.
fn use_jack(
    cards: &[Card],
    sinks: &[Device],
    sources: &[Device],
    card: &str,
    what: JackUse,
) -> Vec<Vec<String>> {
    let Some(found) = cards.iter().find(|c| c.name == card) else {
        return Vec::new();
    };
    let ports = found.jack_ports();
    let (output, input) = match what {
        JackUse::Headphones => (ports.headphones, ports.internal_mic),
        JackUse::Headset => (ports.headphones, ports.headset_mic),
        JackUse::Microphone => (ports.speaker, ports.headphone_mic),
    };
    let mut calls = Vec::new();
    let mut choose = |devices: &[Device], port: Option<&str>, set_port: &str, default: &str| {
        let Some(port) = port else { return };
        let Some(device) = devices.iter().find(|d| {
            d.properties
                .get("device.name")
                .and_then(serde_json::Value::as_str)
                == Some(card)
                && d.ports.iter().any(|p| p.name == port)
        }) else {
            return;
        };
        if device.active_port.as_deref() != Some(port) {
            calls.push(vec![
                set_port.to_owned(),
                device.name.clone(),
                port.to_owned(),
            ]);
        }
        calls.push(vec![default.to_owned(), device.name.clone()]);
    };
    choose(sinks, output, "set-sink-port", "set-default-sink");
    choose(sources, input, "set-source-port", "set-default-source");
    calls
}

impl Card {
    fn summary(&self) -> AudioCard {
        let text = |key| self.properties.get(key).and_then(serde_json::Value::as_str);
        let mut profiles: Vec<CardProfile> = self
            .profiles
            .iter()
            .filter(|(name, p)| p.available && name.as_str() != "off")
            .map(|(name, p)| CardProfile {
                name: name.clone(),
                label: if p.description.is_empty() {
                    name.clone()
                } else {
                    p.description.clone()
                },
            })
            .collect();
        profiles.sort_by(|a, b| a.label.cmp(&b.label));
        AudioCard {
            name: self.name.clone(),
            label: text("device.description").unwrap_or(&self.name).to_owned(),
            bluetooth: text("api.bluez5.address").map(str::to_owned),
            profiles,
            active: self.active_profile.clone(),
            jack: self.jack(),
        }
    }
}

impl Device {
    fn positions(&self) -> Vec<String> {
        self.channel_map
            .split(',')
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn balance(&self) -> i8 {
        let levels: Vec<(&str, u32)> = self
            .volume
            .iter()
            .map(|(position, c)| (position.as_str(), c.value))
            .collect();
        balance(&levels)
    }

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
            card: self
                .properties
                .get("device.name")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            // GNOME lists only connectors that are, or may be, plugged in.
            ports: self
                .ports
                .iter()
                .filter(|p| p.availability != "not available")
                .map(|p| AudioPort {
                    name: p.name.clone(),
                    label: if p.description.is_empty() {
                        p.name.clone()
                    } else {
                        p.description.clone()
                    },
                })
                .collect(),
            port: self.active_port.clone(),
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
    fn is_meter(&self) -> bool {
        self.properties
            .get("application.id")
            .and_then(serde_json::Value::as_str)
            == Some(METER_ID)
    }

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

/// The lists of one read, parsed.
struct Listing<'a> {
    sinks: &'a [Device],
    sources: &'a [Device],
    recorders: &'a [Recorder],
    players: &'a [Player],
    cards: &'a [Card],
    default_sink: &'a str,
    default_source: &'a str,
}

fn summary(listing: &Listing<'_>) -> Audio {
    let Listing {
        sinks,
        sources,
        recorders,
        players,
        cards,
        ..
    } = *listing;
    let sink = sinks.iter().find(|d| d.name == listing.default_sink);
    let source = sources
        .iter()
        .find(|d| d.name == listing.default_source && !d.is_monitor());
    let recording = recorders.iter().find(|r| {
        !r.corked
            && !r.is_meter()
            && sources
                .iter()
                .any(|s| s.index == r.source && !s.is_monitor())
    });
    let mic_app = recording.map(Recorder::app);
    Audio {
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
        balance: sink.map_or(0, Device::balance),
        channels: sink.map(Device::positions).unwrap_or_default(),
        alert_volume: 100,
        cards: cards.iter().map(Card::summary).collect(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

fn side(position: &str) -> Option<Side> {
    if position.contains("left") {
        Some(Side::Left)
    } else if position.contains("right") {
        Some(Side::Right)
    } else {
        None
    }
}

/// `PulseAudio`'s balance (`pa_cvolume_get_balance`) in percent: how much
/// quieter the left speakers are than the right, negative the other way.
fn balance(levels: &[(&str, u32)]) -> i8 {
    let mean = |wanted| {
        let side: Vec<f64> = levels
            .iter()
            .filter(|(position, _)| side(position) == Some(wanted))
            .map(|(_, value)| f64::from(*value))
            .collect();
        (!side.is_empty()).then(|| side.iter().sum::<f64>() / side.len() as f64)
    };
    let (Some(left), Some(right)) = (mean(Side::Left), mean(Side::Right)) else {
        return 0;
    };
    let balance = if left == right {
        0.0
    } else if left > right {
        right / left - 1.0
    } else {
        1.0 - left / right
    };
    (balance * 100.0).round().clamp(-100.0, 100.0) as i8
}

/// Each speaker's raw volume for `percent` on the loudest at `balance`, as
/// `pa_cvolume_set_balance` spreads it.
fn spread(positions: &[String], percent: u8, balance: i8) -> Vec<u32> {
    let loudest = f64::from(percent) * NORM / 100.0;
    let balance = f64::from(balance.clamp(-100, 100)) / 100.0;
    positions
        .iter()
        .map(|position| {
            let level = match side(position) {
                Some(Side::Left) if balance > 0.0 => loudest * (1.0 - balance),
                Some(Side::Right) if balance < 0.0 => loudest * (1.0 + balance),
                _ => loudest,
            };
            level.round() as u32
        })
        .collect()
}

/// Whether the speakers have a left and a right to balance.
fn balances(positions: &[String]) -> bool {
    let has = |wanted| positions.iter().any(|p| side(p) == Some(wanted));
    has(Side::Left) && has(Side::Right)
}

/// Where `PipeWire` keeps the volume `PulseAudio` gives the `event` role, which
/// is what GNOME's alert volume sets.
const ALERT_KEY: &str = "restore.stream.Output/Audio.media.role:Notification";

/// The JSON value `pw-metadata` prints for [`ALERT_KEY`], if it has one.
fn alert_entry(listing: &str) -> Option<&str> {
    let line = listing.lines().find(|l| l.contains(ALERT_KEY))?;
    let start = line.find("value:'")? + "value:'".len();
    let end = line.rfind("' type:")?;
    line.get(start..end)
}

/// The alert volume in percent; stream volumes are kept cubed.
fn alert_percent(entry: &str) -> Option<u8> {
    let value: serde_json::Value = serde_json::from_str(entry).ok()?;
    let linear = value.get("volume")?.as_f64()?;
    Some((linear.max(0.0).cbrt() * 100.0).round().clamp(0.0, 100.0) as u8)
}

/// `entry` with every channel at `percent`; a new stereo entry without one.
fn with_alert_volume(entry: Option<&str>, percent: u8) -> String {
    let linear = (f64::from(percent.min(100)) / 100.0).powi(3);
    let mut value = entry
        .and_then(|e| serde_json::from_str::<serde_json::Value>(e).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({ "mute": false, "channels": ["FL", "FR"] }));
    let channels = value
        .get("channels")
        .and_then(serde_json::Value::as_array)
        .map_or(2, Vec::len)
        .max(1);
    value["volume"] = linear.into();
    value["volumes"] = vec![linear; channels].into();
    value.to_string()
}

async fn run_tool(program: &str, args: &[&str]) -> std::io::Result<String> {
    let output = tokio::process::Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

async fn alert_listing() -> std::io::Result<String> {
    run_tool("pw-metadata", &["-n", "route-settings", "0", ALERT_KEY]).await
}

/// Full volume when nothing was ever set, as for any new stream.
async fn read_alert_volume() -> u8 {
    match alert_listing().await {
        Ok(listing) => alert_entry(&listing).and_then(alert_percent).unwrap_or(100),
        Err(err) => {
            debug!(%err, "cannot read the alert volume");
            100
        }
    }
}

async fn set_alert_volume(percent: u8) -> std::io::Result<()> {
    let listing = alert_listing().await?;
    let entry = with_alert_volume(alert_entry(&listing), percent);
    let args = [
        "-n",
        "route-settings",
        "0",
        ALERT_KEY,
        &entry,
        "Spa:String:JSON",
    ];
    run_tool("pw-metadata", &args).await.map(drop)
}

const SOUNDS: &str = "/usr/share/sounds/freedesktop/stereo";

/// Say which speaker plays, on that speaker alone, as GNOME's test does.
fn test_speaker(position: &str) -> std::io::Result<()> {
    let named = Path::new(SOUNDS).join(format!("audio-channel-{position}.oga"));
    let sound = if named.exists() {
        named
    } else {
        Path::new(SOUNDS).join("audio-test-signal.oga")
    };
    // The sounds are mono: mapped to one position, only that speaker plays.
    tokio::process::Command::new("paplay")
        .arg(format!("--channel-map={position}"))
        .arg("--property=media.role=test")
        .arg(sound)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

/// What the level meter's own recording is called, so it is not taken for an
/// application using the microphone.
const METER_ID: &str = "triton.level-meter";

/// Samples a second the meter reads, and how many make one reading.
const METER_RATE: usize = 8000;
const METER_CHUNK: usize = METER_RATE / 25;

/// The running recording the meter reads; stopped when dropped.
struct Meter {
    _child: Child,
    stdout: ChildStdout,
    buffer: Vec<u8>,
}

fn start_meter() -> std::io::Result<Meter> {
    // No device: `PipeWire` keeps an untargeted stream on the default source.
    let mut child = tokio::process::Command::new("parec")
        .args([
            "--raw",
            "--format=s16le",
            "--channels=1",
            "--latency-msec=40",
            "--client-name=Triton",
        ])
        .arg(format!("--rate={METER_RATE}"))
        .arg(format!("--property=application.id={METER_ID}"))
        .arg("--property=media.role=Production")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("parec has no stdout"))?;
    Ok(Meter {
        _child: child,
        stdout,
        buffer: Vec::with_capacity(METER_CHUNK * 2),
    })
}

/// The loudest sample of a chunk, on a decibel scale from -60 dB (0) to full
/// scale (100), as GNOME's level bars show it.
fn level(samples: &[u8]) -> u8 {
    let peak = samples
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair).unsigned_abs())
        .max()
        .unwrap_or(0);
    if peak == 0 {
        return 0;
    }
    let db = 20.0 * (f64::from(peak) / 32768.0).log10();
    ((db + 60.0) / 60.0 * 100.0).round().clamp(0.0, 100.0) as u8
}

/// The next reading; `None` once the recording ends.
async fn next_level(meter: &mut Option<Meter>) -> Option<u8> {
    use tokio::io::AsyncReadExt;
    let Some(meter) = meter else {
        return std::future::pending().await;
    };
    let mut chunk = [0_u8; 512];
    loop {
        let read = meter.stdout.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        meter.buffer.extend_from_slice(&chunk[..read]);
        if meter.buffer.len() >= METER_CHUNK * 2 {
            let level = level(&meter.buffer);
            meter.buffer.clear();
            return Some(level);
        }
    }
}

async fn run_pactl(pactl: &Path, args: &[&str]) -> std::io::Result<Vec<u8>> {
    // Awaited on the services thread, never the UI thread.
    let output = tokio::process::Command::new(pactl)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .kill_on_drop(true)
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

/// One `pactl` list (or default) as last read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum List {
    Sinks,
    Sources,
    Recorders,
    Players,
    Cards,
    DefaultSink,
    DefaultSource,
}

impl List {
    const ALL: [Self; 7] = [
        Self::Sinks,
        Self::Sources,
        Self::Recorders,
        Self::Players,
        Self::Cards,
        Self::DefaultSink,
        Self::DefaultSource,
    ];

    fn args(self) -> &'static [&'static str] {
        match self {
            Self::Sinks => &["-f", "json", "list", "sinks"],
            Self::Sources => &["-f", "json", "list", "sources"],
            Self::Recorders => &["-f", "json", "list", "source-outputs"],
            Self::Players => &["-f", "json", "list", "sink-inputs"],
            Self::Cards => &["-f", "json", "list", "cards"],
            Self::DefaultSink => &["get-default-sink"],
            Self::DefaultSource => &["get-default-source"],
        }
    }

    /// What a `pactl subscribe` line says changed; nothing for clients,
    /// modules and samples, which are not shown.
    fn named_by(line: &str) -> &'static [Self] {
        if line.contains(" on sink-input ") {
            &[Self::Players]
        } else if line.contains(" on sink ") {
            &[Self::Sinks]
        } else if line.contains(" on source-output ") {
            &[Self::Recorders]
        } else if line.contains(" on source ") {
            &[Self::Sources]
        } else if line.contains(" on card ") {
            &[Self::Cards]
        } else if line.contains(" on server") {
            &[Self::DefaultSink, Self::DefaultSource]
        } else {
            &[]
        }
    }
}

/// What `pactl` said, each list kept parsed until an event names it: a
/// stream starting costs one `pactl` call and one parse, not seven.
#[derive(Debug, Default)]
struct Lists {
    sinks: Option<Vec<Device>>,
    sources: Option<Vec<Device>>,
    recorders: Option<Vec<Recorder>>,
    players: Option<Vec<Player>>,
    cards: Option<Vec<Card>>,
    default_sink: Option<String>,
    default_source: Option<String>,
}

impl Lists {
    fn forget(&mut self, list: List) {
        match list {
            List::Sinks => self.sinks = None,
            List::Sources => self.sources = None,
            List::Recorders => self.recorders = None,
            List::Players => self.players = None,
            List::Cards => self.cards = None,
            List::DefaultSink => self.default_sink = None,
            List::DefaultSource => self.default_source = None,
        }
    }

    fn forget_all(&mut self) {
        *self = Self::default();
    }

    fn holds(&self, list: List) -> bool {
        match list {
            List::Sinks => self.sinks.is_some(),
            List::Sources => self.sources.is_some(),
            List::Recorders => self.recorders.is_some(),
            List::Players => self.players.is_some(),
            List::Cards => self.cards.is_some(),
            List::DefaultSink => self.default_sink.is_some(),
            List::DefaultSource => self.default_source.is_some(),
        }
    }

    /// Keep `pactl`'s reply for `list`.
    fn take(&mut self, list: List, reply: &[u8]) -> Result<(), serde_json::Error> {
        let text = || String::from_utf8_lossy(reply).trim().to_owned();
        match list {
            List::Sinks => self.sinks = Some(serde_json::from_slice(reply)?),
            List::Sources => self.sources = Some(serde_json::from_slice(reply)?),
            List::Recorders => self.recorders = Some(serde_json::from_slice(reply)?),
            List::Players => self.players = Some(serde_json::from_slice(reply)?),
            List::Cards => self.cards = Some(serde_json::from_slice(reply)?),
            List::DefaultSink => self.default_sink = Some(text()),
            List::DefaultSource => self.default_source = Some(text()),
        }
        Ok(())
    }

    /// The state, once every list is held.
    fn audio(&self) -> Option<Audio> {
        Some(summary(&Listing {
            sinks: self.sinks.as_deref()?,
            sources: self.sources.as_deref()?,
            recorders: self.recorders.as_deref()?,
            players: self.players.as_deref()?,
            cards: self.cards.as_deref()?,
            default_sink: self.default_sink.as_deref()?,
            default_source: self.default_source.as_deref()?,
        }))
    }

    async fn read(&mut self, pactl: &Path) -> Audio {
        for list in List::ALL {
            if self.holds(list) {
                continue;
            }
            let taken = match run_pactl(pactl, list.args()).await {
                Ok(reply) => self.take(list, &reply),
                Err(err) => {
                    debug!(%err, "audio unavailable");
                    self.forget_all();
                    return Audio::default();
                }
            };
            if let Err(err) = taken {
                debug!(%err, "audio unreadable");
                self.forget_all();
                return Audio::default();
            }
        }
        self.audio().unwrap_or_default()
    }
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

/// Set every speaker of the default output, keeping the balance.
async fn set_spread(
    pactl: &Path,
    positions: &[String],
    percent: u8,
    balance: i8,
) -> std::io::Result<()> {
    let values: Vec<String> = spread(positions, percent, balance)
        .iter()
        .map(u32::to_string)
        .collect();
    let mut args = vec!["set-sink-volume", "@DEFAULT_SINK@"];
    args.extend(values.iter().map(String::as_str));
    run_pactl(pactl, &args).await.map(drop)
}

/// `sink_muted` is whether the default output may be muted: setting its
/// volume unmutes it first only then.
async fn run_command(
    pactl: &Path,
    command: &Command,
    held: Option<&Audio>,
    sink_muted: bool,
) -> std::io::Result<()> {
    let positions = held.map_or(&[][..], |a| a.channels.as_slice());
    let balance = held.map_or(0, |a| a.balance);
    match command {
        Command::SetBalance(balance) => {
            if !balances(positions) {
                return Ok(());
            }
            let percent = held.map_or(100, |a| a.volume);
            set_spread(pactl, positions, percent, *balance).await
        }
        Command::SetAlertVolume(percent) => set_alert_volume(*percent).await,
        Command::TestSpeaker(position) => test_speaker(position),
        // Kept by the loop that runs the meter.
        Command::WatchMicLevel(_) => Ok(()),
        // Setting a volume on a muted device should be audible, and keeps
        // the balance.
        Command::SetVolume(percent) if balance != 0 && balances(positions) => {
            if sink_muted {
                run_pactl(pactl, &["set-sink-mute", "@DEFAULT_SINK@", "0"]).await?;
            }
            set_spread(pactl, positions, *percent, balance).await
        }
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
        Command::SetCardProfile { card, profile } => {
            run_pactl(pactl, &["set-card-profile", card, profile])
                .await
                .map(drop)
        }
        Command::SetPort {
            input,
            device,
            port,
        } => {
            let verb = if *input {
                "set-source-port"
            } else {
                "set-sink-port"
            };
            run_pactl(pactl, &[verb, device, port]).await.map(drop)
        }
        Command::UseJack { card, what } => {
            let mut fresh = Lists::default();
            for list in [List::Sinks, List::Sources, List::Cards] {
                let reply = run_pactl(pactl, list.args()).await?;
                fresh.take(list, &reply).map_err(std::io::Error::other)?;
            }
            let (Some(sinks), Some(sources), Some(cards)) =
                (&fresh.sinks, &fresh.sources, &fresh.cards)
            else {
                return Ok(());
            };
            for call in use_jack(cards, sinks, sources, card, *what) {
                let args: Vec<&str> = call.iter().map(String::as_str).collect();
                run_pactl(pactl, &args).await?;
            }
            Ok(())
        }
        Command::SetInput(id) => run_pactl(pactl, &["set-default-source", id])
            .await
            .map(drop),
        // Setting a volume on a muted device should be audible.
        Command::SetVolume(_) => {
            if sink_muted {
                run_pactl(pactl, &["set-sink-mute", "@DEFAULT_SINK@", "0"]).await?;
            }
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

/// Whether the default output may be muted after `command`, from what it
/// was before; anything that may change which output is the default, or
/// that failed, leaves it unknown.
fn muted_after(command: &Command, before: bool, ran: bool) -> bool {
    if !ran {
        return true;
    }
    match command {
        Command::SetMuted(muted) => *muted,
        Command::SetVolume(_) => false,
        Command::SetMicVolume(_)
        | Command::SetMicMuted(_)
        | Command::SetStreamVolume(..)
        | Command::SetStreamMuted(..)
        | Command::SetBalance(_)
        | Command::SetAlertVolume(_)
        | Command::TestSpeaker(_)
        | Command::WatchMicLevel(_)
        | Command::SetInput(_) => before,
        _ => true,
    }
}

/// The running `pactl subscribe`; killed when dropped, so it ends with the
/// task that follows it.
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

/// The lists the next event that matters names; `None` once the
/// subscription ends.
async fn next_event(subscription: &mut Option<Subscription>) -> Option<&'static [List]> {
    let Some(sub) = subscription else {
        return std::future::pending().await;
    };
    loop {
        let line = sub.lines.next_line().await.ok()??;
        let named = List::named_by(&line);
        if !named.is_empty() {
            return Some(named);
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
    let mut state: Option<Audio> = None;
    let mut lists = Lists::default();
    let mut alert_volume = None;
    let mut meter = None;
    let mut metering = false;

    loop {
        tokio::select! {
            () = tokio::time::sleep_until(retry_at.unwrap_or_else(tokio::time::Instant::now)),
                if retry_at.is_some() =>
            {
                retry_at = None;
                match subscribe(&pactl) {
                    Ok(sub) => {
                        subscription = Some(sub);
                        lists.forget_all();
                    }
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
                let Some(named) = event else {
                    // The sound server went away or restarted.
                    warn!(?retry, "pactl subscribe ended; trying again");
                    subscription = None;
                    alert_volume = None;
                    retry_at = Some(tokio::time::Instant::now() + retry);
                    retry = (retry * 2).min(RETRY_MAX);
                    lists.forget_all();
                    continue;
                };
                retry = RETRY_FIRST;
                named.iter().for_each(|list| lists.forget(*list));
                let deadline = tokio::time::Instant::now() + dbus::SETTLE;
                while let Ok(Some(named)) =
                    tokio::time::timeout_at(deadline, next_event(&mut subscription)).await
                {
                    named.iter().for_each(|list| lists.forget(*list));
                }
            }
            reading = next_level(&mut meter) => {
                match reading {
                    Some(level) => sink.event(Event::MicLevel(level)),
                    None => {
                        debug!("the level meter's recording ended");
                        meter = None;
                        sink.event(Event::MicLevel(0));
                    }
                }
                continue;
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                // Unknown until read: then unmuting is not skipped.
                let mut sink_muted = state.as_ref().is_none_or(|a| a.muted);
                for command in drain_latest(command, &mut commands) {
                    match command {
                        Command::WatchMicLevel(on) => metering = on,
                        Command::SetAlertVolume(_) => alert_volume = None,
                        _ => {}
                    }
                    let ran = run_command(&pactl, &command, state.as_ref(), sink_muted).await;
                    sink_muted = muted_after(&command, sink_muted, ran.is_ok());
                    if let Err(err) = ran {
                        warn!(%err, ?command, "audio command failed");
                        sink.event(Event::Failed(Failure::Sound));
                    }
                }
            }
        }
        if metering && meter.is_none() && subscription.is_some() {
            meter = start_meter()
                .inspect_err(|err| warn!(%err, "cannot meter the microphone"))
                .ok();
        } else if !metering {
            meter = None;
        }
        // A command's own change comes back as an event; until then what
        // was read stands.
        let mut next = lists.read(&pactl).await;
        if next.available {
            // Read once, and again after it is set: no event says it changed.
            let alert = match alert_volume {
                Some(percent) => percent,
                None => *alert_volume.insert(read_alert_volume().await),
            };
            next.alert_volume = alert;
        }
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
         "channel_map":"front-left,front-right",
         "volume":{"front-left":{"value":32768},"front-right":{"value":42598}}},
        {"index":55,"name":"headset","description":"","mute":true,"volume":{}}
    ]"#;
    const SOURCES: &str = r#"[
        {"index":60,"name":"speakers.monitor","mute":false,"volume":{}},
        {"index":61,"name":"mic","description":"Mic","mute":true,"volume":{"mono":{"value":65536}}}
    ]"#;

    const PLAYERS: &str = r#"[{"index":7,"properties":{"application.name":"Music"},
        "volume":{"mono":{"value":32768}}},
        {"index":8,"properties":{"media.role":"event"}}]"#;
    const CARDS: &str = r#"[{"name":"bluez_card.AA","active_profile":"a2dp-sink-aac",
        "properties":{"device.description":"Buds","api.bluez5.address":"AA:BB"},
        "profiles":{"off":{"description":"Off","available":true},
        "a2dp-sink-aac":{"description":"High Fidelity Playback (A2DP Sink, codec AAC)","available":true},
        "a2dp-sink-ldac":{"description":"High Fidelity Playback (A2DP Sink, codec LDAC)","available":false}}}]"#;

    fn lists(recorders: &str) -> Lists {
        let mut lists = Lists::default();
        for (list, reply) in [
            (List::Sinks, SINKS),
            (List::Sources, SOURCES),
            (List::Recorders, recorders),
            (List::Players, PLAYERS),
            (List::Cards, CARDS),
            (List::DefaultSink, "speakers\n"),
            (List::DefaultSource, "mic\n"),
        ] {
            lists.take(list, reply.as_bytes()).expect("parse");
        }
        lists
    }

    fn parse(recorders: &str) -> Audio {
        lists(recorders).audio().expect("every list held")
    }

    #[test]
    fn a_list_is_read_again_only_once_forgotten() {
        let mut lists = lists("[]");
        assert!(List::ALL.iter().all(|list| lists.holds(*list)));
        lists.forget(List::Players);
        assert!(!lists.holds(List::Players));
        assert!(lists.holds(List::Sinks), "the rest stay parsed");
        assert_eq!(lists.audio(), None, "not whole until it is read again");
        lists.take(List::Players, b"[]").expect("parse");
        assert!(lists.audio().expect("whole").streams.is_empty());
        assert!(lists.take(List::Sinks, b"not json").is_err());
    }

    #[test]
    fn unmuting_before_a_volume_is_skipped_only_when_known_unmuted() {
        assert!(!muted_after(&Command::SetVolume(40), true, true));
        assert!(muted_after(&Command::SetMuted(true), false, true));
        assert!(!muted_after(&Command::SetMicMuted(true), false, true));
        assert!(
            muted_after(&Command::SetOutput("hdmi".into()), false, true),
            "another output may be muted"
        );
        assert!(
            muted_after(&Command::SetMuted(false), false, false),
            "failed"
        );
    }

    const JACK_CARD: &str = r#"[{"name":"alsa_card.pci","active_profile":"HiFi","profiles":{},
        "ports":{
          "[Out] Speaker":{"type":"Speaker","availability_group":"","availability":"availability unknown"},
          "[Out] Headphones":{"type":"Headphones","availability_group":"Headphone Mic","availability":"available"},
          "[In] Mic1":{"type":"Mic","availability_group":"","availability":"availability unknown"},
          "[In] Headset Mic":{"type":"Headset","availability_group":"Headphone Mic","availability":"available"},
          "[In] Mic2":{"type":"Mic","availability_group":"Headphone Mic","availability":"available"}}}]"#;

    #[test]
    fn a_jack_that_cannot_tell_headphones_from_a_headset_asks() {
        let cards: Vec<Card> = serde_json::from_str(JACK_CARD).unwrap();
        assert_eq!(
            cards[0].jack(),
            Some(ComboJack {
                plugged: true,
                headset: true,
                mic: true
            })
        );
        // Headphones whose group holds no microphone can be told apart.
        let plain = r#"[{"name":"c","ports":{
          "[Out] Headphones":{"type":"Headphones","availability_group":"Headphone","availability":"not available"},
          "[In] Mic1":{"type":"Mic","availability_group":"","availability":"availability unknown"}}}]"#;
        let cards: Vec<Card> = serde_json::from_str(plain).unwrap();
        assert_eq!(cards[0].jack(), None);
    }

    #[test]
    fn using_the_jack_picks_ports_and_defaults_as_gvc_does() {
        let sinks = br#"[{"index":1,"name":"out","properties":{"device.name":"alsa_card.pci"},
            "ports":[{"name":"[Out] Speaker"},{"name":"[Out] Headphones"}],"active_port":"[Out] Speaker"}]"#;
        let sources = br#"[{"index":2,"name":"in","properties":{"device.name":"alsa_card.pci"},
            "ports":[{"name":"[In] Mic1"},{"name":"[In] Headset Mic"},{"name":"[In] Mic2"}],
            "active_port":"[In] Mic1"}]"#;
        let sinks: Vec<Device> = serde_json::from_slice(sinks).unwrap();
        let sources: Vec<Device> = serde_json::from_slice(sources).unwrap();
        let cards: Vec<Card> = serde_json::from_str(JACK_CARD).unwrap();
        let calls = |what| {
            use_jack(&cards, &sinks, &sources, "alsa_card.pci", what)
                .into_iter()
                .map(|c| c.join(" "))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            calls(JackUse::Headset),
            [
                "set-sink-port out [Out] Headphones",
                "set-default-sink out",
                "set-source-port in [In] Headset Mic",
                "set-default-source in",
            ]
        );
        assert_eq!(
            calls(JackUse::Headphones),
            [
                "set-sink-port out [Out] Headphones",
                "set-default-sink out",
                "set-default-source in",
            ]
        );
        assert_eq!(
            calls(JackUse::Microphone),
            [
                "set-default-sink out",
                "set-source-port in [In] Mic2",
                "set-default-source in",
            ]
        );
    }

    #[test]
    fn cards_offer_the_profiles_that_can_be_used() {
        let audio = parse("[]");
        let card = audio.bluetooth_card("aa:bb").expect("the headset's card");
        assert_eq!(card.label, "Buds");
        assert_eq!(card.active, "a2dp-sink-aac");
        let names: Vec<&str> = card.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["a2dp-sink-aac"], "off and unavailable left out");
    }

    #[test]
    fn parses_default_devices_and_skips_monitors() {
        let audio = parse("[]");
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
        let app = |json| parse(json).mic_app;
        let named = r#"[{"source":61,"corked":false,"properties":{"application.name":"Meet"}}]"#;
        assert_eq!(app(named).as_deref(), Some("Meet"));
        assert_eq!(
            app(r#"[{"source":61,"corked":false}]"#).as_deref(),
            Some("Microphone")
        );
        assert_eq!(app(r#"[{"source":61,"corked":true}]"#), None);
        assert_eq!(app(r#"[{"source":60,"corked":false}]"#), None, "monitor");
        let meter = r#"[{"source":61,"corked":false,"properties":{"application.id":"triton.level-meter"}}]"#;
        assert_eq!(app(meter), None, "the shell's own level meter");
    }

    #[test]
    fn balance_is_how_much_quieter_one_side_is() {
        let audio = parse("[]");
        assert_eq!(audio.channels, ["front-left", "front-right"]);
        assert_eq!(audio.balance, 23, "left at 50 %, right at 65 %");
        assert_eq!(balance(&[("front-left", 100), ("front-right", 100)]), 0);
        assert_eq!(balance(&[("front-left", 100), ("front-right", 0)]), -100);
        assert_eq!(balance(&[("mono", 100)]), 0, "nothing to balance");
    }

    #[test]
    fn spreading_keeps_the_loudest_and_quietens_the_other_side() {
        let positions = ["front-left", "front-right", "lfe"].map(str::to_owned);
        let full = 65_536;
        assert_eq!(spread(&positions, 100, 0), [full, full, full]);
        assert_eq!(spread(&positions, 100, 50), [full / 2, full, full]);
        assert_eq!(spread(&positions, 50, -100), [full / 2, 0, full / 2]);
        let levels = spread(&positions[..2], 80, -40);
        assert_eq!(
            balance(&[("front-left", levels[0]), ("front-right", levels[1])]),
            -40,
            "reads back as set"
        );
        assert!(balances(&positions));
        assert!(!balances(&["mono".to_owned()]));
    }

    #[test]
    fn the_alert_volume_is_the_event_role_kept_cubed() {
        let listing = "Found \"route-settings\" metadata 41\nupdate: id:0 \
            key:'restore.stream.Output/Audio.media.role:Notification' \
            value:'{\"mute\":false, \"volume\":0.125000, \"channels\":[\"FL\", \"FR\"], \
            \"volumes\":[0.125000, 0.125000]}' type:'Spa:String:JSON'";
        let entry = alert_entry(listing).expect("entry");
        assert_eq!(alert_percent(entry), Some(50));
        assert_eq!(alert_entry("Found \"route-settings\" metadata 41"), None);

        let written: serde_json::Value =
            serde_json::from_str(&with_alert_volume(Some(entry), 100)).expect("json");
        assert_eq!(written["volume"], 1.0);
        assert_eq!(written["volumes"], serde_json::json!([1.0, 1.0]));
        assert_eq!(written["mute"], false, "the rest is kept");
        let fresh = with_alert_volume(None, 0);
        assert_eq!(alert_percent(&fresh), Some(0));
    }

    #[test]
    fn the_meter_reads_the_peak_in_decibels() {
        let samples = |value: i16| value.to_le_bytes().repeat(4);
        assert_eq!(level(&samples(0)), 0);
        assert_eq!(level(&samples(i16::MAX)), 100);
        assert_eq!(level(&samples(i16::MIN)), 100);
        assert_eq!(level(&samples(328)), 33, "-40 dB");
        assert_eq!(level(&samples(32)), 0, "below -60 dB");
    }

    #[test]
    fn an_event_names_only_what_it_changed() {
        assert_eq!(List::named_by("Event 'change' on sink #54"), [List::Sinks]);
        assert_eq!(
            List::named_by("Event 'new' on source-output #6"),
            [List::Recorders]
        );
        assert_eq!(
            List::named_by("Event 'remove' on source #6"),
            [List::Sources]
        );
        assert_eq!(
            List::named_by("Event 'change' on sink-input #9"),
            [List::Players]
        );
        assert_eq!(
            List::named_by("Event 'change' on server #-1"),
            [List::DefaultSink, List::DefaultSource]
        );
        assert_eq!(List::named_by("Event 'new' on client #627"), []);
    }
}
