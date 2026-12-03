//! Removable drives (`UDisks2`): saying when one is plugged in, mounting it,
//! unlocking it first when it is encrypted, and ejecting it, naming what
//! still has files open on it when it is busy (GNOME's
//! `shellMountOperation.js`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use futures_util::StreamExt as _;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::{Connection, MatchRule, MessageStream, message};
use zbus::{OwnedObjectPath, Variant};

use crate::dbus;
use crate::model::{Asker, AuthRequest, Command, PromptId, PromptKind, Update};
use crate::model::{Event, Failure};
use crate::runtime::Sink;

const UDISKS: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const ENCRYPTED: &str = "org.freedesktop.UDisks2.Encrypted";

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

/// The unlocked device of an encrypted one; `None` while locked or when
/// `path` is not encrypted.
async fn cleartext(conn: &Connection, path: &str) -> Option<String> {
    let props = dbus::get_all(conn, UDISKS, path, ENCRYPTED).await.ok()?;
    dbus::object_path(&props, "CleartextDevice").filter(|p| p != "/")
}

async fn encrypted(conn: &Connection, path: &str) -> bool {
    dbus::get_all(conn, UDISKS, path, ENCRYPTED).await.is_ok()
}

async fn mount_points(conn: &Connection, path: &str) -> Vec<String> {
    let Ok(props) = dbus::get_all(conn, UDISKS, path, FILESYSTEM).await else {
        return Vec::new();
    };
    props
        .get("MountPoints")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<Vec<u8>>::try_from(v).ok())
        .unwrap_or_default()
        .iter()
        .map(|p| String::from_utf8_lossy(p.strip_suffix(&[0]).unwrap_or(p)).into_owned())
        .collect()
}

/// The programs with a file, or their working directory, under one of
/// `mounts`, by name, read from `proc`.
pub(crate) fn holders(proc: &Path, mounts: &[String]) -> Vec<String> {
    let under = |target: &Path| {
        mounts
            .iter()
            .any(|m| target.starts_with(m) && !m.is_empty())
    };
    let mut names = BTreeSet::new();
    let Ok(entries) = std::fs::read_dir(proc) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let is_pid = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()));
        if !is_pid {
            continue;
        }
        let cwd = std::fs::read_link(dir.join("cwd")).is_ok_and(|t| under(&t));
        let open = cwd
            || std::fs::read_dir(dir.join("fd")).is_ok_and(|fds| {
                fds.flatten()
                    .any(|fd| std::fs::read_link(fd.path()).is_ok_and(|t| under(&t)))
            });
        if open && let Ok(comm) = std::fs::read_to_string(dir.join("comm")) {
            let name = comm.trim();
            if !name.is_empty() {
                names.insert(name.to_owned());
            }
        }
    }
    names.into_iter().collect()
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

/// What stopped an eject.
enum Stuck {
    /// Files are open on it.
    Busy(Vec<String>),
    Failed(zbus::Error),
}

impl From<zbus::Error> for Stuck {
    fn from(err: zbus::Error) -> Self {
        Self::Failed(err)
    }
}

fn is_busy(err: &zbus::Error) -> bool {
    let text = err.to_string();
    text.contains("DeviceBusy") || text.contains("target is busy")
}

/// Unmount the filesystem at `fs`, unless something has files open there
/// and `force` is off.
async fn unmount(conn: &Connection, fs: &str, force: bool) -> Result<(), Stuck> {
    let mounts = mount_points(conn, fs).await;
    if mounts.is_empty() {
        return Ok(());
    }
    let mut options = Options::new();
    if force {
        options.insert("force", Variant::from(true));
    }
    let unmounted: zbus::Result<()> =
        dbus::call(conn, UDISKS, fs, FILESYSTEM, "Unmount", &(options,)).await;
    match unmounted {
        Ok(()) => Ok(()),
        Err(err) if is_busy(&err) => {
            let apps = tokio::task::spawn_blocking(move || holders(Path::new("/proc"), &mounts))
                .await
                .unwrap_or_default();
            Err(Stuck::Busy(apps))
        }
        Err(err) => Err(Stuck::Failed(err)),
    }
}

async fn eject(conn: &Connection, path: &str, force: bool) -> Result<(), Stuck> {
    if encrypted(conn, path).await {
        if let Some(clear) = cleartext(conn, path).await {
            unmount(conn, &clear, force).await?;
            let _: () =
                dbus::call(conn, UDISKS, path, ENCRYPTED, "Lock", &(Options::new(),)).await?;
        }
    } else {
        unmount(conn, path, force).await?;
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
    Ok(dbus::call(conn, UDISKS, &drive, DRIVE, method, &(Options::new(),)).await?)
}

/// The passphrase an encrypted drive is waiting for.
struct Asking {
    serial: u64,
    path: String,
    request: AuthRequest,
}

fn ask(serial: u64, label: &str) -> AuthRequest {
    AuthRequest {
        id: PromptId {
            asker: Asker::Drive,
            serial,
        },
        kind: PromptKind::Password,
        action_id: String::new(),
        title: None,
        message: format!("Enter the passphrase to unlock {label}."),
        user: String::new(),
        prompt: "Passphrase".to_owned(),
        echo: false,
        info: None,
        error: None,
        failures: 0,
        busy: false,
    }
}

async fn take_out(conn: &Connection, path: String, force: bool, sink: &Sink) {
    match eject(conn, &path, force).await {
        Ok(()) => {}
        Err(Stuck::Busy(apps)) => sink.event(Event::DriveBusy { path, apps }),
        Err(Stuck::Failed(err)) => {
            warn!(%err, "cannot eject");
            sink.event(Event::Failed(Failure::Drive));
        }
    }
}

async fn open(conn: &Connection, fs: &str, sink: &Sink) {
    match mount(conn, fs).await {
        Ok(at) => sink.event(Event::DriveMounted(at)),
        Err(err) => {
            warn!(%err, "cannot mount");
            sink.event(Event::Failed(Failure::Drive));
        }
    }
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
    let mut asking: Option<Asking> = None;
    let mut serial = 0;
    loop {
        tokio::select! {
            Some(Ok(signal)) = added.next() => {
                type Interfaces = HashMap<String, dbus::Props>;
                let body = signal.body().deserialize::<(OwnedObjectPath, Interfaces)>();
                let Ok((path, interfaces)) = body else { continue };
                if !interfaces.contains_key(FILESYSTEM) && !interfaces.contains_key(ENCRYPTED) {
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
                let gone = interfaces.iter().any(|i| i == FILESYSTEM || i == ENCRYPTED);
                if gone && told.remove(path.as_str()) {
                    sink.event(Event::DriveRemoved(path.as_str().to_owned()));
                }
            }
            command = commands.recv() => {
                match command {
                    None => return,
                    Some(Command::OpenDrive(path)) => {
                        let locked = encrypted(&conn, &path).await;
                        let target = if locked { cleartext(&conn, &path).await } else { Some(path.clone()) };
                        match target {
                            Some(fs) => open(&conn, &fs, &sink).await,
                            None => {
                                serial += 1;
                                let label = removable(&conn, &path)
                                    .await
                                    .unwrap_or_else(|| "the drive".to_owned());
                                let request = ask(serial, &label);
                                sink.update(Update::DriveAuth(Some(request.clone())));
                                asking = Some(Asking { serial, path, request });
                            }
                        }
                    }
                    Some(Command::AuthRespond(id, answer)) => {
                        let Some(held) = asking.as_mut().filter(|a| a.serial == id.serial) else {
                            continue;
                        };
                        held.request.busy = true;
                        sink.update(Update::DriveAuth(Some(held.request.clone())));
                        let unlocked: zbus::Result<OwnedObjectPath> = dbus::call(
                            &conn,
                            UDISKS,
                            &held.path,
                            ENCRYPTED,
                            "Unlock",
                            &(answer.expose(), Options::new()),
                        )
                        .await;
                        match unlocked {
                            Ok(clear) => {
                                asking = None;
                                sink.update(Update::DriveAuth(None));
                                open(&conn, clear.as_str(), &sink).await;
                            }
                            Err(err) => {
                                debug!(%err, "not unlocked");
                                held.request.busy = false;
                                held.request.failures += 1;
                                held.request.error =
                                    Some("Wrong passphrase. Try again.".to_owned());
                                sink.update(Update::DriveAuth(Some(held.request.clone())));
                            }
                        }
                    }
                    Some(Command::AuthCancel(id)) => {
                        if asking.as_ref().is_some_and(|a| a.serial == id.serial) {
                            asking = None;
                            sink.update(Update::DriveAuth(None));
                        }
                    }
                    Some(Command::EjectDrive(path)) => take_out(&conn, path, false, &sink).await,
                    Some(Command::ForceEjectDrive(path)) => {
                        take_out(&conn, path, true, &sink).await;
                    }
                    Some(other) => debug!(?other, "not a drive command"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_holds_a_drive_is_named_once_each() {
        let proc = tempfile::tempdir().expect("tempdir");
        let drive = tempfile::tempdir().expect("tempdir");
        let elsewhere = tempfile::tempdir().expect("tempdir");
        let file = drive.path().join("photo.jpg");
        std::fs::write(&file, b"").expect("file");
        let pid = |n: &str, comm: &str, cwd: &Path, fds: &[&Path]| {
            let dir = proc.path().join(n);
            std::fs::create_dir_all(dir.join("fd")).expect("fd");
            std::fs::write(dir.join("comm"), format!("{comm}\n")).expect("comm");
            std::os::unix::fs::symlink(cwd, dir.join("cwd")).expect("cwd");
            for (i, fd) in fds.iter().enumerate() {
                std::os::unix::fs::symlink(fd, dir.join("fd").join(i.to_string())).expect("fd");
            }
        };
        pid("10", "nautilus", drive.path(), &[]);
        pid("11", "eog", elsewhere.path(), &[&file]);
        pid("12", "eog", elsewhere.path(), &[&file]);
        pid("13", "bash", elsewhere.path(), &[elsewhere.path()]);
        std::fs::create_dir(proc.path().join("self")).expect("not a pid");
        let mounts = [drive.path().display().to_string()];
        assert_eq!(holders(proc.path(), &mounts), ["eog", "nautilus"]);
    }
}
