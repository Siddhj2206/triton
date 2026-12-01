//! `systemd-logind` (session actions, backlight writes) and the backlight in
//! sysfs (reads).

use std::path::{Path, PathBuf};

use futures_util::StreamExt;
use futures_util::stream::{SelectAll, select_all};
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::{Connection, MatchRule, Message, MessageStream, OwnedFd, OwnedObjectPath, message};

use crate::dbus;
use crate::model::{Command, Inhibitor, SessionAction, SessionCaps, Update};
use crate::runtime::{Event, Failure, Sink, drain_latest};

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

fn find_backlight(root: &Path) -> Option<Backlight> {
    let mut entries: Vec<_> = std::fs::read_dir(root).ok()?.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    entries.into_iter().find_map(|entry| {
        let dir = entry.path();
        let max = read_number(&dir.join("max_brightness")).filter(|m| *m > 0)?;
        Some(Backlight {
            name: entry.file_name().to_str()?.to_owned(),
            dir,
            max,
        })
    })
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
    let rows = rows.unwrap_or_default();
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
        list.dedup();
        list
    };
    (holding(&["shutdown"]), holding(&["sleep", "idle"]))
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
    sink.update(Update::Brightness(
        backlight.as_ref().and_then(Backlight::percent),
    ));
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
                        (command, _) => handle(&conn, backlight.as_ref(), command, &sink).await,
                    }
                }
            }
            signal = Locking::next(&mut locking) => match (signal, &mut locking) {
                (Some(signal), Some(locking)) => locking.signal(&conn, &signal, &sink).await,
                _ => locking = None,
            },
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
    while let Some(Ok(signal)) = signals.next().await {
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
        match locking {
            Some(locking) => locking.signals.next().await?.ok(),
            None => std::future::pending().await,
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

async fn handle(conn: &Connection, backlight: Option<&Backlight>, command: Command, sink: &Sink) {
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
                Ok(_) => sink.update(Update::Brightness(Some(percent.min(100)))),
                Err(err) => {
                    warn!(%err, "setting brightness failed");
                    sink.event(Event::Failed(Failure::Brightness));
                }
            }
        }
        // Hardware or other tools may have moved the backlight.
        Command::Refresh => {
            sink.update(Update::Brightness(backlight.and_then(Backlight::percent)));
            let (blockers, awake) = inhibitors(conn).await;
            sink.update(Update::Blockers(blockers));
            sink.update(Update::KeptAwake(awake));
        }
        Command::Session(SessionAction::LogOut) => sink.event(Event::LogOut),
        Command::Session(action) => {
            if let Err(err) = session_action(conn, action).await {
                warn!(%err, ?action, "session action failed");
                sink.event(Event::Failed(Failure::Session(action)));
            }
        }
        other => debug!(?other, "not a session command"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn missing_backlight_is_none() {
        let tmp = tempfile::tempdir().expect("tempdir");
        assert_eq!(find_backlight(tmp.path()), None);
        assert_eq!(find_backlight(&tmp.path().join("absent")), None);
    }
}
