//! The Settings window: opened by name, walked by keys, and obeyed.

use triton::keyboard::{Change, Choice, Keyboard, Layout};
use triton::panel::PanelKind;
use triton::panel::quick_settings::QsMessage;
use triton::settings::{KeyboardMsg, KeyboardPart, Page, SettingsMsg};
use triton::{
    BackendMode, BarMode, IpcCommand, KeyPress, PanelCommand, ShellEvent, ShellMessage, SurfaceId,
    SurfaceRole, TritonShell,
};
use triton_engine::{HeadlessSession, Key, ShellApp, SurfaceSize};
use triton_services::Command;

struct Rig {
    shell: TritonShell,
    session: HeadlessSession<ShellMessage>,
}

impl Rig {
    fn new() -> Self {
        Self {
            shell: TritonShell::new(BackendMode::Fake),
            session: HeadlessSession::new((920.0, 640.0), 1.0),
        }
    }

    fn open(&mut self, page: Option<&str>) {
        let (reply, _rx) = std::sync::mpsc::channel();
        let command = IpcCommand::Settings {
            page: page.map(str::to_owned),
        };
        let event = ShellEvent::Ipc { command, reply };
        let _ = self.shell.handle_event(event, self.session.now());
    }

    fn window(&self) -> Option<SurfaceId> {
        self.shell
            .surfaces()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| id.role == SurfaceRole::Settings)
    }

    fn msg(&mut self, msg: SettingsMsg) {
        let id = self.window().expect("window open");
        let msg = ShellMessage::Settings(msg);
        let _ = self.shell.update(id, msg, self.session.now());
    }

    fn page(&self) -> Page {
        self.shell.state().settings.as_ref().expect("open").page
    }

    /// Whether `key` is on screen at this size.
    fn shows(&mut self, key: &str, size: (u32, u32)) -> bool {
        let id = self.window().expect("window open");
        self.session.set_size((size.0 as f32, size.1 as f32));
        let sizing = SurfaceSize::Fixed(size.0, size.1);
        self.session.render_surface(&mut self.shell, id, sizing);
        self.session
            .hit_rect_key(triton_engine::NodeKey::named(key))
            .is_some()
    }
}

fn press(key: Key) -> KeyPress {
    KeyPress {
        key,
        utf8: None,
        ctrl: false,
        shift: false,
    }
}

#[test]
fn it_opens_on_the_named_page_and_closes_when_asked() {
    let mut rig = Rig::new();
    rig.open(Some("bar"));
    assert_eq!(rig.page(), Page::Bar);
    rig.open(None);
    assert_eq!(rig.page(), Page::Bar, "left where it was");
    let status = rig.shell.status_snapshot();
    assert!(status.active_surfaces.iter().any(|s| s.role == "settings"));

    let id = rig.window().expect("window open");
    let _ = rig.shell.on_close_requested(id, rig.session.now());
    assert_eq!(rig.window(), None);
}

#[test]
fn what_is_chosen_is_obeyed() {
    let mut rig = Rig::new();
    rig.open(None);
    rig.msg(SettingsMsg::BarMode(BarMode::Pinned));
    assert_eq!(rig.shell.state().bar_mode, BarMode::Pinned);
    rig.msg(SettingsMsg::ReduceMotion(true));
    assert!(rig.shell.state().reduce_motion);
    rig.msg(SettingsMsg::DoNotDisturb(true));
    assert!(rig.shell.state().inbox.dnd);
}

#[test]
fn the_network_page_scans_as_it_opens() {
    let mut rig = Rig::new();
    rig.open(Some("network"));
    assert!(rig.shell.sent_commands().contains(&Command::ScanWifi));
}

#[test]
fn keys_walk_the_pages_and_a_narrow_window_takes_turns() {
    let mut rig = Rig::new();
    rig.open(None);
    rig.msg(SettingsMsg::Key(press(Key::Down), false));
    assert_eq!(rig.page(), Page::Bar);

    assert!(rig.shows("settings-nav-bar", (920, 640)));
    assert!(!rig.shows("settings-back", (920, 640)));
    assert!(rig.shows("settings-back", (600, 500)));
    assert!(!rig.shows("settings-nav-bar", (600, 500)));
    rig.msg(SettingsMsg::Browse);
    assert!(rig.shows("settings-nav-bar", (600, 500)));
}

#[test]
fn quick_settings_leads_to_it() {
    let mut rig = Rig::new();
    let (reply, _rx) = std::sync::mpsc::channel();
    let command = IpcCommand::Panel {
        panel: PanelKind::QuickSettings,
        action: PanelCommand::Show,
        output: None,
    };
    let now = rig.session.now();
    let _ = rig
        .shell
        .handle_event(ShellEvent::Ipc { command, reply }, now);
    let panel = rig
        .shell
        .surfaces()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| matches!(id.role, SurfaceRole::Panel(_)))
        .expect("panel open");
    let msg = ShellMessage::QuickSettings(QsMessage::Settings);
    let _ = rig.shell.update(panel, msg, now);
    assert!(rig.window().is_some());
    assert!(
        !rig.shell
            .state()
            .panel
            .as_ref()
            .is_some_and(triton::Panel::is_open)
    );
}

#[test]
fn new_keys_are_recorded_with_niri_held_off() {
    use triton::settings::ShortcutMsg;
    use triton_engine::{AppCommand, Chord, Modifiers};

    let mut rig = Rig::new();
    rig.open(Some("shortcuts"));
    let id = rig.window().expect("window open");
    let msg = SettingsMsg::Shortcut(ShortcutMsg::Move("Super+X".to_owned()));
    let msg = ShellMessage::Settings(msg);
    let cmds = rig.shell.update(id, msg, rig.session.now());
    assert!(cmds.contains(&AppCommand::RecordShortcut(Some(id))));

    let chord = Chord {
        key: "p".to_owned(),
        modifiers: Modifiers {
            logo: true,
            ..Modifiers::default()
        },
    };
    let cmds = rig.shell.on_chord(id, &chord, rig.session.now());
    assert!(cmds.contains(&AppCommand::RecordShortcut(None)));
    let yours = &rig.shell.state().bind_changes.yours;
    assert_eq!(yours.len(), 1);
    assert_eq!(yours[0].key, "Super+P");
}

#[test]
fn keyboard_changes_are_kept_and_a_pick_closes_its_list() {
    let mut rig = Rig::new();
    rig.open(Some("keyboard"));
    let compose = KeyboardPart::Choice(Choice::Compose);
    rig.msg(SettingsMsg::Keyboard(KeyboardMsg::Open(compose)));
    for change in [
        Change::Option(Choice::Compose, "compose:ralt"),
        Change::Add(Layout::new("de", "")),
        Change::RepeatDelay(300),
        Change::NumLock(true),
    ] {
        rig.msg(SettingsMsg::Keyboard(KeyboardMsg::Change(change)));
    }
    let state = rig.shell.state();
    assert_eq!(state.settings.as_ref().expect("open").keyboard.open, None);
    let keyboard = Keyboard::of(&state.input, &state.system_layout);
    assert_eq!(keyboard.layouts.len(), 2);
    assert_eq!(keyboard.chosen(Choice::Compose), "compose:ralt");
    assert_eq!((keyboard.repeat_delay, keyboard.numlock), (300, true));
    assert!(rig.shows("settings-layout-remove-1", (920, 900)));
}
