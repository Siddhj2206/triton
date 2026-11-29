//! MPRIS players on the session bus.

use std::collections::HashMap;
use zbus::{OwnedObjectPath, OwnedVariant};

use futures_util::StreamExt;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::{Connection, MatchRule, MessageStream, message};

use crate::dbus::{self, Props};
use crate::model::{Command, MediaAction, MediaPlayer, Update};
use crate::runtime::Sink;

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escape = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(byte) = escape {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Only local covers are shown; the shell does not fetch from the network.
fn art_path(url: &str) -> Option<String> {
    url.strip_prefix("file://").map(percent_decode)
}

fn artists(metadata: &Props) -> String {
    metadata
        .get("xesam:artist")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .unwrap_or_default()
        .join(", ")
}

fn player(id: &str, identity: Option<String>, props: &Props) -> MediaPlayer {
    let metadata: Props = props
        .get("Metadata")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| HashMap::<String, OwnedVariant>::try_from(v).ok())
        .unwrap_or_default();
    let short = id.strip_prefix(PREFIX).unwrap_or(id);
    MediaPlayer {
        id: id.to_owned(),
        app: identity.unwrap_or_else(|| short.to_owned()),
        title: dbus::string(&metadata, "xesam:title").unwrap_or_default(),
        artist: artists(&metadata),
        art_path: dbus::string(&metadata, "mpris:artUrl").and_then(|url| art_path(&url)),
        playing: dbus::string(props, "PlaybackStatus").as_deref() == Some("Playing"),
        can_previous: dbus::boolean(props, "CanGoPrevious"),
        can_next: dbus::boolean(props, "CanGoNext"),
        position_us: dbus::int64(props, "Position")
            .and_then(|p| u64::try_from(p).ok())
            .unwrap_or(0),
        length_us: dbus::int64(&metadata, "mpris:length")
            .and_then(|p| u64::try_from(p).ok())
            .unwrap_or(0),
    }
}

async fn read(conn: &Connection, name: &str) -> Option<MediaPlayer> {
    let props = dbus::get_all(conn, name, PATH, PLAYER).await.ok()?;
    let identity = dbus::get_all(conn, name, PATH, ROOT)
        .await
        .ok()
        .and_then(|root| dbus::string(&root, "Identity"));
    // A stopped player with nothing loaded is not worth showing.
    if dbus::string(&props, "PlaybackStatus").as_deref() == Some("Stopped") {
        return None;
    }
    Some(player(name, identity, &props))
}

/// The playing player, else the one last chosen, else any.
async fn choose(
    conn: &Connection,
    names: &[String],
    previous: Option<&str>,
) -> Option<MediaPlayer> {
    let mut players = Vec::new();
    for name in names {
        if let Some(player) = read(conn, name).await {
            players.push(player);
        }
    }
    let index = players
        .iter()
        .position(|p| p.playing && Some(p.id.as_str()) == previous)
        .or_else(|| players.iter().position(|p| p.playing))
        .or_else(|| players.iter().position(|p| Some(p.id.as_str()) == previous))
        .unwrap_or(0);
    (index < players.len()).then(|| players.swap_remove(index))
}

async fn player_names(conn: &Connection) -> Vec<String> {
    let names: Vec<String> = dbus::call(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "ListNames",
        &(),
    )
    .await
    .unwrap_or_default();
    let mut players: Vec<String> = names
        .into_iter()
        .filter(|n| n.starts_with(PREFIX))
        .collect();
    players.sort();
    players
}

async fn streams(conn: &Connection) -> zbus::Result<[MessageStream; 3]> {
    let changed = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .path(PATH)
        .build()?;
    let owners = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg0ns(ROOT)
        .build()?;
    // `Seeked` and property changes share the path rule; this one catches
    // players that put signals elsewhere.
    let seeked = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .interface(PLAYER)
        .build()?;
    Ok([
        MessageStream::for_match_rule(changed, conn, None).await?,
        MessageStream::for_match_rule(owners, conn, None).await?,
        MessageStream::for_match_rule(seeked, conn, None).await?,
    ])
}

async fn run_action(conn: &Connection, id: &str, action: MediaAction) -> zbus::Result<()> {
    let method = match action {
        MediaAction::PlayPause => "PlayPause",
        MediaAction::Next => "Next",
        MediaAction::Previous => "Previous",
    };
    conn.call_method(Some(id), PATH, Some(PLAYER), method, &())
        .await
        .map(drop)
}

/// Seek to an absolute position of the current track.
pub(crate) async fn seek(conn: &Connection, id: &str, position_us: u64) -> zbus::Result<()> {
    let props = dbus::get_all(conn, id, PATH, PLAYER).await?;
    let metadata = props
        .get("Metadata")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| HashMap::<String, OwnedVariant>::try_from(v).ok())
        .unwrap_or_default();
    let Some(track) = dbus::object_path(&metadata, "mpris:trackid") else {
        return Ok(());
    };
    let track = OwnedObjectPath::try_from(track)?;
    conn.call_method(
        Some(id),
        PATH,
        Some(PLAYER),
        "SetPosition",
        &(&track, i64::try_from(position_us).unwrap_or(i64::MAX)),
    )
    .await
    .map(drop)
}

pub(crate) async fn run(conn: Connection, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let mut changes = match streams(&conn).await {
        Ok(streams) => futures_util::stream::select_all(streams),
        Err(err) => {
            warn!(%err, "cannot watch media players");
            return;
        }
    };
    let mut state: Option<MediaPlayer> = None;
    loop {
        let names = player_names(&conn).await;
        let next = choose(&conn, &names, state.as_ref().map(|p| p.id.as_str())).await;
        if next != state {
            state = next;
            sink.update(Update::Media(state.clone()));
        }
        tokio::select! {
            signal = changes.next() => {
                if signal.is_none() {
                    return;
                }
            }
            command = commands.recv() => {
                let result = match command {
                    None => return,
                    Some(Command::Media(id, action)) => run_action(&conn, &id, action).await,
                    Some(Command::SeekMedia(id, position)) => seek(&conn, &id, position).await,
                    Some(_) => Ok(()),
                };
                if let Err(err) = result {
                    debug!(%err, "media command failed");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_art_is_used_and_it_is_decoded() {
        assert_eq!(
            art_path("file:///tmp/My%20Cover%C3%A9.png").as_deref(),
            Some("/tmp/My Coveré.png")
        );
        assert_eq!(art_path("https://example.com/a.png"), None);
        assert_eq!(percent_decode("100%"), "100%");
    }
}
