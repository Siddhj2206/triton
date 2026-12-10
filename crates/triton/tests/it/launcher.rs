//! The launcher on the panel host, driven through `HeadlessSession` at the
//! `TritonShell` seam: type, move, activate, dismiss.

use std::time::Duration;

use triton::testing::{
    BarMode, NiriAction, PanelCommand, PanelKind, PanelView, Scope, SurfaceRole,
};
use triton::{BackendMode, ShellEvent, ShellMessage, SurfaceId, TritonShell};
use triton_design::color::Variant;
use triton_engine::{
    AppCommand, HeadlessSession, InputEvent, Key, Modifiers, ShellApp, SurfaceKeyboard,
    SurfaceSize, SurfaceSpec,
};
use triton_services::{Command, Secret};

type Session = HeadlessSession<ShellMessage>;

const ROLE: SurfaceRole = SurfaceRole::Panel(PanelKind::Launcher);

struct Rig {
    shell: TritonShell,
    session: Session,
}

impl Rig {
    fn open() -> Self {
        let mut rig = Self {
            shell: TritonShell::new(BackendMode::Fake),
            session: Session::new((1920.0, 1080.0), 1.0),
        };
        rig.event(ShellEvent::Panel {
            kind: PanelKind::Launcher,
            action: PanelCommand::Show,
            output: None,
        });
        rig.render();
        rig
    }

    fn event(&mut self, event: ShellEvent) {
        let now = self.session.now();
        let _ = self.shell.handle_event(event, now);
    }

    fn panel(&self) -> Option<(SurfaceId, SurfaceSpec)> {
        self.shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == ROLE)
    }

    fn render(&mut self) {
        // Twice: the first frame starts the entrance animations.
        for _ in 0..2 {
            self.session.advance(Duration::from_secs(1));
            if let Some((id, spec)) = self.panel() {
                self.session
                    .render_surface(&mut self.shell, id, spec.sizing);
            }
        }
    }

    fn deliver(&mut self, messages: Vec<ShellMessage>) {
        let Some((id, _)) = self.panel() else {
            return;
        };
        for message in messages {
            for command in self.shell.update(id, message, self.session.now()) {
                if let AppCommand::ScrollIntoView(_, key) = command {
                    self.session.scroll_into_view(key);
                }
            }
        }
    }

    fn press(&mut self, key: Key, utf8: Option<&str>) {
        let messages = self.session.send_key(key, utf8);
        self.deliver(messages);
        self.render();
    }

    fn type_text(&mut self, value: &str) {
        for c in value.chars() {
            let key = if c == ' ' { Key::Space } else { Key::Char(c) };
            self.press(key, Some(&c.to_string()));
        }
    }

    fn chord(&mut self, key: Key) {
        let messages = self.session.dispatch(&InputEvent::KeyDown {
            key,
            utf8: None,
            modifiers: Modifiers {
                ctrl: true,
                shift: false,
                alt: false,
                ..Modifiers::default()
            },
        });
        self.deliver(messages);
        self.render();
    }

    fn action(&self) -> Option<usize> {
        match &self.shell.state().panel.as_ref().expect("panel").view {
            PanelView::Launcher(view) => view.action,
            other => panic!("not the launcher: {other:?}"),
        }
    }

    fn tap(&mut self, key: &str) {
        let messages = self
            .session
            .tap_key(key)
            .unwrap_or_else(|err| panic!("{key}: {err}"));
        self.deliver(messages);
        self.render();
    }

    fn view(&self) -> (&str, Scope, usize) {
        match &self.shell.state().panel.as_ref().expect("panel").view {
            PanelView::Launcher(view) => (&view.query.value, view.scope, view.selected),
            other => panic!("not the launcher: {other:?}"),
        }
    }

    fn is_open(&self) -> bool {
        self.shell
            .state()
            .panel
            .as_ref()
            .is_some_and(triton::testing::Panel::is_open)
    }

    fn texts(&mut self) -> String {
        self.render();
        self.session.tree_json()
    }
}

fn spawned(command: &[&str]) -> NiriAction {
    NiriAction::Spawn(command.iter().map(|&s| s.to_owned()).collect())
}

#[test]
fn opens_as_a_modal_with_the_keyboard() {
    let rig = Rig::open();
    let (_, spec) = rig.panel().expect("mounted");
    assert_eq!(spec.namespace, "triton-launcher");
    assert_eq!(spec.keyboard, SurfaceKeyboard::Exclusive);
    assert_eq!(spec.sizing, SurfaceSize::Stretch);
    assert_eq!(rig.view(), ("", Scope::All, 0));
}

#[test]
fn typing_filters_and_enter_launches_once() {
    let mut rig = Rig::open();
    rig.type_text("fire");
    assert_eq!(rig.view().0, "fire");
    let tree = rig.texts();
    assert!(tree.contains("TOP HIT") && tree.contains("Firefox"));
    rig.press(Key::Enter, None);
    assert_eq!(rig.shell.sent_actions(), [spawned(&["firefox"])]);
    assert!(!rig.is_open());
    // The leaving launcher ignores further keys.
    rig.press(Key::Enter, None);
    assert_eq!(rig.shell.sent_actions().len(), 1);
}

#[test]
fn nothing_typed_lists_apps_without_a_top_hit() {
    let mut rig = Rig::open();
    let tree = rig.texts();
    assert!(tree.contains("APPS") && !tree.contains("TOP HIT"));
}

#[test]
fn terminal_apps_run_in_the_terminal() {
    let mut rig = Rig::open();
    rig.type_text("htop");
    rig.press(Key::Enter, None);
    assert_eq!(
        rig.shell.sent_actions(),
        [spawned(&["ghostty", "-e", "htop"])]
    );
}

#[test]
fn arrows_choose_and_wrap_and_the_list_follows() {
    let mut rig = Rig::open();
    rig.press(Key::Down, None);
    assert_eq!(rig.view().2, 1);
    rig.press(Key::Up, None);
    rig.press(Key::Up, None);
    let last = rig.view().2;
    assert!(last > 1, "wraps to the end");
    assert!(rig.texts().contains("Text Editor"), "scrolled into view");
    rig.press(Key::Down, None);
    assert_eq!(rig.view().2, 0);
}

#[test]
fn the_windows_filter_switches_and_closes() {
    let mut rig = Rig::open();
    rig.chord(Key::Char('3'));
    assert_eq!(rig.view().1, Scope::Windows);
    rig.press(Key::Enter, None);
    assert!(matches!(
        rig.shell.sent_actions(),
        [NiriAction::FocusWindow(_)]
    ));

    let mut rig = Rig::open();
    let windows_key = triton_engine::NodeKey::named("launcher-scope").child(("seg cell", 2usize));
    let msgs = rig
        .session
        .tap_node(windows_key)
        .expect("launcher Windows segment hit");
    rig.deliver(msgs);
    rig.render();
    rig.press(Key::Tab, None);
    rig.press(Key::Right, None);
    rig.press(Key::Enter, None);
    assert!(matches!(
        rig.shell.sent_actions(),
        [NiriAction::CloseWindow(_)]
    ));
}

#[test]
fn tab_walks_the_actions_and_escape_leaves_them_first() {
    let mut rig = Rig::open();
    rig.type_text("firefox");
    rig.press(Key::Tab, None);
    assert_eq!(rig.action(), Some(0));
    assert!(rig.texts().contains("New Private Window"));
    rig.press(Key::Escape, None);
    assert_eq!(rig.action(), None);
    assert!(rig.is_open());
    for _ in 0..3 {
        rig.press(Key::Tab, None);
    }
    assert_eq!(rig.action(), Some(2));
    rig.press(Key::Enter, None);
    assert_eq!(
        rig.shell.sent_actions(),
        [spawned(&["firefox", "--private-window"])]
    );
}

#[test]
fn the_top_hit_offers_its_second_action() {
    let mut rig = Rig::open();
    rig.type_text("firefox");
    rig.tap("launcher-action-0-1");
    assert_eq!(
        rig.shell.sent_actions(),
        [spawned(&["firefox", "--new-window"])]
    );
}

#[test]
fn escape_dismisses() {
    let mut rig = Rig::open();
    rig.press(Key::Escape, None);
    assert!(!rig.is_open());
    assert_eq!(rig.shell.sent_actions(), []);
}

#[test]
fn nothing_found_says_so_and_enter_does_nothing() {
    let mut rig = Rig::open();
    rig.type_text("zzqq");
    assert!(rig.texts().contains("Nothing found"));
    rig.press(Key::Enter, None);
    assert!(rig.is_open());
    assert_eq!(rig.shell.sent_actions(), []);
}

#[test]
fn sums_answer_and_enter_copies() {
    let mut rig = Rig::open();
    rig.type_text("6*7");
    let tree = rig.texts();
    assert!(tree.contains("= 42") && !tree.contains("Windows"));
    rig.press(Key::Enter, None);
    assert_eq!(
        rig.shell.sent_commands(),
        [Command::CopyText(Secret::new("42"))]
    );
    assert!(!rig.is_open());
}

#[test]
fn session_commands_are_confirmed_in_the_power_menu() {
    let mut rig = Rig::open();
    rig.type_text(">restart");
    assert!(rig.texts().contains("Commands"));
    rig.press(Key::Enter, None);
    // Only the menu reading what blocks shutdown and where a restart can
    // go; nothing is restarted.
    assert_eq!(
        rig.shell.sent_commands(),
        [Command::Refresh, Command::ReadRestartTargets]
    );
    let panel = rig.shell.state().panel.as_ref().expect("panel");
    assert!(panel.is_open());
    match &panel.view {
        PanelView::PowerMenu(view) => assert_eq!((view.focused, view.pending), (3, None)),
        other => panic!("not the power menu: {other:?}"),
    }
}

#[test]
fn shell_commands_change_the_shell() {
    let mut rig = Rig::open();
    rig.type_text(">toggle dark");
    rig.press(Key::Enter, None);
    assert_eq!(rig.shell.state().theme.variant, Variant::Light);

    let mut rig = Rig::open();
    rig.type_text(">hide the bar");
    rig.press(Key::Enter, None);
    assert_eq!(rig.shell.state().prefs.bar_mode, BarMode::Hidden);
}

#[test]
fn any_line_can_be_run() {
    let mut rig = Rig::open();
    rig.type_text("> notify-send hi");
    rig.press(Key::Enter, None);
    assert_eq!(
        rig.shell.sent_actions(),
        [spawned(&["sh", "-c", "notify-send hi"])]
    );
}

#[test]
fn launched_apps_rise_to_the_top() {
    let mut rig = Rig::open();
    rig.type_text("mail");
    rig.press(Key::Enter, None);
    rig.event(ShellEvent::Panel {
        kind: PanelKind::Launcher,
        action: PanelCommand::Show,
        output: None,
    });
    rig.render();
    assert_eq!(rig.view().0, "", "reopening starts afresh");
    rig.press(Key::Enter, None);
    assert_eq!(rig.shell.sent_actions()[1], spawned(&["geary"]));
}

#[test]
fn clicking_a_result_activates_it() {
    let mut rig = Rig::open();
    rig.type_text("text editor");
    rig.tap("launcher-result-0");
    assert_eq!(rig.shell.sent_actions(), [spawned(&["gnome-text-editor"])]);
}

#[test]
fn the_list_follows_the_keyboard_and_takes_the_wheel() {
    let mut rig = Rig::open();
    // `hit_rect` is what is visible of the row, so a whole row is a tall one.
    let inside = |rig: &Rig, at: usize| {
        rig.session
            .hit_rect(&format!("launcher-result-{at}"))
            .is_some_and(|row| row.h > 47.5)
    };
    assert!(!inside(&rig, 6), "the seventh result starts below the fold");
    for _ in 0..6 {
        rig.press(Key::Down, None);
    }
    assert!(inside(&rig, 6));

    let _ = rig
        .session
        .scroll_key("launcher-list", -1000.0)
        .expect("scrolls");
    rig.render();
    assert!(
        !inside(&rig, 6),
        "the wheel scrolls without moving the mark"
    );
}
