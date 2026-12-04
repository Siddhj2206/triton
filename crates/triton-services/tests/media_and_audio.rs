//! MPRIS against a fake player, and audio against a fake `pactl`.

// Fake D-Bus objects take `self` and unwrap by design.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

mod common;

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};

use common::{Bus, eventually};
use triton_services::{Command, Event, Failure, MediaAction};
use zbus::connection::Builder;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedObjectPath, Variant, interface};

type Log = Arc<Mutex<Vec<String>>>;
const NAME: &str = "org.mpris.MediaPlayer2.fake";

struct Root;

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property)]
    fn identity(&self) -> String {
        "Fake Player".into()
    }
}

struct Player {
    playing: bool,
    log: Log,
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    #[zbus(property)]
    fn playback_status(&self) -> String {
        if self.playing { "Playing" } else { "Paused" }.into()
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, Variant<'_>> {
        let track = OwnedObjectPath::try_from("/track/1").unwrap();
        HashMap::from([
            ("mpris:trackid".into(), Variant::from(track.into_inner())),
            ("xesam:title".into(), Variant::from("Song")),
            ("xesam:artist".into(), Variant::from(vec!["A", "B"])),
            ("mpris:length".into(), Variant::from(200_000_000_i64)),
            (
                "mpris:artUrl".into(),
                Variant::from("file:///tmp/a%20b.png"),
            ),
        ])
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        1_000_000
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        false
    }

    async fn play_pause(&mut self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        self.playing = !self.playing;
        self.log.lock().unwrap().push("playpause".into());
        self.playback_status_changed(&emitter).await.unwrap();
    }

    fn set_position(&self, track: OwnedObjectPath, position: i64) {
        self.log
            .lock()
            .unwrap()
            .push(format!("seek {track} {position}"));
    }
}

async fn fake(address: &str, log: Log) -> zbus::Result<Connection> {
    let conn = Builder::address(address).build().await?;
    let server = conn.object_server();
    server.at("/org/mpris/MediaPlayer2", Root).await?;
    server
        .at("/org/mpris/MediaPlayer2", Player { playing: true, log })
        .await?;
    conn.request_name(NAME).await?;
    Ok(conn)
}

#[test]
fn a_player_appears_is_controlled_and_leaves() {
    let Some(bus) = Bus::start() else { return };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let log: Log = Arc::default();
    let (services, mut seen) = common::start(bus.config());
    // Appears after the services are already watching.
    seen.until("start", |s| s.session.log_out);
    let player = runtime
        .block_on(fake(&bus.address, log.clone()))
        .expect("fake player");
    seen.until("the player", |s| !s.media.is_empty());
    let media = seen.state.media[0].clone();
    assert_eq!(media.app, "Fake Player");
    assert_eq!(
        (media.title.as_str(), media.artist.as_str()),
        ("Song", "A, B")
    );
    assert_eq!(media.art_path.as_deref(), Some("/tmp/a b.png"));
    assert!(media.playing && media.can_next && !media.can_previous);
    assert_eq!(media.length_us, 200_000_000);

    services.send(Command::Media(media.id.clone(), MediaAction::PlayPause));
    seen.until("paused", |s| s.media.first().is_some_and(|m| !m.playing));

    services.send(Command::SeekMedia(media.id.clone(), 42_000_000));
    eventually("seek", || {
        log.lock()
            .unwrap()
            .iter()
            .any(|e| e == "seek /track/1 42000000")
    });

    drop(player);
    seen.until("the player to leave", |s| s.media.is_empty());
    // A click that reached nobody says so.
    services.send(Command::Media(media.id, MediaAction::PlayPause));
    seen.until_event("the failure", |e| *e == Event::Failed(Failure::Media));
}

/// A `pactl` that serves fixtures, records writes and streams `events`.
fn fake_pactl(dir: &std::path::Path) -> std::path::PathBuf {
    let script = dir.join("pactl");
    let body = r#"#!/bin/sh
d=$(dirname "$0")
case "$*" in
  subscribe) rm "$d/server-restarts" 2>/dev/null && exit 1
             exec tail -n +1 -F "$d/events" ;;
  "-f json list sinks") echo sinks >> "$d/reads"; cat "$d/sinks" ;;
  "-f json list sources") echo '[{"index":2,"name":"mic","mute":false,"volume":{}}]' ;;
  "-f json list source-outputs") echo '[]' ;;
  "-f json list sink-inputs") echo players >> "$d/reads"; echo '[]' ;;
  "-f json list cards") echo '[]' ;;
  get-default-sink) echo speakers ;;
  get-default-source) echo mic ;;
  *) echo "$*" >> "$d/writes" ;;
esac
"#;
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

fn sinks(percent: u32) -> String {
    format!(
        r#"[{{"index":1,"name":"speakers","description":"Speakers","mute":false,
            "volume":{{"mono":{{"value":{}}}}}}}]"#,
        65536 * percent / 100
    )
}

#[test]
fn audio_follows_events_and_writes_commands() {
    let Some(bus) = Bus::start() else { return };
    let dir = bus.dir.path();
    std::fs::write(dir.join("sinks"), sinks(40)).unwrap();
    std::fs::write(dir.join("events"), "").unwrap();
    let mut config = bus.config();
    config.pactl = fake_pactl(dir);
    let (services, mut seen) = common::start(config);

    seen.until("volume", |s| s.audio.volume == 40);
    assert_eq!(seen.state.audio.default_output().unwrap().label, "Speakers");

    // A stream starting reads the streams, not the outputs.
    let reads = |what: &str| {
        std::fs::read_to_string(dir.join("reads"))
            .unwrap_or_default()
            .lines()
            .filter(|l| *l == what)
            .count()
    };
    let (outputs, streams) = (reads("sinks"), reads("players"));
    std::fs::write(dir.join("events"), "Event 'new' on sink-input #3\n").unwrap();
    eventually("the streams read", || reads("players") > streams);

    std::fs::write(dir.join("sinks"), sinks(70)).unwrap();
    std::fs::write(dir.join("events"), "Event 'change' on sink #1\n").unwrap();
    seen.until("the event", |s| s.audio.volume == 70);
    assert_eq!(
        reads("sinks"),
        outputs + 1,
        "outputs read only for their own event"
    );

    services.send(Command::SetVolume(55));
    services.send(Command::SetMuted(true));
    services.send(Command::SetOutput("headset".into()));
    let writes = || std::fs::read_to_string(dir.join("writes")).unwrap_or_default();
    eventually("writes", || writes().contains("set-default-sink headset"));
    let writes = writes();
    assert!(
        writes.contains("set-sink-volume @DEFAULT_SINK@ 55%"),
        "{writes}"
    );
    assert!(
        writes.contains("set-sink-mute @DEFAULT_SINK@ 1"),
        "{writes}"
    );
}

#[test]
fn audio_comes_back_after_the_sound_server_restarts() {
    let Some(bus) = Bus::start() else { return };
    let dir = bus.dir.path();
    std::fs::write(dir.join("sinks"), sinks(40)).unwrap();
    std::fs::write(dir.join("events"), "").unwrap();
    // The first subscription ends at once.
    std::fs::write(dir.join("server-restarts"), "").unwrap();
    let mut config = bus.config();
    config.pactl = fake_pactl(dir);
    let (_services, mut seen) = common::start(config);
    seen.until("volume", |s| s.audio.volume == 40);
    eventually("the first subscription", || {
        !dir.join("server-restarts").exists()
    });

    std::fs::write(dir.join("sinks"), sinks(70)).unwrap();
    std::fs::write(dir.join("events"), "Event 'change' on sink #1\n").unwrap();
    seen.until("the new subscription", |s| s.audio.volume == 70);
}
