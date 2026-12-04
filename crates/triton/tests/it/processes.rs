//! The System Monitor window, driven at the `TritonShell` seam.

use std::time::Instant;

use triton::testing::{KeyPress, MonitorMsg, SurfaceRole};
use triton::{BackendMode, IpcCommand, ShellEvent, ShellMessage, TritonShell};
use triton_engine::{Key, ShellApp};
use triton_services::{Command, Signal};

fn open(shell: &mut TritonShell, page: Option<&str>, now: Instant) {
    let (reply, _rx) = std::sync::mpsc::channel();
    let command = IpcCommand::Monitor {
        page: page.map(str::to_owned),
    };
    let _ = shell.handle_event(ShellEvent::Ipc { command, reply }, now);
}

fn send(shell: &mut TritonShell, msg: MonitorMsg, now: Instant) {
    let id = shell
        .surfaces()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| id.role == SurfaceRole::Monitor)
        .expect("window open");
    let _ = shell.update(id, ShellMessage::Monitor(msg), now);
}

fn key(shell: &mut TritonShell, key: Key, ctrl: bool, shift: bool, now: Instant) {
    let press = KeyPress {
        key,
        utf8: None,
        ctrl,
        shift,
    };
    send(shell, MonitorMsg::Key(press), now);
}

#[test]
fn the_list_is_read_while_the_window_is_up_and_the_busiest_can_be_ended() {
    let now = Instant::now();
    let mut shell = TritonShell::new(BackendMode::Fake);
    open(&mut shell, None, now);
    let listed = shell.state().system.processes.clone().expect("watched");
    // Others' are there, but only the user's are shown at first.
    assert!(listed.iter().any(|p| !p.mine));
    // Down picks the busiest; Delete asks it to quit.
    key(&mut shell, Key::Down, false, false, now);
    key(&mut shell, Key::Delete, false, false, now);
    // The list closes up over the ended one: firefox is first, then down.
    key(&mut shell, Key::Down, false, false, now);
    key(&mut shell, Key::Down, false, false, now);
    key(&mut shell, Key::Delete, false, true, now);
    key(&mut shell, Key::Char('w'), true, false, now);
    assert!(shell.state().system_monitor.is_none());
    let sent: Vec<Command> = shell
        .sent_commands()
        .iter()
        .filter(|c| !matches!(c, Command::InspectProcess(_)))
        .cloned()
        .collect();
    assert_eq!(
        sent,
        [
            Command::WatchProcesses(true),
            Command::SignalProcess {
                pid: 3120,
                signal: Signal::Term,
                tree: false
            },
            Command::SignalProcess {
                pid: 2291,
                signal: Signal::Kill,
                tree: false
            },
            Command::WatchProcesses(false),
        ]
    );
    assert!(shell.state().system.processes.is_none());
}

#[test]
fn a_picked_process_is_read_at_length_and_can_be_paused_or_reniced() {
    let now = Instant::now();
    let mut shell = TritonShell::new(BackendMode::Fake);
    open(&mut shell, Some("processes"), now);
    send(&mut shell, MonitorMsg::Select(2210), now);
    send(
        &mut shell,
        MonitorMsg::Signal {
            pid: 2210,
            signal: Signal::Stop,
            tree: false,
        },
        now,
    );
    send(
        &mut shell,
        MonitorMsg::Priority {
            pid: 2210,
            nice: 10,
        },
        now,
    );
    // Pausing keeps it picked; a second click lets it go.
    send(&mut shell, MonitorMsg::Select(2210), now);
    let sent = shell.sent_commands();
    let tail = &sent[sent.len() - 4..];
    assert_eq!(
        tail,
        [
            Command::InspectProcess(Some(2210)),
            Command::SignalProcess {
                pid: 2210,
                signal: Signal::Stop,
                tree: false
            },
            Command::SetPriority {
                pid: 2210,
                nice: 10
            },
            Command::InspectProcess(None),
        ]
    );
}

#[test]
fn the_window_opens_on_a_named_page_and_ctrl_digits_switch_it() {
    let now = Instant::now();
    let mut shell = TritonShell::new(BackendMode::Fake);
    // Started as the session starts it, so the machine is read.
    let _ = shell.on_start(now);
    open(&mut shell, Some("disks"), now);
    let page = |shell: &TritonShell| {
        shell
            .state()
            .system_monitor
            .as_ref()
            .map(|m| m.page.clone())
    };
    assert_eq!(
        page(&shell),
        Some(triton::testing::MonitorPage::Drive(String::new()))
    );
    // The drives' health is read while the window is up.
    assert!(shell.state().system.drive_health.is_some());
    // Processes, Processor, Memory, Graphics, the drive, the network, System.
    key(&mut shell, Key::Char('2'), true, false, now);
    assert_eq!(page(&shell), Some(triton::testing::MonitorPage::Processor));
    key(&mut shell, Key::Char('7'), true, false, now);
    assert_eq!(page(&shell), Some(triton::testing::MonitorPage::System));
}

#[test]
fn a_long_list_leaves_the_picked_process_whole_at_the_foot() {
    let mut session = triton_engine::HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let now = session.now();
    let mut shell = TritonShell::new(BackendMode::Fake);
    open(&mut shell, Some("processes"), now);
    // Far more than fit, each the user's own.
    let one = triton_services::fake::processes()
        .into_iter()
        .find(|p| p.mine)
        .expect("one of the user's");
    shell.state_mut().system.processes = Some(
        (0..200)
            .map(|i| triton_services::Process {
                pid: 10_000 + i,
                ppid: 1,
                ..one.clone()
            })
            .collect(),
    );
    send(&mut shell, MonitorMsg::Select(10_005), now);
    let (id, spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Monitor)
        .expect("window open");
    session.render_surface(&mut shell, id, spec.sizing);
    let (_, height) = session.size();
    let actions = session
        .hit_rect("monitor-pause")
        .expect("the actions are shown");
    // The card's own padding under them, then the window's.
    let m = (
        triton_design::metric::system_monitor::CARD_PAD,
        triton_design::metric::system_monitor::PAD,
    );
    assert!(
        actions.y + actions.h + m.0 <= height - m.1 + 0.5,
        "{actions:?} runs past the window ({height})"
    );
}
