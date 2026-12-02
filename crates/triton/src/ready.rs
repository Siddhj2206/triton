//! Telling systemd the shell is up, for `Type=notify` in `triton.service`,
//! and that it still answers, for `WatchdogSec=`.

use std::ffi::OsStr;
use std::io;
use std::os::linux::net::SocketAddrExt as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::time::Duration;

/// The shell is up.
pub const READY: &[u8] = b"READY=1";
/// The main loop still runs.
pub const WATCHDOG: &[u8] = b"WATCHDOG=1";

/// Send `state` to the socket `$NOTIFY_SOCKET` names: a path, or an
/// abstract name behind `@`.
///
/// # Errors
/// When the socket cannot be written to.
pub fn notify(address: &OsStr, state: &[u8]) -> io::Result<()> {
    let socket = UnixDatagram::unbound()?;
    match address.as_bytes().strip_prefix(b"@") {
        Some(name) => socket.send_to_addr(state, &SocketAddr::from_abstract_name(name)?),
        None => socket.send_to(state, address),
    }
    .map(drop)
}

/// How often to say the loop still runs: half of what systemd waits
/// (`$WATCHDOG_USEC`), when the watchdog is meant for this process
/// (`$WATCHDOG_PID`, when set, names it).
pub fn watchdog_every(usec: Option<&OsStr>, pid: Option<&OsStr>, own: u32) -> Option<Duration> {
    let number = |value: &OsStr| value.to_str()?.parse::<u64>().ok();
    if pid.is_some_and(|pid| number(pid) != Some(u64::from(own))) {
        return None;
    }
    let usec = number(usec?).filter(|&usec| usec > 0)?;
    Some(Duration::from_micros(usec / 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_ready_to_a_path_and_to_an_abstract_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("notify");
        let by_path = UnixDatagram::bind(&path).expect("bind");
        let name = format!("triton-ready-{}", std::process::id());
        let abstract_address = SocketAddr::from_abstract_name(&name).expect("name");
        let by_name = UnixDatagram::bind_addr(&abstract_address).expect("bind");

        notify(path.as_os_str(), READY).expect("path");
        notify(OsStr::new(&format!("@{name}")), READY).expect("abstract");

        for socket in [by_path, by_name] {
            let mut said = [0; 16];
            let length = socket.recv(&mut said).expect("receive");
            assert_eq!(&said[..length], b"READY=1");
        }
    }

    #[test]
    fn the_watchdog_is_fed_twice_as_often_as_systemd_waits() {
        let os = OsStr::new;
        let every = watchdog_every(Some(os("30000000")), Some(os("42")), 42);
        assert_eq!(every, Some(Duration::from_secs(15)));
        assert_eq!(watchdog_every(Some(os("30000000")), None, 42), every);
        // Meant for another process, unset, or nonsense: no watchdog.
        assert_eq!(
            watchdog_every(Some(os("30000000")), Some(os("7")), 42),
            None
        );
        assert_eq!(watchdog_every(None, None, 42), None);
        assert_eq!(watchdog_every(Some(os("0")), None, 42), None);
        assert_eq!(watchdog_every(Some(os("soon")), None, 42), None);
    }
}
