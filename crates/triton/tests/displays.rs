//! Changing the screens: applied at once, reverted unless kept.

use std::time::Instant;

use triton::settings::{DisplayMsg, SettingsMsg};
use triton::{
    BackendMode, IpcCommand, NiriAction, PanelKind, ShellEvent, ShellMessage, SurfaceId,
    SurfaceRole, TimerTag, TrialMsg, TritonShell,
};
use triton_engine::ShellApp;

fn surface(shell: &TritonShell, role: SurfaceRole) -> Option<SurfaceId> {
    shell
        .surfaces()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| id.role == role)
}

fn on_displays_page() -> TritonShell {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let (reply, _rx) = std::sync::mpsc::channel();
    let command = IpcCommand::Settings {
        page: Some("displays".to_owned()),
    };
    let _ = shell.handle_event(ShellEvent::Ipc { command, reply }, Instant::now());
    shell
}

fn choose(shell: &mut TritonShell, msg: DisplayMsg) {
    let id = surface(shell, SurfaceRole::Settings).expect("window open");
    let msg = ShellMessage::Settings(SettingsMsg::Display(msg));
    let _ = shell.update(id, msg, Instant::now());
}

/// The scale of the first screen, as niri has it.
fn scale(shell: &TritonShell) -> u32 {
    shell.state().displays[0].setup.scale
}

fn asking(shell: &TritonShell) -> bool {
    shell
        .state()
        .panel
        .as_ref()
        .is_some_and(|p| p.is_open() && p.kind() == PanelKind::KeepDisplay)
}

fn answer(shell: &mut TritonShell, msg: TrialMsg) {
    let id = surface(shell, SurfaceRole::Panel(PanelKind::KeepDisplay)).expect("asked");
    let _ = shell.update(id, ShellMessage::Trial(msg), Instant::now());
}

#[test]
fn nothing_changes_until_it_is_applied() {
    let mut shell = on_displays_page();
    choose(&mut shell, DisplayMsg::Scale(240));
    assert_eq!(scale(&shell), 210);
    assert!(
        !shell
            .sent_actions()
            .iter()
            .any(|a| matches!(a, NiriAction::ConfigureOutput { .. }))
    );
    choose(&mut shell, DisplayMsg::Apply);
    assert_eq!(scale(&shell), 240);
    assert!(asking(&shell));
}

#[test]
fn a_change_nobody_keeps_reverts() {
    let mut shell = on_displays_page();
    choose(&mut shell, DisplayMsg::Scale(240));
    choose(&mut shell, DisplayMsg::Apply);
    // A second change still reverts to the first.
    choose(&mut shell, DisplayMsg::Scale(120));
    choose(&mut shell, DisplayMsg::Apply);
    let _ = shell.on_timer(TimerTag::DisplayRevert.to_u32(), Instant::now());
    assert_eq!(scale(&shell), 210);
    assert!(!asking(&shell));
    assert!(shell.state().display_trial.is_none());
}

#[test]
fn a_kept_change_stays() {
    let mut shell = on_displays_page();
    choose(&mut shell, DisplayMsg::Scale(240));
    choose(&mut shell, DisplayMsg::Apply);
    answer(&mut shell, TrialMsg::Keep);
    let _ = shell.on_timer(TimerTag::DisplayRevert.to_u32(), Instant::now());
    assert_eq!(scale(&shell), 240);
}

#[test]
fn closing_settings_does_not_keep_a_change() {
    let mut shell = on_displays_page();
    choose(&mut shell, DisplayMsg::Scale(240));
    choose(&mut shell, DisplayMsg::Apply);
    let id = surface(&shell, SurfaceRole::Settings).expect("window open");
    let _ = shell.on_close_requested(id, Instant::now());
    answer(&mut shell, TrialMsg::Revert);
    assert_eq!(scale(&shell), 210);
}
