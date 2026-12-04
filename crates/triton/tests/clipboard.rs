//! Clipboard history, driven at the `TritonShell` seam: what the keys do to
//! the history and the window behind the picker.

use triton::testing::{ClipFilter, ClipMsg, PanelCommand, PanelKind, SurfaceRole};
use triton::{BackendMode, ShellEvent, ShellMessage, TimerTag, TritonShell};
use triton_engine::{AppCommand, HeadlessSession, InputEvent, Key, Modifiers, ShellApp};
use triton_services::Command;

const PICKER: SurfaceRole = SurfaceRole::Panel(PanelKind::Clipboard);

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
            kind: PanelKind::Clipboard,
            action: PanelCommand::Show,
            output: None,
        };
        let _ = rig.shell.handle_event(event, rig.session.now());
        rig
    }

    /// Press `key` on the picker, returning what the shell asked for.
    fn press(
        &mut self,
        key: Key,
        ctrl: bool,
        shift: bool,
    ) -> Vec<AppCommand<triton::SurfaceId, TimerTag>> {
        let (id, spec) = self
            .shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == PICKER)
            .expect("mounted");
        self.session
            .render_surface(&mut self.shell, id, spec.sizing);
        let utf8 = match key {
            Key::Char(c) => Some(c.to_string()),
            _ => None,
        };
        let messages = self.session.dispatch(&InputEvent::KeyDown {
            key,
            utf8,
            modifiers: Modifiers {
                ctrl,
                shift,
                ..Modifiers::default()
            },
        });
        messages
            .into_iter()
            .flat_map(|message| self.shell.update(id, message, self.session.now()))
            .collect()
    }

    fn open_still(&self) -> bool {
        self.shell
            .state()
            .panel
            .as_ref()
            .is_some_and(triton::testing::Panel::is_open)
    }

    fn ids(&self) -> Vec<u64> {
        let kept = self.shell.state().system.clipboard.iter().flatten();
        kept.map(|e| e.id).collect()
    }
}

#[test]
fn enter_pastes_the_newest_copy_once_the_picker_is_gone() {
    let mut rig = Rig::open();
    let cmds = rig.press(Key::Enter, false, false);
    assert_eq!(rig.shell.sent_commands(), [Command::CopyClip(7)]);
    assert!(!rig.open_still());

    let paste = TimerTag::Paste;
    assert!(
        cmds.iter()
            .any(|c| matches!(c, AppCommand::ScheduleTimer { tag, .. } if *tag == paste))
    );
    let _ = rig.shell.on_timer(paste, rig.session.now());
    assert_eq!(
        rig.shell.sent_commands().last(),
        Some(&Command::PasteKeys { terminal: false })
    );
}

#[test]
fn keys_pin_delete_and_clear_after_asking() {
    let mut rig = Rig::open();
    let _ = rig.press(Key::Char('p'), true, false);
    let _ = rig.press(Key::Delete, false, false);
    assert_eq!(
        rig.shell.sent_commands(),
        [Command::PinClip(7, true), Command::DeleteClip(6)],
        "the pinned entry moved up, so the next is selected"
    );

    let _ = rig.press(Key::Delete, true, true);
    assert_eq!(rig.ids().len(), 6, "nothing goes before the answer");
    let _ = rig.press(Key::Enter, false, false);
    assert_eq!(rig.ids(), [7, 1], "pins stay");
    assert!(rig.open_still());
}

#[test]
fn shift_enter_only_copies_and_the_filter_narrows() {
    let mut rig = Rig::open();
    let (id, _) = rig.shell.surfaces().remove(0);
    let message = ShellMessage::Clipboard(ClipMsg::Filter(ClipFilter::Links));
    let _ = rig.shell.update(id, message, rig.session.now());
    let cmds = rig.press(Key::Enter, false, true);
    assert_eq!(rig.shell.sent_commands(), [Command::CopyClip(4)]);
    let paste = TimerTag::Paste;
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, AppCommand::ScheduleTimer { tag, .. } if *tag == paste))
    );
}

#[test]
fn holding_alt_shows_a_secret_and_letting_go_hides_it() {
    let mut rig = Rig::open();
    let (id, _) = rig
        .shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == PICKER)
        .expect("mounted");
    let unmasked = |rig: &Rig| match rig.shell.state().panel.as_ref().map(|p| &p.view) {
        Some(triton::testing::PanelView::Clipboard(view)) => view.unmasked,
        _ => panic!("picker gone"),
    };
    let held = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    let _ = rig.shell.on_modifiers(id, held, rig.session.now());
    assert!(unmasked(&rig));
    let _ = rig
        .shell
        .on_modifiers(id, Modifiers::default(), rig.session.now());
    assert!(!unmasked(&rig));
}
