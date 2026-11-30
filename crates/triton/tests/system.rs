//! The shell's seam to the system: service events in, OSD and compositor
//! actions out.

use std::time::Instant;

use triton::{
    BackendMode, NiriAction, PanelCommand, PanelKind, QsMessage, ShellEvent, ShellMessage,
    SurfaceRole, TritonShell,
};
use triton_engine::{OutputInfo, ShellApp};
use triton_services::{Command, Event, Update};

fn deliver(shell: &mut TritonShell, event: ShellEvent) {
    let _ = shell.handle_event(event, Instant::now());
}

#[test]
fn only_a_layout_switch_is_announced() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    deliver(&mut shell, layout(0));
    assert!(shell.state().osd.is_none(), "the first one is the baseline");
    deliver(&mut shell, layout(0));
    assert!(shell.state().osd.is_none());
    deliver(&mut shell, layout(1));
    assert!(shell.state().osd.is_some());
}

#[test]
fn a_log_out_request_quits_the_compositor() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    deliver(&mut shell, ShellEvent::Service(Event::LogOut));
    assert_eq!(shell.sent_actions(), [NiriAction::Quit]);
}

#[test]
fn live_shells_start_with_nothing_to_show() {
    let mut shell = TritonShell::new(BackendMode::RealServices);
    let status = shell.state().status();
    assert_eq!(status.network, None);
    assert_eq!(status.volume, None);
    assert_eq!(status.battery_percent, None);

    // The first readings fill the bar without raising an OSD.
    let fake = triton_services::fake::state();
    deliver(
        &mut shell,
        ShellEvent::Service(Event::Update(Update::Audio(fake.audio))),
    );
    assert!(shell.state().status().volume.is_some());
    assert!(shell.state().osd.is_none());
}

#[test]
fn simulated_services_answer_on_the_live_backend() {
    let mut shell = TritonShell::new(BackendMode::RealServices);
    shell.simulate_services();
    deliver(
        &mut shell,
        ShellEvent::OutputsChanged(vec![OutputInfo::new("WL-1".to_owned(), (1920, 1080))]),
    );
    deliver(
        &mut shell,
        ShellEvent::Panel {
            kind: PanelKind::QuickSettings,
            action: PanelCommand::Show,
            output: None,
        },
    );
    let (panel, _) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Panel(PanelKind::QuickSettings))
        .expect("panel");
    let toggle = ShellMessage::QuickSettings(QsMessage::ToggleWifi);
    let _ = shell.update(panel, toggle, Instant::now());
    assert!(!shell.state().system.network.wifi_enabled);
    assert!(shell.sent_commands().contains(&Command::SetWifi(false)));
}

#[test]
fn a_failure_is_said_on_screen() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let failure = triton_services::Failure::Session(triton_services::SessionAction::Suspend);
    let event = ShellEvent::Service(triton_services::Event::Failed(failure));
    let _ = shell.handle_event(event, std::time::Instant::now());
    assert!(
        shell
            .surfaces()
            .iter()
            .any(|(id, _)| id.role == triton::SurfaceRole::Toasts)
    );
}

fn layout(current: usize) -> ShellEvent {
    let names = ["English", "German"].map(str::to_owned).to_vec();
    ShellEvent::KeyboardLayout { names, current }
}
