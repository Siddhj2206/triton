//! The bar's readings and the popout they share, driven at the
//! `TritonShell` seam.

use std::time::Instant;

use triton::SurfaceId;
use triton::monitor::Device;
use triton::state::BarStats;
use triton::testing::{PanelKind, StatsMsg, SurfaceRole};
use triton::{BackendMode, ShellMessage, TritonShell};
use triton_engine::ShellApp;
use triton_services::{Command, Signal};

fn bar(shell: &TritonShell) -> SurfaceId {
    shell
        .surfaces()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| id.role == SurfaceRole::Bar)
        .expect("bar")
}

fn stats_open(shell: &TritonShell) -> bool {
    shell
        .state()
        .panel
        .as_ref()
        .is_some_and(|p| p.is_open() && p.kind() == PanelKind::Stats)
}

#[test]
fn each_pill_turns_the_one_popout_to_itself() {
    let now = Instant::now();
    let mut shell = TritonShell::new(BackendMode::Fake);
    let id = bar(&shell);
    let _ = shell.update(id, ShellMessage::StatsClicked(Device::Memory), now);
    assert!(stats_open(&shell));
    assert_eq!(
        shell.state().stats_view().map(|v| v.device),
        Some(Device::Memory)
    );
    // Another pill turns it rather than closing it.
    let _ = shell.update(id, ShellMessage::StatsClicked(Device::Cpu), now);
    assert!(stats_open(&shell));
    assert_eq!(
        shell.state().stats_view().map(|v| v.device),
        Some(Device::Cpu)
    );
    // A tile inside does the same.
    let _ = shell.update(id, ShellMessage::Stats(StatsMsg::Show(Device::Disk)), now);
    assert_eq!(
        shell.state().stats_view().map(|v| v.device),
        Some(Device::Disk)
    );
    // The pill of what it shows closes it.
    let _ = shell.update(id, ShellMessage::StatsClicked(Device::Disk), now);
    assert!(!stats_open(&shell));
}

#[test]
fn a_program_picked_in_the_popout_can_be_ended() {
    let now = Instant::now();
    let mut shell = TritonShell::new(BackendMode::Fake);
    let id = bar(&shell);
    let _ = shell.update(id, ShellMessage::StatsClicked(Device::Cpu), now);
    let _ = shell.update(id, ShellMessage::Stats(StatsMsg::Select(3120)), now);
    assert_eq!(
        shell.state().stats_view().and_then(|v| v.selected),
        Some(3120)
    );
    let _ = shell.update(id, ShellMessage::Stats(StatsMsg::End(3120)), now);
    assert_eq!(shell.state().stats_view().and_then(|v| v.selected), None);
    assert!(shell.sent_commands().contains(&Command::SignalProcess {
        pid: 3120,
        signal: Signal::Term,
        tree: false,
    }));
}

#[test]
fn the_machine_is_read_only_while_the_bar_shows_some_of_it() {
    let now = Instant::now();
    let mut shell = TritonShell::new(BackendMode::Fake);
    let id = bar(&shell);
    // Opening the popout starts the reading the default pills need.
    let _ = shell.update(id, ShellMessage::StatsClicked(Device::Cpu), now);
    let _ = shell.update(id, ShellMessage::DismissPanel, now);
    let none = BarStats {
        cpu: false,
        cpu_temp: false,
        memory: false,
        gpu: false,
        network: false,
        disk: false,
    };
    let _ = shell.update(
        id,
        ShellMessage::Settings(triton::settings::SettingsMsg::BarStats(none)),
        now,
    );
    assert!(!shell.state().prefs.bar_stats.any());
    assert_eq!(
        shell.sent_commands().last(),
        Some(&Command::WatchStats(false))
    );
}

#[test]
fn opened_by_itself_the_popout_shows_the_last_reading_again() {
    let now = Instant::now();
    let mut shell = TritonShell::new(BackendMode::Fake);
    let id = bar(&shell);
    let _ = shell.update(id, ShellMessage::StatsClicked(Device::Cpu), now);
    let _ = shell.update(id, ShellMessage::Stats(StatsMsg::Show(Device::Disk)), now);
    let _ = shell.update(id, ShellMessage::StatsClicked(Device::Disk), now);
    assert!(!stats_open(&shell));
    // `triton msg panel stats`, with no pill pressed.
    let (reply, _) = std::sync::mpsc::channel();
    let command = triton::IpcCommand::Panel {
        panel: PanelKind::Stats,
        action: triton::testing::PanelCommand::Show,
        output: None,
    };
    let _ = shell.handle_event(triton::ShellEvent::Ipc { command, reply }, now);
    assert_eq!(
        shell.state().stats_view().map(|v| v.device),
        Some(Device::Disk)
    );
}
