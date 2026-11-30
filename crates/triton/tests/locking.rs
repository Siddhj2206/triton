//! The shell starting the lock screen, with a script standing in for it.

use std::time::{Duration, Instant};

use triton::locker::{LockState, LockerCommand, LockerEvent};
use triton::prefs::SuspendAfter;
use triton::settings::SettingsMsg;
use triton::{BackendMode, ShellEvent, ShellMessage, TritonShell};
use triton_engine::ShellApp as _;
use triton_engine::{EventReceiver, event_channel};
use triton_services::{Command, Event, Idle, SessionAction};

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
    service(&mut shell, Event::LockRequested);
    assert_eq!(shell.lock_state(), LockState::Locking);

    let seen = pump(&mut shell, &received, |s| ended(s) == 1);
    assert_eq!(seen, [LockerEvent::Locked, LockerEvent::Exited(Some(0))]);
    assert_eq!(shell.lock_state(), LockState::Unlocked);
    assert_eq!(told(&shell), [true, false]);
}

#[test]
fn a_locker_that_keeps_dying_is_given_up_on() {
    let (mut shell, received) = shell("echo locked; exit 1");
    service(&mut shell, Event::LockRequested);
    let seen = pump(&mut shell, &received, |s| ended(s) == 4);
    assert_eq!(shell.lock_state(), LockState::Unlocked);
    assert_eq!(seen.len(), 8);
    // Nothing ever unlocked.
    assert!(told(&shell).iter().all(|&locked| locked));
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
