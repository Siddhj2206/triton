//! Renaming the focused workspace, driven at the `TritonShell` seam.

use std::time::Instant;

use triton::testing::{
    KeyPress, NiriAction, PanelCommand, PanelKind, RenameMsg, SurfaceRole, WorkspaceInfo,
};
use triton::{BackendMode, ShellEvent, ShellMessage, SurfaceId, TritonShell};
use triton_engine::{Key, ShellApp};

fn workspace(id: u64, name: Option<&str>, focused: bool) -> WorkspaceInfo {
    WorkspaceInfo {
        id,
        idx: u8::try_from(id).expect("a small id"),
        name: name.map(str::to_owned),
        output: "eDP-1".to_owned(),
        is_active: focused,
        is_focused: focused,
        is_urgent: false,
        active_window_id: None,
    }
}

fn opened(now: Instant) -> TritonShell {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let spaces = vec![workspace(1, None, false), workspace(2, Some("web"), true)];
    let _ = shell.handle_event(ShellEvent::WorkspacesUpdated(spaces), now);
    let _ = shell.handle_event(
        ShellEvent::Panel {
            kind: PanelKind::Rename,
            action: PanelCommand::Show,
            output: None,
        },
        now,
    );
    shell
}

fn id(shell: &TritonShell) -> SurfaceId {
    shell
        .surfaces()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| id.role == SurfaceRole::Panel(PanelKind::Rename))
        .expect("mounted")
}

fn press(shell: &mut TritonShell, key: Key, utf8: Option<String>, now: Instant) {
    let id = id(shell);
    let msg = RenameMsg::Key(KeyPress {
        key,
        utf8,
        ctrl: false,
        shift: false,
    });
    let _ = shell.update(id, ShellMessage::Rename(msg), now);
}

fn open(shell: &TritonShell) -> bool {
    shell
        .state()
        .panel
        .as_ref()
        .is_some_and(triton::testing::Panel::is_open)
}

#[test]
fn the_focused_workspace_takes_the_typed_name_on_enter() {
    let now = Instant::now();
    let mut shell = opened(now);
    // It starts with the name it has.
    for c in "-2".chars() {
        press(&mut shell, Key::Char(c), Some(c.to_string()), now);
    }
    press(&mut shell, Key::Enter, None, now);
    assert!(!open(&shell));
    assert_eq!(
        shell.sent_actions(),
        [NiriAction::NameWorkspace {
            id: 2,
            name: Some("web-2".to_owned())
        }]
    );
}

#[test]
fn an_empty_name_takes_the_name_away_and_escape_does_nothing() {
    let now = Instant::now();
    let mut shell = opened(now);
    press(&mut shell, Key::Escape, None, now);
    assert!(!open(&shell));
    assert!(shell.sent_actions().is_empty());

    let mut shell = opened(now);
    for _ in 0.."web".len() {
        press(&mut shell, Key::BackSpace, None, now);
    }
    let id = id(&shell);
    let _ = shell.update(id, ShellMessage::Rename(RenameMsg::Submit), now);
    assert_eq!(
        shell.sent_actions(),
        [NiriAction::NameWorkspace { id: 2, name: None }]
    );
}
