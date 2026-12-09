//! The Settings window: opened by name, walked by keys, and obeyed.

use triton::surfaces::panel::PanelKind;
use triton::surfaces::panel::quick_settings::QsMessage;
use triton::testing::{BarMode, KeyPress, PanelCommand, SurfaceRole, WorkspaceInfo};
use triton::{BackendMode, IpcCommand, ShellEvent, ShellMessage, SurfaceId, TritonShell};
use triton::{keyboard::Change, keyboard::Choice, keyboard::Keyboard, keyboard::Layout};
use triton::{
    settings::KeyboardMsg, settings::KeyboardPart, settings::OpenList, settings::Page,
    settings::SettingsMsg, settings::ThemeList,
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

/// Settings opens again where it was left, after a restart too, as GNOME's.
#[test]
fn it_opens_on_the_page_last_left() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("config.kdl");
    let mut rig = Rig::new();
    rig.shell.set_prefs_file(file.clone());
    rig.open(None);
    assert_eq!(rig.page(), Page::Appearance, "the first time");
    rig.msg(SettingsMsg::Show(Page::Sound));
    let id = rig.window().expect("window open");
    let _ = rig.shell.on_close_requested(id, rig.session.now());
    rig.open(None);
    assert_eq!(rig.page(), Page::Sound);

    let mut again = Rig::new();
    again.shell.set_prefs_file(file);
    again.open(None);
    assert_eq!(again.page(), Page::Sound, "after a restart");
}

#[test]
fn what_is_chosen_is_obeyed() {
    let mut rig = Rig::new();
    rig.open(None);
    rig.msg(SettingsMsg::BarMode(BarMode::Pinned));
    assert_eq!(rig.shell.state().prefs.bar_mode, BarMode::Pinned);
    rig.msg(SettingsMsg::ReduceMotion(true));
    assert!(rig.shell.state().prefs.reduce_motion);
    rig.msg(SettingsMsg::DoNotDisturb(true));
    assert!(rig.shell.state().inbox.dnd);
}

/// Autohide chosen in Settings shows the bar at once over an empty
/// workspace, without waiting for niri to say anything.
#[test]
fn autohide_chosen_here_follows_the_windows_at_once() {
    let mut rig = Rig::new();
    rig.open(None);
    rig.msg(SettingsMsg::BarMode(BarMode::Pinned));
    let now = rig.session.now();
    let workspace = WorkspaceInfo {
        id: 1,
        idx: 1,
        name: None,
        output: "eDP-1".to_owned(),
        is_active: true,
        is_focused: true,
        is_urgent: false,
        active_window_id: None,
    };
    let _ = rig
        .shell
        .handle_event(ShellEvent::WorkspacesUpdated(vec![workspace]), now);
    let _ = rig
        .shell
        .handle_event(ShellEvent::WindowsUpdated(Vec::new()), now);

    rig.msg(SettingsMsg::BarMode(BarMode::Autohide));
    let bar = rig
        .shell
        .surfaces()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| id.role == SurfaceRole::Bar)
        .expect("bar");
    assert!(rig.shell.bar().is_revealed(bar.output), "nothing covers it");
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
    assert_eq!(rig.page(), Page::Windows);

    assert!(rig.shows("settings-nav-bar", (920, 640)));
    assert!(!rig.shows("settings-back", (920, 640)));
    assert!(rig.shows("settings-back", (600, 500)));
    assert!(!rig.shows("settings-nav-network", (600, 500)));
    rig.msg(SettingsMsg::Browse);
    assert!(rig.shows("settings-nav-network", (600, 500)));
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
        .find(|id| matches!(id.role, SurfaceRole::Panel(_) | SurfaceRole::Popout))
        .expect("panel open");
    let msg = ShellMessage::QuickSettings(QsMessage::Settings);
    let _ = rig.shell.update(panel, msg, now);
    assert!(rig.window().is_some());
    assert!(
        !rig.shell
            .state()
            .panel
            .as_ref()
            .is_some_and(triton::testing::Panel::is_open)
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
    let binds = &rig.shell.state().triton_binds;
    assert!(binds.iter().any(|b| b.key == "Mod+P"));
    assert!(!binds.iter().any(|b| b.key == "Mod+X"));
}

#[test]
fn one_inline_list_is_open_at_a_time_and_none_follows_to_another_page() {
    let mut rig = Rig::new();
    rig.open(Some("appearance"));
    let list = |rig: &Rig| rig.shell.state().settings.as_ref().expect("open").list;
    let cursors = OpenList::Theme(ThemeList::Cursors);
    rig.msg(SettingsMsg::Toggle(cursors));
    assert_eq!(list(&rig), Some(cursors));
    let compose = KeyboardPart::Choice(Choice::Compose);
    rig.msg(SettingsMsg::Keyboard(KeyboardMsg::Open(compose)));
    assert_eq!(list(&rig), Some(OpenList::Keyboard(compose)));
    rig.msg(SettingsMsg::Show(Page::Keyboard));
    assert_eq!(list(&rig), None, "left behind with its page");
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
    assert_eq!(state.settings.as_ref().expect("open").list, None);
    let keyboard = Keyboard::of(&state.input, &state.system_layout);
    assert_eq!(keyboard.layouts.len(), 2);
    assert_eq!(keyboard.chosen(Choice::Compose), "compose:ralt");
    assert_eq!((keyboard.repeat_delay, keyboard.numlock), (300, true));
    assert!(rig.shows("settings-layout-remove-1", (920, 900)));
}

#[test]
fn the_sound_page_meters_the_microphone_only_while_it_is_up() {
    let mut rig = Rig::new();
    rig.open(Some("sound"));
    let watches = |rig: &Rig| {
        rig.shell
            .sent_commands()
            .iter()
            .filter_map(|c| match c {
                Command::WatchMicLevel(on) => Some(*on),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(watches(&rig), [true]);
    let event = ShellEvent::Service(triton_services::Event::MicLevel(70));
    let _ = rig.shell.handle_event(event, rig.session.now());
    let open = rig.shell.state().settings.as_ref().expect("open");
    assert_eq!(open.mic_level, Some(70));
    assert!(rig.shows("settings-balance", (920, 2400)));
    assert!(rig.shows("settings-test-front-left", (920, 2400)));
    assert!(rig.shows("settings-alert-volume", (920, 2400)));

    rig.msg(SettingsMsg::Show(Page::Power));
    assert_eq!(watches(&rig), [true, false]);
    rig.msg(SettingsMsg::Show(Page::Sound));
    assert_eq!(watches(&rig), [true, false, true]);
    let id = rig.window().expect("window open");
    let _ = rig.shell.on_close_requested(id, rig.session.now());
    assert_eq!(watches(&rig), [true, false, true, false]);
}

#[test]
fn over_amplification_raises_the_top_and_brings_it_back_down() {
    let mut rig = Rig::new();
    rig.open(Some("sound"));
    let id = rig.window().expect("window open");
    let now = rig.session.now();
    let _ = rig.shell.update(
        id,
        ShellMessage::QuickSettings(QsMessage::SetVolume(140)),
        now,
    );
    assert_eq!(rig.shell.state().system.audio.volume, 140, "the fake obeys");
    rig.msg(SettingsMsg::OverAmplify(true));
    assert_eq!(rig.shell.state().max_volume(), 150);
    rig.msg(SettingsMsg::OverAmplify(false));
    assert_eq!(rig.shell.state().max_volume(), 100);
    assert_eq!(rig.shell.state().system.audio.volume, 100);
    assert!(rig.shell.sent_commands().contains(&Command::SetVolume(100)));
}

#[test]
fn balance_and_alert_volume_reach_the_sound_system() {
    let mut rig = Rig::new();
    rig.open(Some("sound"));
    rig.msg(SettingsMsg::Service(Command::SetBalance(-30)));
    rig.msg(SettingsMsg::Service(Command::SetAlertVolume(40)));
    let audio = &rig.shell.state().system.audio;
    assert_eq!((audio.balance, audio.alert_volume), (-30, 40));
}

fn network(rig: &mut Rig, msg: triton::settings::NetworkMsg) {
    rig.msg(SettingsMsg::Network(msg));
}

#[test]
fn a_connection_is_set_by_hand_and_saved() {
    use triton::settings::{NetField, NetworkMsg};
    use triton_services::{Family, IpMethod, Metered};
    let mut rig = Rig::new();
    rig.open(Some("network"));
    network(&mut rig, NetworkMsg::Details(Some("neptune".to_owned())));
    assert!(rig.shows("settings-metered", (920, 2400)));
    network(&mut rig, NetworkMsg::Metered(Metered::Yes));
    network(&mut rig, NetworkMsg::Method(Family::V4, IpMethod::Manual));
    for c in "10.0.0.7/8".chars() {
        let key = KeyPress {
            utf8: Some(c.to_string()),
            ..press(Key::Char(c))
        };
        network(
            &mut rig,
            NetworkMsg::Typed(NetField::Address(Family::V4), key),
        );
    }
    network(
        &mut rig,
        NetworkMsg::Typed(NetField::Address(Family::V4), press(Key::Enter)),
    );
    let link = &rig.shell.state().system.network.links[0];
    assert_eq!(link.settings.metered, Metered::Yes);
    assert_eq!(link.settings.ipv4.method, IpMethod::Manual);
    assert_eq!(link.settings.ipv4.address, "10.0.0.7/8");
    let open = rig.shell.state().settings.as_ref().expect("open");
    assert!(open.network.details.is_none(), "saving closes it");
}

#[test]
fn an_address_without_a_prefix_is_not_saved() {
    use triton::settings::NetworkMsg;
    use triton_services::{Family, IpMethod};
    let mut rig = Rig::new();
    rig.open(Some("network"));
    network(&mut rig, NetworkMsg::Details(Some("neptune".to_owned())));
    network(&mut rig, NetworkMsg::Method(Family::V4, IpMethod::Manual));
    network(&mut rig, NetworkMsg::SaveDetails);
    assert!(
        !rig.shell
            .sent_commands()
            .iter()
            .any(|c| matches!(c, Command::SetLink(..)))
    );
    assert!(!rig.shows("settings-link-save", (920, 2400)));
}

#[test]
fn the_proxy_and_a_vpn_file_reach_the_system() {
    use triton::settings::NetworkMsg;
    use triton_services::ProxyMode;
    let mut rig = Rig::new();
    rig.open(Some("network"));
    network(&mut rig, NetworkMsg::ProxyForm);
    network(&mut rig, NetworkMsg::ProxyMode(ProxyMode::Auto));
    assert!(rig.shows("settings-proxy-url", (920, 2400)));
    network(&mut rig, NetworkMsg::SaveProxy);
    let proxy = &rig.shell.state().system.network.proxy;
    assert_eq!(proxy.mode, ProxyMode::Auto);
    assert_eq!(proxy.ignore, ["localhost", "127.0.0.0/8", "::1"], "kept");

    let file = std::path::PathBuf::from("/tmp/office.ovpn");
    network(&mut rig, NetworkMsg::Import(Some(file.clone())));
    assert!(
        rig.shell
            .sent_commands()
            .contains(&Command::ImportVpn(file))
    );
    assert!(
        rig.shell
            .state()
            .system
            .network
            .vpns
            .iter()
            .any(|v| v.name == "office")
    );
}

/// GNOME's Primary Button is one choice for both devices, and the test area
/// tells a double click from two.
#[test]
fn the_primary_button_swaps_both_devices_and_the_test_area_feels_clicks() {
    use triton::pointer::{Device, Hit, Pointer};
    let mut rig = Rig::new();
    rig.open(Some("mouse"));
    rig.msg(SettingsMsg::PrimaryButton(true));
    let input = &rig.shell.state().input;
    assert!(Pointer::of(input, Device::Mouse).left_handed);
    assert!(Pointer::of(input, Device::Touchpad).left_handed);

    let felt = |rig: &Rig| {
        rig.shell
            .state()
            .settings
            .as_ref()
            .and_then(|s| s.pointer_test)
            .map(|(hit, _)| hit)
    };
    rig.msg(SettingsMsg::PointerTest(Hit::Primary));
    assert_eq!(felt(&rig), Some(Hit::Primary));
    rig.msg(SettingsMsg::PointerTest(Hit::Primary));
    assert_eq!(felt(&rig), Some(Hit::Double));
    rig.session.advance(std::time::Duration::from_secs(1));
    rig.msg(SettingsMsg::PointerTest(Hit::Primary));
    assert_eq!(felt(&rig), Some(Hit::Primary), "too slow for a double");
    rig.msg(SettingsMsg::PointerTest(Hit::Scroll));
    assert_eq!(felt(&rig), Some(Hit::Scroll));
}

#[test]
fn the_device_is_renamed_from_about_and_its_versions_are_shown() {
    use triton::settings::{SystemField, SystemMsg};
    let mut rig = Rig::new();
    rig.open(Some("about"));
    assert_eq!(rig.page(), Page::About);
    assert!(rig.shows("settings-Device", (920, 640)));
    let tree = rig.session.tree_json();
    assert!(tree.contains("UM3402YAR.310"), "firmware version");
    assert!(tree.contains("Linux 6.18.0"), "kernel version");

    let typed = |utf8: Option<&str>, key: Key| {
        let mut press = press(key);
        press.utf8 = utf8.map(str::to_owned);
        SettingsMsg::System(SystemMsg::Typed(SystemField::Device, press))
    };
    rig.msg(typed(Some("!"), Key::Char('!')));
    rig.msg(typed(None, Key::Enter));
    let host = rig.shell.state().system.host.clone().expect("host");
    assert_eq!(host.name, "Triton Test Machine!");
    assert_eq!(host.hostname, "triton-test-machine");
}

#[test]
fn automatic_login_is_switched_from_users() {
    let mut rig = Rig::new();
    rig.open(Some("users"));
    assert!(rig.shows("settings-auto-login", (920, 640)));
    rig.msg(SettingsMsg::Service(Command::SetAutoLogin(true)));
    let account = rig.shell.state().system.account.clone().expect("account");
    assert_eq!(account.auto_login, Some(true));
}

#[test]
fn printers_are_watched_while_their_page_is_up_and_can_be_added() {
    let mut rig = Rig::new();
    rig.open(Some("printers"));
    assert_eq!(rig.page(), Page::Printers);
    assert!(
        rig.shell
            .sent_commands()
            .contains(&Command::WatchPrinters(true))
    );
    assert!(rig.shows("settings-printer-pause-Office", (920, 640)));
    assert!(rig.shows("settings-job-cancel-12", (920, 640)));

    rig.msg(SettingsMsg::Service(Command::FindPrinters));
    let uri = "ipp://brother.local:631/ipp/print";
    assert!(rig.shows(&format!("settings-printer-add-{uri}"), (920, 640)));
    rig.msg(SettingsMsg::Service(Command::AddPrinter {
        uri: uri.to_owned(),
        info: "Brother HL-L2350DW".to_owned(),
    }));
    let printers = rig.shell.state().system.printers.clone().expect("cups");
    let names: Vec<_> = printers.list.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Office", "Brother_HL-L2350DW"]);

    rig.open(Some("about"));
    let sent = rig.shell.sent_commands();
    assert_eq!(
        sent.last(),
        Some(&Command::WatchPrinters(false)),
        "{sent:?}"
    );
}

#[test]
fn a_screen_takes_a_color_profile_and_lets_it_go() {
    let mut rig = Rig::new();
    rig.open(Some("displays"));
    assert!(rig.shows("settings-pick-Color profile", (920, 1400)));
    let screen = rig.shell.state().displays[0].name.clone();
    let path = std::path::PathBuf::from("/usr/share/color/icc/colord/Bluish.icc");
    rig.msg(SettingsMsg::ColorProfile(
        screen.clone(),
        Some(path.clone()),
    ));
    assert_eq!(rig.shell.state().color_profiles.get(&screen), Some(&path));
    let told = Command::SetColorProfiles(vec![(screen.clone(), path)]);
    assert!(rig.shell.sent_commands().contains(&told));

    rig.msg(SettingsMsg::ColorProfile(screen, None));
    assert!(rig.shell.state().color_profiles.is_empty());
    let cleared = Command::SetColorProfiles(Vec::new());
    assert_eq!(rig.shell.sent_commands().last(), Some(&cleared));
}

#[test]
fn the_built_in_screen_orientation_is_the_sensors_while_it_auto_rotates() {
    use triton_services::{Event, Orientation, Update};
    let mut rig = Rig::new();
    rig.open(Some("displays"));
    let held = Update::Orientation(Some(Orientation::LeftUp));
    let _ = rig
        .shell
        .handle_event(ShellEvent::Service(Event::Update(held)), rig.session.now());
    let tap = |rig: &mut Rig| {
        assert!(rig.shows("settings-pick-Orientation", (920, 640)));
        rig.session
            .tap_key("settings-pick-Orientation")
            .unwrap_or_default()
    };
    assert!(
        tap(&mut rig).is_empty(),
        "greyed out while the sensor turns it"
    );

    rig.shell.state_mut().prefs.rotation_lock = true;
    assert!(
        !tap(&mut rig).is_empty(),
        "a choice again once rotation is locked"
    );
}

#[test]
fn desktop_settings_and_the_proxy_go_through_the_services() {
    let mut rig = Rig::new();
    rig.open(Some("network"));
    assert!(rig.shell.sent_commands().contains(&Command::ReadProxy));

    rig.msg(SettingsMsg::MiddlePaste(false));
    rig.msg(SettingsMsg::TwelveHour(true));
    let set = |key: &str, value: &str| Command::SetDesktopSetting {
        schema: "org.gnome.desktop.interface".into(),
        key: key.into(),
        value: value.into(),
    };
    let sent = rig.shell.sent_commands();
    assert!(
        sent.contains(&set("gtk-enable-primary-paste", "false")),
        "{sent:?}"
    );
    assert!(sent.contains(&set("clock-format", "12h")), "{sent:?}");
}

#[test]
fn a_power_profile_row_is_picked_by_a_click_anywhere_on_it() {
    use triton_services::PowerProfile;
    let mut rig = Rig::new();
    rig.open(Some("power"));
    let id = rig.window().expect("window open");
    let key = triton_engine::NodeKey::named("settings-profile-Performance");
    rig.session
        .render_surface(&mut rig.shell, id, SurfaceSize::Fixed(920, 640));
    rig.session.scroll_into_view(key);
    rig.session
        .render_surface(&mut rig.shell, id, SurfaceSize::Fixed(920, 640));
    let sent = rig.session.tap_node(key).expect("the row is a target");
    assert_eq!(
        sent,
        vec![ShellMessage::Settings(SettingsMsg::PowerProfile(
            PowerProfile::Performance
        ))]
    );
}
