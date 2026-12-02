//! What the shell tells systemd: that it is up, and that its loop still runs.

use std::os::unix::net::UnixDatagram;
use std::time::{Duration, Instant};

use triton::{BackendMode, TimerTag, TritonShell};
use triton_engine::{AppCommand, ShellApp as _};

fn said(socket: &UnixDatagram) -> String {
    let mut buffer = [0; 32];
    let length = socket.recv(&mut buffer).expect("receive");
    String::from_utf8_lossy(&buffer[..length]).into_owned()
}

#[test]
fn the_shell_says_it_is_up_then_feeds_the_watchdog() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("notify");
    let systemd = UnixDatagram::bind(&path).expect("bind");
    let mut shell = TritonShell::new(BackendMode::Fake);
    shell.set_notify_socket(path.into_os_string());
    let every = Duration::from_secs(15);
    shell.set_watchdog(every);

    let feed = AppCommand::ScheduleTimer {
        tag: TimerTag::Watchdog,
        delay: every,
    };
    let started = shell.on_start(Instant::now());
    assert!(started.contains(&feed));
    assert_eq!(said(&systemd), "READY=1");
    assert_eq!(said(&systemd), "WATCHDOG=1");

    let fed = shell.on_timer(TimerTag::Watchdog, Instant::now());
    assert_eq!(fed, [feed]);
    assert_eq!(said(&systemd), "WATCHDOG=1");
}
