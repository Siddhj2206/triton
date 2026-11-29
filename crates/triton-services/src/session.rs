//! `systemd-logind` (session actions, backlight writes) and the backlight in
//! sysfs (reads).

use std::path::{Path, PathBuf};

use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::Connection;

use crate::dbus;
use crate::model::{Command, Inhibitor, SessionAction, SessionCaps, Update};
use crate::runtime::{Event, Sink, drain_latest};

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

/// What would make shutting down or restarting fail.
async fn blockers(conn: &Connection) -> Vec<Inhibitor> {
    let rows: zbus::Result<Vec<InhibitorRow>> =
        dbus::call(conn, SERVICE, PATH, MANAGER, "ListInhibitors", &()).await;
    rows.unwrap_or_default()
        .into_iter()
        .filter(|(what, _, _, mode, _, _)| {
            mode == "block" && what.split(':').any(|w| w == "shutdown")
        })
        .map(|(_, who, why, ..)| Inhibitor { who, why })
        .collect()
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

    while let Some(first) = commands.recv().await {
        for command in drain_latest(first, &mut commands) {
            handle(&conn, backlight.as_ref(), command, &sink).await;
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
                Err(err) => warn!(%err, "setting brightness failed"),
            }
        }
        // Hardware or other tools may have moved the backlight.
        Command::Refresh => {
            sink.update(Update::Brightness(backlight.and_then(Backlight::percent)));
            sink.update(Update::Blockers(blockers(conn).await));
        }
        Command::Session(SessionAction::LogOut) => sink.event(Event::LogOut),
        Command::Session(action) => {
            if let Err(err) = session_action(conn, action).await {
                warn!(%err, ?action, "session action failed");
                sink.event(Event::SessionActionFailed(action));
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
