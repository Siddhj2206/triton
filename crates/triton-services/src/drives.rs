//! Removable drives (`UDisks2`): saying when one is plugged in, and mounting
//! and ejecting it.

use std::collections::{HashMap, HashSet};

use futures_util::StreamExt as _;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::{Connection, MatchRule, MessageStream, message};
use zbus::{OwnedObjectPath, Variant};

use crate::dbus;
use crate::model::Command;
use crate::runtime::{Event, Failure, Sink};

const UDISKS: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";

type Options = HashMap<&'static str, Variant<'static>>;

/// The name to show for a filesystem on a drive that can be taken out.
async fn removable(conn: &Connection, path: &str) -> Option<String> {
    let block = dbus::get_all(conn, UDISKS, path, BLOCK).await.ok()?;
    if dbus::boolean(&block, "HintIgnore") {
        return None;
    }
    let drive = dbus::object_path(&block, "Drive")?;
    let drive = dbus::get_all(conn, UDISKS, &drive, DRIVE).await.ok()?;
    if !(dbus::boolean(&drive, "Removable") || dbus::boolean(&drive, "MediaRemovable")) {
        return None;
    }
    let label = dbus::string(&block, "IdLabel").filter(|l| !l.is_empty());
    label
        .or_else(|| dbus::string(&drive, "Model").filter(|m| !m.is_empty()))
        .or_else(|| Some("Removable drive".to_owned()))
}

async fn mount(conn: &Connection, path: &str) -> zbus::Result<String> {
    let mounted: zbus::Result<String> =
        dbus::call(conn, UDISKS, path, FILESYSTEM, "Mount", &(Options::new(),)).await;
    match mounted {
        Ok(at) => Ok(at),
        // Something else got there first.
        Err(err) => {
            let props = dbus::get_all(conn, UDISKS, path, FILESYSTEM).await?;
            let points = props
                .get("MountPoints")
                .and_then(|v| v.try_clone().ok())
                .and_then(|v| Vec::<Vec<u8>>::try_from(v).ok())
                .unwrap_or_default();
            let first = points
                .first()
                .map(|p| String::from_utf8_lossy(p.strip_suffix(&[0]).unwrap_or(p)).into_owned());
            first.ok_or(err)
        }
    }
}

async fn eject(conn: &Connection, path: &str) -> zbus::Result<()> {
    let unmounted: zbus::Result<()> = dbus::call(
        conn,
        UDISKS,
        path,
        FILESYSTEM,
        "Unmount",
        &(Options::new(),),
    )
    .await;
    if let Err(err) = unmounted {
        debug!(%err, "was not mounted, or is busy");
    }
    let block = dbus::get_all(conn, UDISKS, path, BLOCK).await?;
    let Some(drive) = dbus::object_path(&block, "Drive") else {
        return Ok(());
    };
    let props = dbus::get_all(conn, UDISKS, &drive, DRIVE).await?;
    let method = if dbus::boolean(&props, "Ejectable") {
        "Eject"
    } else {
        "PowerOff"
    };
    dbus::call(conn, UDISKS, &drive, DRIVE, method, &(Options::new(),)).await
}

async fn signals(conn: &Connection, member: &'static str) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender(UDISKS)
        .path(ROOT)
        .member(member)
        .build()?;
    MessageStream::for_match_rule(rule, conn, None).await
}

pub(crate) async fn run(conn: Connection, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let streams = async {
        Ok::<_, zbus::Error>((
            signals(&conn, "InterfacesAdded").await?,
            signals(&conn, "InterfacesRemoved").await?,
        ))
    };
    let (mut added, mut removed) = match streams.await {
        Ok(streams) => streams,
        Err(err) => {
            warn!(%err, "cannot watch drives");
            return;
        }
    };
    // Told about, so that taking it out can be told too.
    let mut told = HashSet::new();
    loop {
        tokio::select! {
            Some(Ok(signal)) = added.next() => {
                type Interfaces = HashMap<String, dbus::Props>;
                let body = signal.body().deserialize::<(OwnedObjectPath, Interfaces)>();
                let Ok((path, interfaces)) = body else { continue };
                if !interfaces.contains_key(FILESYSTEM) {
                    continue;
                }
                if let Some(label) = removable(&conn, path.as_str()).await {
                    told.insert(path.as_str().to_owned());
                    sink.event(Event::DriveAdded { path: path.as_str().to_owned(), label });
                }
            }
            Some(Ok(signal)) = removed.next() => {
                let body = signal.body().deserialize::<(OwnedObjectPath, Vec<String>)>();
                let Ok((path, interfaces)) = body else { continue };
                let gone = interfaces.iter().any(|i| i == FILESYSTEM);
                if gone && told.remove(path.as_str()) {
                    sink.event(Event::DriveRemoved(path.as_str().to_owned()));
                }
            }
            command = commands.recv() => {
                match command {
                    None => return,
                    Some(Command::OpenDrive(path)) => match mount(&conn, &path).await {
                        Ok(at) => sink.event(Event::DriveMounted(at)),
                        Err(err) => {
                            warn!(%err, "cannot mount");
                            sink.event(Event::Failed(Failure::Drive));
                        }
                    },
                    Some(Command::EjectDrive(path)) => {
                        if let Err(err) = eject(&conn, &path).await {
                            warn!(%err, "cannot eject");
                            sink.event(Event::Failed(Failure::Drive));
                        }
                    }
                    Some(other) => debug!(?other, "not a drive command"),
                }
            }
        }
    }
}
