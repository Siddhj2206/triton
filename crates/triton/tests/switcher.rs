//! The window switcher: Alt+Tab to open, release Alt to go.

use std::time::{Duration, Instant};
use triton::TimerTag;

use triton::testing::{NiriAction, SurfaceRole, SwitcherMsg, SwitcherStep, WindowInfo};
use triton::{BackendMode, IpcCommand, ShellEvent, ShellMessage, SurfaceId, TritonShell};
use triton_engine::{AppCommand, HeadlessSession, Key, Modifiers, ShellApp};

struct Rig {
    shell: TritonShell,
    session: HeadlessSession<ShellMessage>,
}

fn window(id: u64, app: &str, focused_at: u128) -> WindowInfo {
    WindowInfo {
        covers_bar: true,
        id,
        title: format!("window {id}"),
        app_id: Some(app.to_owned()),
        workspace_id: Some(1),
        is_focused: focused_at == 3,
        is_urgent: false,
        is_floating: false,
        focused_at,
    }
}

const ALT: Modifiers = Modifiers {
    ctrl: false,
    shift: false,
    alt: true,
    logo: false,
    caps_lock: false,
};

impl Rig {
    /// Windows 1 (focused), 2, then 3; 1 and 3 are the same application.
    fn new() -> Self {
        let mut rig = Self {
            shell: TritonShell::new(BackendMode::Fake),
            session: HeadlessSession::new((1920.0, 1080.0), 1.0),
        };
        let windows = vec![
            window(3, "term", 1),
            window(1, "term", 3),
            window(2, "web", 2),
        ];
        rig.event(ShellEvent::WindowsUpdated(windows));
        rig
    }

    fn event(&mut self, event: ShellEvent) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        self.shell.handle_event(event, self.session.now())
    }

    fn step(&mut self, step: SwitcherStep) {
        let (reply, _rx) = std::sync::mpsc::channel();
        self.event(ShellEvent::Ipc {
            command: IpcCommand::Switcher { step },
            reply,
        });
    }

    fn surface(&self) -> Option<SurfaceId> {
        self.shell
            .surfaces()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| id.role == SurfaceRole::Switcher)
    }

    fn modifiers(&mut self, modifiers: Modifiers) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let id = self.surface().expect("switcher up");
        self.shell.on_modifiers(id, modifiers, Instant::now())
    }

    fn msg(&mut self, msg: SwitcherMsg) {
        let id = self.surface().expect("switcher up");
        let msg = ShellMessage::Switcher(msg);
        let _ = self.shell.update(id, msg, self.session.now());
    }

    fn key(&mut self, key: Key, shift: bool) {
        self.msg(SwitcherMsg::Key(triton::testing::KeyPress {
            key,
            utf8: None,
            ctrl: false,
            shift,
        }));
    }

    fn selected(&self) -> Option<u64> {
        self.shell.state().switcher.as_ref()?.selected()
    }

    /// Whether the card of `id` is drawn.
    fn shows(&mut self, id: u64) -> bool {
        let surface = self.surface().expect("switcher up");
        let sizing = triton_engine::SurfaceSize::Stretch;
        self.session
            .render_surface(&mut self.shell, surface, sizing);
        self.session.advance(Duration::from_secs(1));
        self.session
            .render_surface(&mut self.shell, surface, sizing);
        self.session
            .hit_rect(&format!("switcher-window-{id}"))
            .is_some()
    }

    fn actions(&self) -> &[NiriAction] {
        self.shell.sent_actions()
    }
}

#[test]
fn releasing_alt_goes_to_the_selected_window() {
    let mut rig = Rig::new();
    rig.step(SwitcherStep::Next);
    assert_eq!(rig.selected(), Some(2), "the one before this");
    rig.modifiers(ALT);
    assert!(rig.shows(2), "drawn at once");

    rig.step(SwitcherStep::Next);
    assert_eq!(rig.selected(), Some(3));
    rig.step(SwitcherStep::Next);
    assert_eq!(rig.selected(), Some(1), "round the end");
    rig.step(SwitcherStep::Previous);
    assert_eq!(rig.selected(), Some(3));

    rig.modifiers(Modifiers::default());
    assert_eq!(rig.actions(), [NiriAction::FocusWindow(3)]);
    assert_eq!(rig.surface(), None);
}

#[test]
fn a_quick_tap_swaps() {
    let mut rig = Rig::new();
    rig.step(SwitcherStep::Next);
    // Alt was already up when the surface took the keyboard.
    rig.modifiers(Modifiers::default());
    assert_eq!(rig.actions(), [NiriAction::FocusWindow(2)]);
    assert_eq!(rig.surface(), None);
}

#[test]
fn keys_close_float_and_cancel() {
    let mut rig = Rig::new();
    rig.step(SwitcherStep::Next);
    rig.key(Key::Char('f'), false);
    rig.key(Key::Char('q'), false);
    assert_eq!(
        rig.actions(),
        [
            NiriAction::ToggleWindowFloating(2),
            NiriAction::CloseWindow(2)
        ]
    );
    assert_eq!(rig.selected(), Some(3));
    rig.key(Key::Tab, true);
    assert_eq!(rig.selected(), Some(1));
    rig.key(Key::Escape, false);
    assert_eq!(rig.surface(), None);
    assert_eq!(rig.actions().len(), 2, "cancelling goes nowhere");
}

#[test]
fn same_app_walks_only_that_application_and_clicks_choose() {
    let mut rig = Rig::new();
    rig.step(SwitcherStep::SameApp);
    assert_eq!(
        rig.shell.state().switcher.as_ref().map(|s| &s.windows[..]),
        Some(&[1, 3][..])
    );
    rig.msg(SwitcherMsg::Pick(1));
    assert_eq!(rig.actions(), [NiriAction::FocusWindow(1)]);
}

#[test]
fn windows_that_close_leave_the_row() {
    let mut rig = Rig::new();
    rig.step(SwitcherStep::Previous);
    assert_eq!(rig.selected(), Some(3));
    rig.event(ShellEvent::WindowsUpdated(vec![window(1, "term", 3)]));
    assert_eq!(rig.selected(), Some(1));
    rig.event(ShellEvent::WindowsUpdated(Vec::new()));
    assert_eq!(rig.surface(), None);
}

#[test]
fn locking_closes_it_and_redraws() {
    let mut rig = Rig::new();
    rig.step(SwitcherStep::Next);
    rig.modifiers(ALT);
    let cmds = rig.event(ShellEvent::Locker(
        triton::session::locker::LockerEvent::Locked,
    ));
    assert!(cmds.contains(&AppCommand::RedrawAll), "{cmds:?}");
    assert!(rig.shell.state().switcher.as_ref().is_none_or(|s| !s.open));
}
