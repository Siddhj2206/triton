//! The background apps popover, driven at the `TritonShell` seam.

use triton::{
    BackendMode, PanelCommand, PanelKind, PanelView, ShellEvent, ShellMessage, SurfaceRole,
    TritonShell,
};
use triton_engine::{HeadlessSession, InputEvent, Key, ShellApp};
use triton_services::Command;

const TRAY: SurfaceRole = SurfaceRole::Panel(PanelKind::Tray);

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
        let event = ShellEvent::Panel {
            kind: PanelKind::Tray,
            action: PanelCommand::Show,
            output: None,
        };
        let _ = rig.shell.handle_event(event, rig.session.now());
        rig
    }

    fn press(&mut self, key: Key, shift: bool) {
        let (id, spec) = self
            .shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == TRAY)
            .expect("mounted");
        self.session
            .render_surface(&mut self.shell, id, spec.sizing);
        let messages = self.session.dispatch(&InputEvent::KeyDown {
            key,
            utf8: None,
            ctrl: false,
            shift,
            alt: false,
            caps_lock: false,
        });
        for message in messages {
            let _ = self.shell.update(id, message, self.session.now());
        }
    }

    fn is_open(&self) -> bool {
        self.shell
            .state()
            .panel
            .as_ref()
            .is_some_and(triton::Panel::is_open)
    }

    fn menu(&self) -> Option<&str> {
        match &self.shell.state().panel.as_ref()?.view {
            PanelView::Tray(view) => view.menu.as_deref(),
            _ => None,
        }
    }
}

#[test]
fn enter_activates_the_marked_app_and_closes() {
    let mut rig = Rig::open();
    rig.press(Key::Right, false);
    rig.press(Key::Right, false);
    rig.press(Key::Enter, false);
    assert_eq!(
        rig.shell.sent_commands(),
        [Command::TrayActivate("vpn".into())]
    );
    assert!(!rig.is_open());
}

#[test]
fn a_menu_is_walked_with_the_keys_and_escape_steps_back_out() {
    let mut rig = Rig::open();
    rig.press(Key::Down, false);
    rig.press(Key::Enter, true);
    assert_eq!(rig.menu(), Some("backup"));

    // Down skips the disabled line and the separator.
    rig.press(Key::Down, false);
    rig.press(Key::Down, false);
    rig.press(Key::Enter, false);
    // The choice reaches the app before its menu is let go.
    assert!(rig.shell.sent_commands().ends_with(&[
        Command::TrayClick("backup".into(), 4),
        Command::TrayCloseMenu
    ]));
    assert!(!rig.is_open());
    assert_eq!(
        rig.shell.state().system.tray_menu,
        None,
        "closing lets the menu go"
    );

    let mut rig = Rig::open();
    rig.press(Key::Down, false);
    rig.press(Key::Enter, true);
    rig.press(Key::Escape, false);
    assert_eq!(rig.menu(), None);
    assert!(rig.is_open());
    rig.press(Key::Escape, false);
    assert!(!rig.is_open());
}
