//! The power menu, driven at the `TritonShell` seam: only a confirmed choice
//! reaches the session, and anything that ends it can be stopped first.

use triton::{
    BackendMode, PanelCommand, PanelKind, PanelView, ShellEvent, ShellMessage, SurfaceId,
    SurfaceRole, TimerTag, TritonShell,
};
use triton_engine::{AppCommand, HeadlessSession, Key, ShellApp};
use triton_services::{Command, SessionAction};

const ROLE: SurfaceRole = SurfaceRole::Panel(PanelKind::PowerMenu);

struct Rig {
    shell: TritonShell,
    session: HeadlessSession<ShellMessage>,
}

impl Rig {
    fn open() -> Self {
        let mut rig = Self {
            shell: TritonShell::new(BackendMode::Fake),
            session: HeadlessSession::new((1920.0, 1080.0), 1.0),
        };
        let now = rig.session.now();
        let _ = rig.shell.handle_event(
            ShellEvent::Panel {
                kind: PanelKind::PowerMenu,
                action: PanelCommand::Show,
                output: None,
            },
            now,
        );
        rig.render();
        rig
    }

    fn surface(&self) -> Option<SurfaceId> {
        self.shell
            .surfaces()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| id.role == ROLE)
    }

    fn render(&mut self) {
        if let Some(id) = self.surface() {
            let spec = self.shell.surfaces().into_iter().find(|(s, _)| *s == id);
            if let Some((_, spec)) = spec {
                self.session
                    .render_surface(&mut self.shell, id, spec.sizing);
            }
        }
    }

    fn press(&mut self, key: Key) -> Vec<AppCommand<SurfaceId>> {
        let messages = self.session.send_key(key, None);
        let mut commands = Vec::new();
        if let Some(id) = self.surface() {
            for message in messages {
                commands.extend(self.shell.update(id, message, self.session.now()));
            }
        }
        self.render();
        commands
    }

    fn elapse(&mut self) {
        let _ = self
            .shell
            .on_timer(TimerTag::PowerCountdown.to_u32(), self.session.now());
    }

    fn is_open(&self) -> bool {
        self.shell
            .state()
            .panel
            .as_ref()
            .is_some_and(triton::Panel::is_open)
    }

    fn pending(&self) -> Option<SessionAction> {
        match &self.shell.state().panel.as_ref()?.view {
            PanelView::PowerMenu(view) => view.pending.map(|(action, _)| action),
            _ => None,
        }
    }
}

#[test]
fn shutting_down_waits_for_the_countdown() {
    let mut rig = Rig::open();
    rig.press(Key::Char('5'));
    assert_eq!(rig.pending(), None, "digits only move");
    let commands = rig.press(Key::Enter);
    assert!(commands.iter().any(|c| matches!(
        c,
        AppCommand::ScheduleTimer { tag, .. } if *tag == TimerTag::PowerCountdown.to_u32()
    )));
    assert_eq!(rig.pending(), Some(SessionAction::PowerOff));
    // Opening only read what blocks shutdown.
    assert_eq!(rig.shell.sent_commands(), [Command::Refresh]);
    rig.elapse();
    assert_eq!(
        rig.shell.sent_commands(),
        [Command::Refresh, Command::Session(SessionAction::PowerOff)]
    );
    assert!(!rig.is_open());
}

#[test]
fn any_key_stops_the_countdown() {
    let mut rig = Rig::open();
    rig.press(Key::Char('4'));
    rig.press(Key::Enter);
    rig.press(Key::Char('x'));
    assert_eq!(rig.pending(), None);
    assert!(rig.is_open());
    rig.elapse();
    // Opening only read what blocks shutdown.
    assert_eq!(rig.shell.sent_commands(), [Command::Refresh]);
    rig.press(Key::Escape);
    assert!(!rig.is_open());
}

#[test]
fn locking_needs_no_countdown() {
    let mut rig = Rig::open();
    rig.press(Key::Enter);
    assert_eq!(
        rig.shell.sent_commands(),
        [Command::Refresh, Command::Session(SessionAction::Lock)]
    );
    assert!(!rig.is_open());
}
