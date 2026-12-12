//! `systemd-logind` (session actions, backlight writes) and the backlight in
//! sysfs (reads).

use std::path::{Path, PathBuf};

use futures_util::StreamExt;
use futures_util::stream::{SelectAll, select_all};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::{Connection, MatchRule, Message, MessageStream, OwnedFd, OwnedObjectPath, message};

use crate::dbus;
use crate::model::{
    Command, Inhibitor, RestartInto, RestartTarget, SessionAction, SessionCaps, Update,
};
use crate::model::{Event, Failure};
use crate::runtime::{Shown, Sink, drain_latest};

const SERVICE: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION_PATH: &str = "/org/freedesktop/login1/session/auto";
const SESSION: &str = "org.freedesktop.login1.Session";

/// One `/sys/class/backlight` device.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Backlight {
    name: String,
    dir: PathBuf,
    max: u32,
}

fn read_number(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The panel's backlight. With several interfaces, the one the firmware
/// offers, then the platform's, then a raw one, as gsd-backlight chooses:
/// `acpi_video0` beside `intel_backlight` is often the one that does nothing,
/// and its `type` says so.
fn find_backlight(root: &Path) -> Option<Backlight> {
    let rank = |dir: &Path| match std::fs::read_to_string(dir.join("type")).as_deref() {
        Ok("firmware\n" | "firmware") => 0,
        Ok("platform\n" | "platform") => 1,
        Ok("raw\n" | "raw") => 2,
        _ => 3,
    };
    let mut found: Vec<(u8, Backlight)> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            let max = read_number(&dir.join("max_brightness")).filter(|m| *m > 0)?;
            let light = Backlight {
                name: entry.file_name().to_str()?.to_owned(),
                dir,
                max,
            };
            Some((rank(&light.dir), light))
        })
        .collect();
    found.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.name.cmp(&y.name)));
    found.into_iter().next().map(|(_, light)| light)
}

/// Wakes when the backlight changes, by anyone: the kernel notifies
/// `actual_brightness` on every write and on hotkey changes.
struct BacklightWatch {
    fd: AsyncFd<std::fs::File>,
}

impl BacklightWatch {
    /// `None` where the file cannot be watched.
    fn open(light: &Backlight) -> Option<Self> {
        let file = std::fs::File::open(light.dir.join("actual_brightness")).ok()?;
        #[expect(
            deprecated,
            reason = "the replacement is unsafe; the concern is an inner value that swaps its descriptor, which a File cannot"
        )]
        let fd = AsyncFd::with_interest(file, Interest::PRIORITY)
            .inspect_err(|err| debug!(%err, "cannot follow the backlight"))
            .ok()?;
        let watch = Self { fd };
        watch.rearm();
        Some(watch)
    }

    /// The kernel signals again only once the file has been read.
    fn rearm(&self) {
        let mut buf = [0_u8; 16];
        let _ = std::os::unix::fs::FileExt::read_at(self.fd.get_ref(), &mut buf, 0);
    }

    /// Never resolves without a watch.
    async fn changed(watch: &Option<Self>) {
        let Some(watch) = watch else {
            return std::future::pending().await;
        };
        match watch.fd.ready(Interest::PRIORITY).await {
            Ok(mut ready) => {
                ready.clear_ready();
                watch.rearm();
            }
            Err(_) => std::future::pending().await,
        }
    }
}

impl Backlight {
    fn percent(&self) -> Option<u8> {
        let raw = read_number(&self.dir.join("brightness"))?;
        Some(((u64::from(raw) * 100 + u64::from(self.max) / 2) / u64::from(self.max)) as u8)
    }

    /// Raw value for `percent`. Never zero: a black panel is a lockout.
    fn raw(&self, percent: u8) -> u32 {
        let raw = u64::from(self.max) * u64::from(percent.min(100)) / 100;
        u32::try_from(raw).unwrap_or(self.max).max(1)
    }
}

async fn can(conn: &Connection, method: &str) -> bool {
    let answer: zbus::Result<String> = dbus::call(conn, SERVICE, PATH, MANAGER, method, &()).await;
    // `inhibited` and friends are temporary: the action exists, so offer it.
    // Only "never possible here" hides it.
    answer.is_ok_and(|a| a != "no" && a != "na")
}

async fn capabilities(conn: &Connection, lock: bool) -> SessionCaps {
    SessionCaps {
        lock,
        suspend: can(conn, "CanSuspend").await,
        // Ending the session is the compositor's job; the shell decides.
        log_out: true,
        restart: can(conn, "CanReboot").await,
        power_off: can(conn, "CanPowerOff").await,
    }
}

/// One row of `ListInhibitors`: what, who, why, mode, uid and pid.
type InhibitorRow = (String, String, String, String, u32, u32);

/// What would make shutting down or restarting fail, and what keeps the
/// machine from sleeping or idling.
async fn inhibitors(conn: &Connection) -> (Vec<Inhibitor>, Vec<Inhibitor>) {
    let rows: zbus::Result<Vec<InhibitorRow>> =
        dbus::call(conn, SERVICE, PATH, MANAGER, "ListInhibitors", &()).await;
    group_inhibitors(&rows.unwrap_or_default())
}

fn group_inhibitors(rows: &[InhibitorRow]) -> (Vec<Inhibitor>, Vec<Inhibitor>) {
    let holding = |kinds: &[&str]| -> Vec<Inhibitor> {
        let mut list: Vec<Inhibitor> = rows
            .iter()
            .filter(|(what, _, _, mode, _, _)| {
                mode == "block" && what.split(':').any(|w| kinds.contains(&w))
            })
            .map(|(_, who, why, ..)| Inhibitor {
                who: who.clone(),
                why: why.clone(),
            })
            .collect();
        list.sort_unstable_by(|a, b| a.who.cmp(&b.who).then_with(|| a.why.cmp(&b.why)));
        list.dedup();
        list
    };
    (holding(&["shutdown"]), holding(&["sleep", "idle"]))
}

/// One row of `ListSessions`: id, uid, user, seat and path.
type SessionRow = (String, u32, String, String, OwnedObjectPath);

/// Other people signed in here, as GNOME's end-session dialog lists them:
/// user sessions other than this one that are not on their way out.
async fn others(conn: &Connection) -> Vec<String> {
    let rows: zbus::Result<Vec<SessionRow>> =
        dbus::call(conn, SERVICE, PATH, MANAGER, "ListSessions", &()).await;
    let own = match std::env::var("XDG_SESSION_ID") {
        Ok(id) => Some(id),
        Err(_) => dbus::get_all(conn, SERVICE, SESSION_PATH, SESSION)
            .await
            .ok()
            .and_then(|props| dbus::string(&props, "Id")),
    };
    let mut names = Vec::new();
    let queries = rows
        .unwrap_or_default()
        .into_iter()
        .filter(|row| Some(&row.0) != own.as_ref())
        .map(|(_, _, user, _, path)| async move {
            (
                user,
                dbus::get_all(conn, SERVICE, path.as_str(), SESSION).await,
            )
        });
    for (user, result) in futures_util::future::join_all(queries).await {
        let Ok(props) = result else {
            continue;
        };
        let class = dbus::string(&props, "Class");
        let state = dbus::string(&props, "State");
        if class.as_deref() != Some("user") || state.as_deref() == Some("closing") {
            continue;
        }
        let name = if dbus::boolean(&props, "Remote") {
            format!("{user} (remote)")
        } else {
            user
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Firmware setup when the firmware offers it, the boot loader's entries
/// logind knows, then the firmware's own boot entries (dux-shell's
/// `BootEntryService`), leaving out the system running now.
async fn restart_targets(conn: &Connection) -> Vec<RestartTarget> {
    let mut targets = Vec::new();
    if can(conn, "CanRebootToFirmwareSetup").await {
        targets.push(RestartTarget {
            label: "Firmware setup".to_owned(),
            into: RestartInto::Firmware,
        });
    }
    let entries: Vec<String> = dbus::get_all(conn, SERVICE, PATH, MANAGER)
        .await
        .ok()
        .and_then(|props| props.get("BootLoaderEntries").cloned())
        .and_then(|value| Vec::<String>::try_from(value).ok())
        .unwrap_or_default();
    targets.extend(entries.into_iter().map(|id| RestartTarget {
        label: id.trim_end_matches(".conf").to_owned(),
        into: RestartInto::Loader(id),
    }));
    if Path::new("/sys/firmware/efi").is_dir() {
        let listing = tokio::process::Command::new("efibootmgr")
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .env("LC_ALL", "C")
            .output()
            .await;
        if let Ok(out) = listing
            && out.status.success()
        {
            targets.extend(efi_entries(&String::from_utf8_lossy(&out.stdout)));
        }
    }
    targets
}

/// `efibootmgr`'s entries other than the running one and its namesakes
/// (a second loader for the same system), labels made unique by number.
fn efi_entries(listing: &str) -> Vec<RestartTarget> {
    let mut current = None;
    let mut entries = Vec::new();
    for line in listing.lines() {
        if let Some(id) = line.strip_prefix("BootCurrent:") {
            current = Some(id.trim().to_uppercase());
            continue;
        }
        let Some(rest) = line.strip_prefix("Boot") else {
            continue;
        };
        let (id, label) = rest.split_at(rest.len().min(4));
        if id.len() != 4 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        // efibootmgr 18 and later put the device path after a tab.
        let label = label.trim_start_matches('*').trim_start();
        let label = label.split('\t').next().unwrap_or_default().trim();
        // Firmware names its own entries "UEFI:Removable Device" and the like.
        let label = label
            .strip_prefix("UEFI:")
            .or_else(|| label.strip_prefix("UEFI "))
            .unwrap_or(label)
            .trim();
        if !label.is_empty() {
            entries.push((id.to_uppercase(), label.to_owned()));
        }
    }
    let running = entries
        .iter()
        .find(|(id, _)| Some(id) == current.as_ref())
        .map(|(_, label)| label.clone());
    let kept: Vec<_> = entries
        .into_iter()
        .filter(|(id, label)| Some(id) != current.as_ref() && Some(label) != running.as_ref())
        .collect();
    kept.iter()
        .map(|(id, label)| {
            let twin = kept.iter().filter(|(_, other)| other == label).count() > 1;
            RestartTarget {
                label: if twin {
                    format!("{label} ({id})")
                } else {
                    label.clone()
                },
                into: RestartInto::Efi(id.clone()),
            }
        })
        .collect()
}

/// Point the next boot elsewhere, then restart.
async fn restart_into(conn: &Connection, into: &RestartInto) -> zbus::Result<()> {
    match into {
        RestartInto::Firmware => conn
            .call_method(
                Some(SERVICE),
                PATH,
                Some(MANAGER),
                "SetRebootToFirmwareSetup",
                &(true,),
            )
            .await
            .map(drop)?,
        RestartInto::Loader(id) => conn
            .call_method(
                Some(SERVICE),
                PATH,
                Some(MANAGER),
                "SetRebootToBootLoaderEntry",
                &(id.as_str(),),
            )
            .await
            .map(drop)?,
        RestartInto::Efi(id) => {
            // Root's to change; polkit asks for a password.
            let status = tokio::process::Command::new("pkexec")
                .kill_on_drop(true)
                .stdin(std::process::Stdio::null())
                .env("LC_ALL", "C")
                .args(["efibootmgr", "--bootnext", id])
                .status()
                .await;
            if !status.is_ok_and(|s| s.success()) {
                return Err(zbus::Error::Failure("BootNext was not set".to_owned()));
            }
        }
    }
    session_action(conn, SessionAction::Restart).await
}

async fn session_action(conn: &Connection, action: SessionAction) -> zbus::Result<()> {
    let manager = |method: &'static str| async move {
        // `true`: let polkit ask for a password when it needs one.
        conn.call_method(Some(SERVICE), PATH, Some(MANAGER), method, &(true,))
            .await
            .map(drop)
    };
    match action {
        SessionAction::Suspend => manager("Suspend").await,
        SessionAction::Restart => manager("Reboot").await,
        SessionAction::PowerOff => manager("PowerOff").await,
        SessionAction::Lock => conn
            .call_method(Some(SERVICE), SESSION_PATH, Some(SESSION), "Lock", &())
            .await
            .map(drop),
        SessionAction::LogOut => Ok(()),
    }
}

pub(crate) async fn run(
    conn: Connection,
    backlight_root: PathBuf,
    has_locker: bool,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let backlight = find_backlight(&backlight_root);
    let follow = backlight.as_ref().and_then(BacklightWatch::open);
    let mut brightness = Shown::new(sink.clone(), Update::Brightness);
    brightness.show(backlight.as_ref().and_then(Backlight::percent));
    sink.update(Update::Session(capabilities(&conn, has_locker).await));

    // Without a locker, logind's requests are somebody else's to answer.
    let mut locking = if has_locker {
        Locking::watch(&conn, &sink)
            .await
            .inspect_err(|err| warn!(%err, "cannot follow logind's lock requests"))
            .ok()
    } else {
        None
    };

    // Each lasts as long as it is held.
    let mut _held: Vec<OwnedFd> = Vec::new();
    loop {
        tokio::select! {
            first = commands.recv() => {
                let Some(first) = first else { return };
                for command in drain_latest(first, &mut commands) {
                    match (command, &mut locking) {
                        (Command::Locked(locked), Some(locking)) => {
                            locking.locked(&conn, locked).await;
                        }
                        (Command::ReleaseSleep, Some(locking)) => locking.delay = None,
                        (Command::HoldKeys { power, lid }, _) => {
                            _held = hold(&conn, power, lid).await;
                        }
                        (command, _) => {
                            handle(&conn, backlight.as_ref(), &mut brightness, command, &sink).await;
                        }
                    }
                }
            }
            signal = Locking::next(&mut locking) => match (signal, &mut locking) {
                (Some(signal), Some(locking)) => locking.signal(&conn, &signal, &sink).await,
                _ => locking = None,
            },
            // Hotkeys, firmware and other tools move it too.
            () = BacklightWatch::changed(&follow) => {
                brightness.show(backlight.as_ref().and_then(Backlight::percent));
            }
        }
    }
}

/// Block logind's own answer to the power key and the lid.
async fn hold(conn: &Connection, power: bool, lid: bool) -> Vec<OwnedFd> {
    let wanted = [(power, "handle-power-key"), (lid, "handle-lid-switch")];
    let mut held = Vec::new();
    for (_, what) in wanted.into_iter().filter(|(on, _)| *on) {
        let body = (what, "Triton", "As set in Settings", "block");
        let fd: zbus::Result<OwnedFd> =
            dbus::call(conn, SERVICE, PATH, MANAGER, "Inhibit", &body).await;
        match fd {
            Ok(fd) => held.push(fd),
            Err(err) => warn!(%err, what, "cannot hold"),
        }
    }
    held
}

/// logind's side of locking: its requests, and the delay it grants before
/// sleeping so the screen can be locked first.
struct Locking {
    signals: SelectAll<MessageStream>,
    path: String,
    /// Held while logind should wait for us before sleeping.
    delay: Option<OwnedFd>,
    sleeping: bool,
}

/// The object signals of this session come from; `auto` is only an alias.
async fn session_path(conn: &Connection) -> String {
    let id = dbus::get_all(conn, SERVICE, SESSION_PATH, SESSION)
        .await
        .ok()
        .and_then(|props| dbus::string(&props, "Id"));
    let Some(id) = id else {
        return SESSION_PATH.to_owned();
    };
    let path: zbus::Result<OwnedObjectPath> =
        dbus::call(conn, SERVICE, PATH, MANAGER, "GetSession", &(id,)).await;
    path.map_or_else(|_| SESSION_PATH.to_owned(), |p| p.as_str().to_owned())
}

/// Only say when the machine goes to sleep and wakes: for the lock screen,
/// which runs beside the shell and answers nothing.
pub(crate) async fn follow_sleep(conn: Connection, sink: Sink) {
    let mut signals = match signals_from(&conn, PATH, MANAGER, "PrepareForSleep").await {
        Ok(signals) => signals,
        Err(err) => {
            warn!(%err, "cannot follow sleep");
            return;
        }
    };
    while let Some(item) = signals.next().await {
        let Ok(signal) = item else {
            continue;
        };
        if let Ok(sleeping) = signal.body().deserialize::<bool>() {
            sink.event(if sleeping {
                Event::SleepPending
            } else {
                Event::Woke
            });
        }
    }
}

async fn signals_from(
    conn: &Connection,
    path: &str,
    interface: &'static str,
    member: &'static str,
) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender(SERVICE)
        .path(path)
        .interface(interface)
        .member(member)
        .build()?;
    MessageStream::for_match_rule(rule, conn, None).await
}

async fn sleep_delay(conn: &Connection) -> Option<OwnedFd> {
    let body = ("sleep", "Triton", "Lock the screen first", "delay");
    dbus::call(conn, SERVICE, PATH, MANAGER, "Inhibit", &body)
        .await
        .inspect_err(|err| warn!(%err, "cannot delay sleep"))
        .ok()
}

impl Locking {
    async fn watch(conn: &Connection, sink: &Sink) -> zbus::Result<Self> {
        let path = session_path(conn).await;
        // Listen first: a lock asked for between the read below and the
        // subscription would otherwise be lost.
        let signals = select_all([
            signals_from(conn, &path, SESSION, "Lock").await?,
            signals_from(conn, PATH, MANAGER, "PrepareForSleep").await?,
        ]);
        // A shell that starts into a locked session (it, or the lock screen,
        // died) puts the lock screen back.
        let locked = dbus::get_all(conn, SERVICE, &path, SESSION)
            .await
            .is_ok_and(|props| dbus::boolean(&props, "LockedHint"));
        if locked {
            sink.event(Event::LockRequested);
        }
        Ok(Self {
            signals,
            path,
            delay: sleep_delay(conn).await,
            sleeping: false,
        })
    }

    /// Never resolves when there is nothing to watch.
    async fn next(locking: &mut Option<Self>) -> Option<Message> {
        let Some(locking) = locking else {
            return std::future::pending().await;
        };
        loop {
            match locking.signals.next().await? {
                Ok(signal) => return Some(signal),
                Err(err) => debug!(%err, "ignoring malformed logind signal"),
            }
        }
    }

    async fn signal(&mut self, conn: &Connection, signal: &Message, sink: &Sink) {
        let header = signal.header();
        match header.member().map(zbus::names::MemberName::as_str) {
            Some("Lock") => sink.event(Event::LockRequested),
            Some("PrepareForSleep") => {
                let Ok(sleeping) = signal.body().deserialize::<bool>() else {
                    return;
                };
                self.sleeping = sleeping;
                if sleeping {
                    sink.event(Event::SleepPending);
                } else {
                    sink.event(Event::Woke);
                    if self.delay.is_none() {
                        self.delay = sleep_delay(conn).await;
                    }
                }
            }
            _ => {}
        }
    }

    async fn locked(&mut self, conn: &Connection, locked: bool) {
        // Other programs read this to know the screen is locked.
        let hint = conn
            .call_method(
                Some(SERVICE),
                self.path.as_str(),
                Some(SESSION),
                "SetLockedHint",
                &(locked,),
            )
            .await;
        if let Err(err) = hint {
            debug!(%err, "setting the locked hint failed");
        }
        if locked && self.sleeping {
            self.delay = None;
        }
    }
}

async fn handle(
    conn: &Connection,
    backlight: Option<&Backlight>,
    brightness: &mut Shown<Option<u8>>,
    command: Command,
    sink: &Sink,
) {
    match command {
        Command::SetBrightness(percent) => {
            let Some(light) = backlight else { return };
            let result = conn
                .call_method(
                    Some(SERVICE),
                    SESSION_PATH,
                    Some(SESSION),
                    "SetBrightness",
                    &("backlight", light.name.as_str(), light.raw(percent)),
                )
                .await;
            match result {
                Ok(_) => brightness.show(Some(percent.min(100))),
                Err(err) => {
                    warn!(%err, "setting brightness failed");
                    sink.event(Event::Failed(Failure::Brightness));
                }
            }
        }
        // Hardware or other tools may have moved the backlight.
        Command::Refresh => {
            brightness.show(backlight.and_then(Backlight::percent));
            let (blockers, awake) = inhibitors(conn).await;
            sink.update(Update::Blockers(blockers));
            sink.update(Update::KeptAwake(awake));
            sink.update(Update::Others(others(conn).await));
        }
        Command::ReadRestartTargets => {
            sink.update(Update::RestartTargets(restart_targets(conn).await));
        }
        // Each may wait on a password, while locking and sleep go on.
        Command::RestartInto(into) => {
            let (conn, sink) = (conn.clone(), sink.clone());
            tokio::spawn(async move {
                if let Err(err) = restart_into(&conn, &into).await {
                    warn!(%err, ?into, "restarting elsewhere failed");
                    sink.event(Event::Failed(Failure::Session(SessionAction::Restart)));
                }
            });
        }
        Command::Session(SessionAction::LogOut) => sink.event(Event::LogOut),
        Command::Session(action) => {
            let (conn, sink) = (conn.clone(), sink.clone());
            tokio::spawn(async move {
                if let Err(err) = session_action(&conn, action).await {
                    warn!(%err, ?action, "session action failed");
                    sink.event(Event::Failed(Failure::Session(action)));
                }
            });
        }
        other => debug!(?other, "not a session command"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inhibitors_merge_nonadjacent_duplicates_per_group() {
        let row = |what: &str, why: &str| {
            (
                what.to_owned(),
                "app".into(),
                why.to_owned(),
                "block".into(),
                1,
                2,
            )
        };
        let (shutdown, awake) = group_inhibitors(&[
            row("shutdown:sleep", "saving"),
            row("shutdown", "printing"),
            row("shutdown:idle", "saving"),
        ]);
        assert_eq!(shutdown.len(), 2);
        assert_eq!(awake.len(), 1);
        assert_eq!(awake[0].why, "saving");
    }

    fn backlight(root: &Path, name: &str, raw: u32, max: u32) {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).expect("temp dir");
        std::fs::write(dir.join("brightness"), format!("{raw}\n")).expect("write");
        std::fs::write(dir.join("max_brightness"), format!("{max}\n")).expect("write");
    }

    #[test]
    fn reads_percent_and_never_writes_zero() {
        let tmp = tempfile::tempdir().expect("tempdir");
        backlight(tmp.path(), "amdgpu_bl1", 128, 255);
        let light = find_backlight(tmp.path()).expect("backlight");
        assert_eq!(light.name, "amdgpu_bl1");
        assert_eq!(light.percent(), Some(50));
        assert_eq!(light.raw(0), 1);
        assert_eq!(light.raw(100), 255);
        assert_eq!(light.raw(200), 255);
    }

    #[test]
    fn efi_entries_leave_out_the_running_system() {
        let listing = "BootCurrent: 0000\nTimeout: 1 seconds\nBootOrder: 0000,0001,0002\n\
            Boot0000* Fedora\tHD(1,GPT)/\\EFI\\FEDORA\\SHIMX64.EFI\n\
            Boot0001* Fedora\tHD(1,GPT)/\\EFI\\FEDORA\\SHIM.EFI\n\
            Boot0002* Windows Boot Manager\tHD(2,GPT)\n\
            Boot0003  USB\tBBS(130,,0x0)\n\
            Boot0004* USB\tBBS(131,,0x0)\n\
            Boot0005* UEFI:CD/DVD Drive\tBBS(129,,0x0)\n\
            Boot0006* UEFI Removable Device\tBBS(130,,0x0)\n";
        let labels: Vec<(String, RestartInto)> = efi_entries(listing)
            .into_iter()
            .map(|t| (t.label, t.into))
            .collect();
        assert_eq!(
            labels,
            [
                (
                    "Windows Boot Manager".to_owned(),
                    RestartInto::Efi("0002".to_owned())
                ),
                ("USB (0003)".to_owned(), RestartInto::Efi("0003".to_owned())),
                ("USB (0004)".to_owned(), RestartInto::Efi("0004".to_owned())),
                (
                    "CD/DVD Drive".to_owned(),
                    RestartInto::Efi("0005".to_owned())
                ),
                (
                    "Removable Device".to_owned(),
                    RestartInto::Efi("0006".to_owned())
                ),
            ]
        );
    }

    #[test]
    fn the_firmware_backlight_is_chosen_over_a_raw_one() {
        let tmp = tempfile::tempdir().expect("tempdir");
        backlight(tmp.path(), "acpi_video0", 5, 10);
        backlight(tmp.path(), "amdgpu_bl1", 128, 255);
        std::fs::write(tmp.path().join("acpi_video0/type"), "raw\n").expect("write");
        std::fs::write(tmp.path().join("amdgpu_bl1/type"), "firmware\n").expect("write");
        let light = find_backlight(tmp.path()).expect("backlight");
        assert_eq!(light.name, "amdgpu_bl1");
    }

    #[test]
    fn missing_backlight_is_none() {
        let tmp = tempfile::tempdir().expect("tempdir");
        assert_eq!(find_backlight(tmp.path()), None);
        assert_eq!(find_backlight(&tmp.path().join("absent")), None);
    }
}
