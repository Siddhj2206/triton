//! The process list, driven at the `TritonShell` seam.

use std::time::Instant;

use triton::{
    BackendMode, KeyPress, PanelCommand, PanelKind, ProcMsg, ShellEvent, ShellMessage, SurfaceRole,
    TritonShell,
};
use triton_engine::{Key, ShellApp};
use triton_services::{Command, Signal};

fn show(shell: &mut TritonShell, action: PanelCommand, now: Instant) {
    let _ = shell.handle_event(
        ShellEvent::Panel {
            kind: PanelKind::Monitor,
            action,
            output: None,
        },
        now,
    );
}

fn key(shell: &mut TritonShell, key: Key, shift: bool, now: Instant) {
    let id = shell
        .surfaces()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| id.role == SurfaceRole::Panel(PanelKind::Monitor))
        .expect("mounted");
    let press = KeyPress {
        key,
        utf8: None,
        ctrl: false,
        shift,
    };
    let _ = shell.update(id, ShellMessage::Processes(ProcMsg::Key(press)), now);
}

#[test]
fn the_list_is_read_while_up_and_the_busiest_can_be_ended() {
    let now = Instant::now();
    let mut shell = TritonShell::new(BackendMode::Fake);
    show(&mut shell, PanelCommand::Show, now);
    let listed = shell.state().system.processes.clone().expect("watched");
    // Others' are there, but only the user's are shown at first.
    assert!(listed.iter().any(|p| !p.mine));
    key(&mut shell, Key::Delete, false, now);
    // The list closes up over the ended one: firefox is first, then down.
    key(&mut shell, Key::Down, false, now);
    key(&mut shell, Key::Delete, true, now);
    show(&mut shell, PanelCommand::Hide, now);
    assert_eq!(
        shell.sent_commands(),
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
