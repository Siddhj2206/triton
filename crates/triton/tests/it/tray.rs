//! The background apps popover, driven at the `TritonShell` seam.

use triton::testing::{BarMode, PanelCommand, PanelKind, PanelView, SurfaceRole};
use triton::{BackendMode, ShellEvent, ShellMessage, TritonShell};
use triton_engine::{HeadlessSession, InputEvent, Key, Modifiers, PointerButton, ShellApp};
use triton_services::Command;

const TRAY: SurfaceRole = SurfaceRole::Popout;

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
            modifiers: Modifiers {
                shift,
                ..Modifiers::default()
            },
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
            .is_some_and(triton::testing::Panel::is_open)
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

#[test]
fn a_right_click_opens_the_menu_and_a_middle_click_is_the_second_action() {
    let click = |rig: &mut Rig, key: &str, button| {
        let (id, spec) = rig
            .shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == TRAY)
            .expect("mounted");
        // Once to start the entrance, again after it.
        for _ in 0..2 {
            rig.session.advance(std::time::Duration::from_secs(1));
            rig.session.render_surface(&mut rig.shell, id, spec.sizing);
        }
        for message in rig.session.click_key(key, button).expect(key) {
            let _ = rig.shell.update(id, message, rig.session.now());
        }
    };

    let mut rig = Rig::open();
    click(&mut rig, "tray-tile-backup", PointerButton::Secondary);
    assert_eq!(rig.menu(), Some("backup"));

    let mut rig = Rig::open();
    click(&mut rig, "tray-tile-vpn", PointerButton::Middle);
    assert_eq!(
        rig.shell.sent_commands(),
        [Command::TraySecondary("vpn".into())]
    );
    assert!(!rig.is_open());
}

/// The popover hangs under the button that opened it, as wide as its apps.
#[test]
fn it_opens_under_its_button() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let _ = shell.handle_event(ShellEvent::SetBarMode(BarMode::Pinned), session.now());
    let (id, spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("mounted");
    session.render_surface(&mut shell, id, spec.sizing);
    let key = format!(
        "bar-tray-{}",
        shell.state().target_output_name().expect("one")
    );
    let button = session.hit_rect(&key).expect("the button");
    for message in session
        .click_key(&key, PointerButton::Primary)
        .expect("the button")
    {
        let _ = shell.update(id, message, session.now());
    }

    let (id, spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == TRAY)
        .expect("it opens");
    for _ in 0..2 {
        session.advance(std::time::Duration::from_secs(1));
        session.render_surface(&mut shell, id, spec.sizing);
    }
    let card = session.hit_rect("tray-panel").expect("the card");
    let off = (card.x + card.w * 0.5) - (button.x + button.w * 0.5);
    assert!(off.abs() <= 1.0, "{card:?} under {button:?}");
    assert!(card.w < 300.0, "{card:?}");
}
