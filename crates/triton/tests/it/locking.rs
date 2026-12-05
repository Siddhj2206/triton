//! The shell starting the lock screen, with a script standing in for it.

use std::time::{Duration, Instant};

use triton::prefs::SuspendAfter;
use triton::{BackendMode, ShellEvent, ShellMessage, TimerTag, TritonShell};
use triton::{
    session::locker::LockState, session::locker::LockerCommand, session::locker::LockerEvent,
};
use triton::{settings::Privacy, settings::SettingsMsg};
use triton_engine::ShellApp as _;
use triton_engine::{EventReceiver, event_channel};
use triton_services::{Command, Event, Idle, Notification, SessionAction};

const WAIT: Duration = Duration::from_secs(10);

/// A simulated shell whose lock screen is `script`.
fn shell(script: &str) -> (TritonShell, EventReceiver<ShellEvent>) {
    let mut shell = TritonShell::new(BackendMode::RealServices);
    shell.simulate_services();
    let (events, received) = event_channel();
    shell.set_event_sender(events);
    shell.set_locker(LockerCommand {
        program: "/bin/sh".into(),
        args: vec!["-c".to_owned(), script.to_owned()],
    });
    (shell, received)
}

fn deliver(shell: &mut TritonShell, event: ShellEvent) {
    let _ = shell.handle_event(event, Instant::now());
}

fn service(shell: &mut TritonShell, event: Event) {
    deliver(shell, ShellEvent::Service(event));
}

/// Hand the shell what the locker reports until `done`, returning the reports.
fn pump(
    shell: &mut TritonShell,
    received: &EventReceiver<ShellEvent>,
    done: impl Fn(&[LockerEvent]) -> bool,
) -> Vec<LockerEvent> {
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    while !done(&seen) {
        assert!(Instant::now() < deadline, "timed out: {seen:?}");
        match received.try_recv() {
            Some(event) => {
                if let ShellEvent::Locker(report) = &event {
                    seen.push(*report);
                }
                deliver(shell, event);
            }
            None => std::thread::yield_now(),
        }
    }
    seen
}

/// Hand the shell what comes until `file` holds `wanted` (`None`: is gone):
/// the shell writes it on a thread of its own.
fn written(
    shell: &mut TritonShell,
    received: &EventReceiver<ShellEvent>,
    file: &std::path::Path,
    wanted: Option<&str>,
) {
    let deadline = Instant::now() + WAIT;
    while std::fs::read_to_string(file).ok().as_deref() != wanted {
        assert!(Instant::now() < deadline, "{file:?} never held {wanted:?}");
        match received.try_recv() {
            Some(event) => deliver(shell, event),
            None => std::thread::yield_now(),
        }
    }
}

fn ended(seen: &[LockerEvent]) -> usize {
    seen.iter()
        .filter(|e| matches!(e, LockerEvent::Exited(_)))
        .count()
}

fn told(shell: &TritonShell) -> Vec<bool> {
    shell
        .sent_commands()
        .iter()
        .filter_map(|c| match c {
            Command::Locked(locked) => Some(*locked),
            _ => None,
        })
        .collect()
}

#[test]
fn logind_asking_runs_the_locker_until_it_unlocks() {
    let (mut shell, received) = shell("echo locked");
    let _ = shell.on_outputs_changed(
        &[triton_engine::OutputInfo::new(
            "eDP-1".to_owned(),
            (1920, 1080),
        )],
        Instant::now(),
    );
    service(&mut shell, Event::LockRequested);
    assert_eq!(shell.lock_state(), LockState::Locking);
    assert!(
        shell
            .surfaces()
            .iter()
            .any(|(id, _)| id.role == triton::state::SurfaceRole::Lock),
        "lock veil covers outputs while locking"
    );

    let seen = pump(&mut shell, &received, |s| ended(s) == 1);
    assert_eq!(seen, [LockerEvent::Locked, LockerEvent::Exited(Some(0))]);
    assert_eq!(shell.lock_state(), LockState::Unlocked);
    assert!(
        shell
            .surfaces()
            .iter()
            .all(|(id, _)| id.role != triton::state::SurfaceRole::Lock),
        "lock veil drops on unlock"
    );
    assert_eq!(told(&shell), [true, false]);
}

#[test]
fn a_locker_that_keeps_dying_is_tried_again_after_a_pause() {
    let (mut shell, received) = shell("echo locked; exit 1");
    service(&mut shell, Event::LockRequested);
    let seen = pump(&mut shell, &received, |s| ended(s) == 4);
    assert_eq!(seen.len(), 8);
    // Still locked as far as the shell goes, with nothing on the screen.
    assert_eq!(shell.lock_state(), LockState::Orphaned);
    assert!(told(&shell).iter().all(|&locked| locked));
    service(&mut shell, Event::LockRequested);
    assert_eq!(shell.lock_state(), LockState::Orphaned);

    // The pause is over: another goes.
    let _ = shell.on_timer(TimerTag::LockerRetry, Instant::now());
    assert_eq!(shell.lock_state(), LockState::Locking);
    pump(&mut shell, &received, |s| ended(s) == 1);
    assert_eq!(shell.lock_state(), LockState::Orphaned);
}

/// A process the test controls, standing in for a lock screen started before
/// the shell was: it ends when its input closes.
fn earlier_locker() -> std::process::Child {
    let child = std::process::Command::new("/bin/sh")
        .args(["-c", "read line; true", "lock"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("spawn");
    // `spawn` can return while the new program's arguments are still being
    // set up: wait until they show.
    let deadline = Instant::now() + WAIT;
    let cmdline = format!("/proc/{}/cmdline", child.id());
    while !std::fs::read(&cmdline).is_ok_and(|args| args.ends_with(b"lock\0")) {
        assert!(Instant::now() < deadline, "the stand-in did not start");
        std::thread::yield_now();
    }
    child
}

#[test]
fn a_restarted_shell_watches_the_lock_screen_that_holds_the_session() {
    let dir = tempfile::tempdir().expect("tempdir");
    let claim = triton::session::locker::pid_file(dir.path());
    let notes = dir.path().join("notes");
    let (mut shell, received) = shell("echo locked; sleep 2");
    shell.set_lock_notes(notes.clone());
    let mut earlier = earlier_locker();
    std::fs::write(&claim, earlier.id().to_string()).expect("claim");

    shell.resume_lock(claim.clone());
    assert_eq!(shell.lock_state(), LockState::Locked);
    assert_eq!(told(&shell), [true]);
    // The lock screen is told what waits, not cleared.
    let note = Notification {
        id: 1,
        app_name: "Mail".to_owned(),
        ..Notification::default()
    };
    service(&mut shell, Event::Notified(Box::new(note)));
    written(&mut shell, &received, &notes, Some("1\tMail\n"));
    // Asked again (logind's hint, on start), nothing new is started.
    service(&mut shell, Event::LockRequested);

    // It unlocks: takes its claim back and ends.
    std::fs::remove_file(&claim).expect("unclaim");
    drop(earlier.stdin.take());
    earlier.wait().expect("wait");
    let seen = pump(&mut shell, &received, |s| ended(s) == 1);
    assert_eq!(seen, [LockerEvent::Exited(Some(0))]);
    assert_eq!(shell.lock_state(), LockState::Unlocked);
    assert_eq!(told(&shell), [true, false]);
    written(&mut shell, &received, &notes, None);
}

#[test]
fn a_lock_screen_that_crashed_before_or_after_the_restart_is_put_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let claim = triton::session::locker::pid_file(dir.path());

    // It crashes while watched: its claim stays, and the shell starts one.
    let (mut shell, received) = shell("echo locked; sleep 2");
    let mut earlier = earlier_locker();
    std::fs::write(&claim, earlier.id().to_string()).expect("claim");
    shell.resume_lock(claim.clone());
    drop(earlier.stdin.take());
    earlier.wait().expect("wait");
    let seen = pump(&mut shell, &received, |s| s.contains(&LockerEvent::Locked));
    assert_eq!(seen, [LockerEvent::Exited(None), LockerEvent::Locked]);
    assert_eq!(shell.lock_state(), LockState::Locked);

    // It was gone before the shell started: a stale claim.
    let (mut fresh, _received) = self::shell("echo locked; sleep 2");
    assert_eq!(fresh.lock_state(), LockState::Unlocked);
    fresh.resume_lock(claim);
    assert_eq!(fresh.lock_state(), LockState::Locking);
}

#[test]
fn sleep_and_idleness_lock_first() {
    // Stays locked for as long as the test's shell is alive.
    let (mut shell, received) = shell("echo locked; sleep 2");
    service(&mut shell, Event::SleepPending);
    pump(&mut shell, &received, |s| s.contains(&LockerEvent::Locked));
    assert_eq!(told(&shell), [true]);

    // Already locked: nothing new starts, and logind hears at once.
    service(&mut shell, Event::SleepPending);
    service(&mut shell, Event::Idle(Idle::Waited(5)));
    assert_eq!(shell.lock_state(), LockState::Locked);
    assert_eq!(told(&shell), [true, true]);
}

#[test]
fn choosing_lock_starts_it_instead_of_asking_a_service() {
    let (mut shell, received) = shell("exit 3");
    let _ = shell.handle_event(
        ShellEvent::Ipc {
            command: triton::IpcCommand::Lock,
            reply: std::sync::mpsc::channel().0,
        },
        Instant::now(),
    );
    assert!(
        !shell
            .sent_commands()
            .contains(&Command::Session(SessionAction::Lock))
    );
    // Turned down by the compositor: not tried again.
    let seen = pump(&mut shell, &received, |s| ended(s) == 1);
    assert_eq!(seen, [LockerEvent::Exited(Some(3))]);
    assert_eq!(shell.lock_state(), LockState::Unlocked);
}

#[test]
fn a_long_idle_suspends_only_when_set_to() {
    let (mut shell, _received) = shell("exit 0");
    let suspends = |shell: &TritonShell| {
        shell
            .sent_commands()
            .iter()
            .filter(|c| **c == Command::Session(SessionAction::Suspend))
            .count()
    };
    // The simulated machine runs on its battery: fifteen minutes by default.
    service(&mut shell, Event::Idle(Idle::Waited(30)));
    assert_eq!(suspends(&shell), 0);
    service(&mut shell, Event::Idle(Idle::Waited(15)));
    assert_eq!(suspends(&shell), 1);

    let chosen = SuspendAfter {
        battery: 30,
        mains: 0,
    };
    let choose = ShellMessage::Settings(SettingsMsg::SuspendAfter(chosen));
    let id = triton::SurfaceId {
        role: triton::state::SurfaceRole::Settings,
        output: triton::state::OutputKey(0),
    };
    let _ = shell.update(id, choose, Instant::now());
    service(&mut shell, Event::Idle(Idle::Waited(15)));
    assert_eq!(suspends(&shell), 1);
    service(&mut shell, Event::Idle(Idle::Waited(30)));
    assert_eq!(suspends(&shell), 2);
}

fn choose(shell: &mut TritonShell, msg: SettingsMsg) {
    let id = triton::SurfaceId {
        role: triton::state::SurfaceRole::Settings,
        output: triton::state::OutputKey(0),
    };
    let _ = shell.update(id, ShellMessage::Settings(msg), Instant::now());
}

#[test]
fn locking_by_itself_follows_the_privacy_settings() {
    let (mut shell, _received) = shell("sleep 2");
    choose(&mut shell, SettingsMsg::Privacy(Privacy::AutoLock(false)));
    choose(
        &mut shell,
        SettingsMsg::Privacy(Privacy::LockOnSuspend(false)),
    );

    service(&mut shell, Event::Idle(Idle::Waited(5)));
    service(&mut shell, Event::SleepPending);
    assert_eq!(shell.lock_state(), LockState::Unlocked);
    assert!(shell.sent_commands().contains(&Command::ReleaseSleep));

    // With a delay, the screen going off does not lock yet.
    choose(&mut shell, SettingsMsg::Privacy(Privacy::AutoLock(true)));
    choose(&mut shell, SettingsMsg::Privacy(Privacy::LockDelay(60)));
    service(&mut shell, Event::Idle(Idle::Waited(5)));
    assert_eq!(shell.lock_state(), LockState::Unlocked);
}

#[test]
fn a_silenced_application_is_dropped_and_the_lock_screen_gets_counts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let notes = dir.path().join("notes");
    let (mut shell, received) = shell("echo locked; sleep 2");
    shell.set_lock_notes(notes.clone());
    let notify = |shell: &mut TritonShell, id: u32, app: &str| {
        let note = Notification {
            id,
            app_name: app.to_owned(),
            summary: "secret".to_owned(),
            ..Notification::default()
        };
        service(shell, Event::Notified(Box::new(note)));
    };
    notify(&mut shell, 1, "Mail");
    notify(&mut shell, 2, "Chat");
    choose(
        &mut shell,
        SettingsMsg::NoticeApp(triton::notice_apps::NoticeApp {
            name: "Chat".to_owned(),
            enabled: false,
            banners: true,
            history: true,
            urgency: None,
        }),
    );
    notify(&mut shell, 3, "Chat");
    notify(&mut shell, 4, "Mail");
    assert!(
        shell
            .sent_commands()
            .iter()
            .any(|c| matches!(c, Command::CloseNotification(3, _)))
    );
    assert!(!notes.exists(), "nothing is told while unlocked");

    service(&mut shell, Event::LockRequested);
    pump(&mut shell, &received, |s| s.contains(&LockerEvent::Locked));
    // Turned off, Chat's waiting note went with it.
    written(&mut shell, &received, &notes, Some("2\tMail\n"));
}

#[test]
fn the_screen_goes_off_sooner_once_locked() {
    let (mut shell, received) = shell("echo locked; sleep 2");
    let after = SuspendAfter {
        battery: 1,
        mains: 1,
    };
    choose(&mut shell, SettingsMsg::LockedOff(after));

    // Unlocked, a minute idle is nothing.
    service(&mut shell, Event::Idle(Idle::Waited(1)));
    assert!(shell.sent_actions().is_empty());

    service(&mut shell, Event::LockRequested);
    pump(&mut shell, &received, |s| s.contains(&LockerEvent::Locked));
    service(&mut shell, Event::Idle(Idle::Active));
    service(&mut shell, Event::Idle(Idle::Waited(1)));
    assert_eq!(
        shell.sent_actions(),
        [triton::testing::NiriAction::PowerOffMonitors]
    );
}

#[test]
fn a_dead_lock_screen_that_cannot_be_put_back_keeps_the_session_locked_and_retries() {
    let dir = tempfile::tempdir().expect("tempdir");
    let claim = triton::session::locker::pid_file(dir.path());
    let mut earlier = earlier_locker();
    std::fs::write(&claim, earlier.id().to_string()).expect("claim");
    drop(earlier.stdin.take());
    earlier.wait().expect("wait");

    // Nothing to report through yet, so the lock screen cannot be started.
    let mut shell = TritonShell::new(BackendMode::RealServices);
    shell.simulate_services();
    shell.set_locker(LockerCommand {
        program: "/bin/true".into(),
        args: Vec::new(),
    });
    shell.resume_lock(claim);
    assert_eq!(shell.lock_state(), LockState::Orphaned, "never let go");
    let start = shell.on_start(Instant::now());
    assert!(
        start.iter().any(|c| matches!(
            c,
            triton_engine::AppCommand::ScheduleTimer {
                tag: TimerTag::LockerRetry,
                ..
            }
        )),
        "the retry reaches the loop: {start:?}"
    );
}
