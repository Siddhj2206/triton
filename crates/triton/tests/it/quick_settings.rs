//! Quick Settings on its popover host, driven through `HeadlessSession` at the
//! `TritonShell` seam: open, interact, drill into pages, dismiss, unmount.

use std::time::Duration;

use triton::testing::{Page, PanelCommand, PanelKind, PanelView, SurfaceRole};
use triton::{BackendMode, ShellEvent, ShellMessage, SurfaceId, TritonShell};
use triton_engine::{
    HeadlessSession, InputEvent, Key, NodeKey, ShellApp, SurfaceKeyboard, SurfaceSize, SurfaceSpec,
};
use triton_services::{Command, Event, Idle, LinkState, PowerProfile, Secret, Update, fake};

type Session = HeadlessSession<ShellMessage>;

const ROLE: SurfaceRole = SurfaceRole::Popout;

struct Rig {
    shell: TritonShell,
    session: Session,
}

impl Rig {
    fn new() -> Self {
        Self {
            shell: TritonShell::new(BackendMode::Fake),
            session: Session::new((1920.0, 1080.0), 1.0),
        }
    }

    fn open() -> Self {
        let mut rig = Self::new();
        rig.command(PanelCommand::Show);
        rig.render();
        rig
    }

    fn event(&mut self, event: ShellEvent) {
        let now = self.session.now();
        let _ = self.shell.handle_event(event, now);
    }

    fn command(&mut self, action: PanelCommand) {
        self.event(ShellEvent::Panel {
            kind: PanelKind::QuickSettings,
            action,
            output: None,
        });
    }

    fn update(&mut self, update: Update) {
        self.event(ShellEvent::Service(Event::Update(update)));
    }

    fn panel(&self) -> Option<(SurfaceId, SurfaceSpec)> {
        self.shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == ROLE)
    }

    /// Render a settled frame of the panel.
    fn render(&mut self) {
        // Twice: the first frame starts the entrance animations.
        for _ in 0..2 {
            self.session.advance(Duration::from_secs(1));
            // A dismissed panel has no frame left to look at.
            let Some((id, spec)) = self.panel() else {
                return;
            };
            self.session
                .render_surface(&mut self.shell, id, spec.sizing);
        }
    }

    fn deliver(&mut self, messages: Vec<ShellMessage>) {
        if messages.is_empty() {
            return;
        }
        let (id, _) = self.panel().expect("panel mounted");
        for message in messages {
            let _ = self.shell.update(id, message, self.session.now());
        }
    }

    fn tap_node(&mut self, key: NodeKey) {
        let messages = self
            .session
            .tap_node(key)
            .unwrap_or_else(|err| panic!("{key:?}: {err}"));
        self.deliver(messages);
        self.render();
    }

    /// Tap the node keyed `key` and redraw.
    fn tap(&mut self, key: &str) {
        let messages = self
            .session
            .tap_key(key)
            .unwrap_or_else(|err| panic!("{key}: {err}"));
        self.deliver(messages);
        self.render();
    }

    fn press(&mut self, key: Key, utf8: Option<&str>) {
        let messages = self.session.send_key(key, utf8);
        self.deliver(messages);
        self.render();
    }

    fn type_text(&mut self, value: &str) {
        for c in value.chars() {
            self.press(Key::Char(c), Some(&c.to_string()));
        }
    }

    fn click_at(&mut self, x: f32, y: f32) {
        let mut messages = self
            .session
            .dispatch(&InputEvent::PointerDown { x, y, button: 272 });
        messages.extend(
            self.session
                .dispatch(&InputEvent::PointerUp { x, y, button: 272 }),
        );
        self.deliver(messages);
    }

    /// Open the sub-page behind the chevron of the tile keyed `tile`.
    fn drill(&mut self, tile: &str) {
        let rect = self.session.hit_rect(tile).expect(tile);
        self.click_at(rect.x + rect.w - 22.0, rect.y + rect.h * 0.5);
        self.render();
    }

    fn is_open(&self) -> bool {
        self.panel()
            .is_some_and(|(_, spec)| spec.keyboard == SurfaceKeyboard::Exclusive)
    }

    fn page(&self) -> Page {
        match &self.shell.state().panel.as_ref().expect("panel").view {
            PanelView::QuickSettings(view) => view.page,
            _ => panic!("not quick settings"),
        }
    }

    fn joining(&self) -> Option<String> {
        match &self.shell.state().panel.as_ref()?.view {
            PanelView::QuickSettings(view) => view.join.as_ref().map(|j| j.ssid.clone()),
            _ => None,
        }
    }

    fn sent(&self) -> &[Command] {
        self.shell.sent_commands()
    }

    fn link(&self, ssid: &str) -> LinkState {
        self.shell
            .state()
            .system
            .network
            .access_points
            .iter()
            .find(|ap| ap.ssid == ssid)
            .expect("known network")
            .state
    }

    fn tree(&mut self) -> String {
        self.render();
        self.session.tree_json()
    }
}

#[test]
fn open_panel_takes_the_whole_output_and_the_keyboard() {
    let rig = Rig::open();
    let (_, spec) = rig.panel().expect("panel mounted");
    assert_eq!(spec.sizing, SurfaceSize::Stretch);
    assert_eq!(spec.keyboard, SurfaceKeyboard::Exclusive);
    assert!(
        spec.shaped_input,
        "all but the bar's strip reaches the panel"
    );
    assert_eq!(spec.exclusive_zone, -1, "placed from the true screen edge");
    assert_eq!(spec.namespace, "triton-popout");
}

#[test]
fn bar_status_pill_toggles_the_panel() {
    let mut rig = Rig::new();
    let (bar, _) = rig
        .shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("bar");
    let now = rig.session.now();
    let _ = rig.shell.update(bar, ShellMessage::StatusPillClicked, now);
    assert!(rig.is_open());
    let _ = rig.shell.update(bar, ShellMessage::StatusPillClicked, now);
    assert!(!rig.is_open());
}

#[test]
fn escape_and_outside_click_dismiss_but_clicks_inside_do_not() {
    let mut rig = Rig::open();
    // Bare panel area, between the title and the power button.
    rig.click_at(1720.0, 64.0);
    assert!(rig.is_open(), "a click on the panel keeps it open");

    rig.click_at(400.0, 600.0);
    assert!(!rig.is_open(), "a click outside dismisses");

    let mut rig = Rig::open();
    rig.press(Key::Escape, None);
    assert!(!rig.is_open(), "Esc dismisses");
}

#[test]
fn the_power_button_opens_the_power_menu() {
    let mut rig = Rig::open();
    // The panel is replaced, so there is no frame of it to redraw.
    let messages = rig.session.tap_key("qs-power").expect("power button");
    rig.deliver(messages);
    let panel = rig.shell.state().panel.as_ref().expect("panel");
    assert!(matches!(
        panel.view,
        triton::testing::PanelView::PowerMenu(_)
    ));
}

#[test]
fn tiles_toggle_their_hardware() {
    let mut rig = Rig::open();
    for tile in ["qs-wifi", "qs-bluetooth", "qs-sound", "qs-night"] {
        rig.tap(tile);
    }
    let system = &rig.shell.state().system;
    assert!(!system.network.wifi_enabled);
    assert!(system.bluetooth.powered);
    assert!(system.audio.muted);
    assert_eq!(system.night_light, Some(true));
    assert!(rig.is_open());
    for expected in [
        Command::SetWifi(false),
        Command::SetBluetooth(true),
        Command::SetMuted(true),
        Command::SetNightLight(true),
    ] {
        assert!(rig.sent().contains(&expected), "{expected:?}");
    }
    assert!(
        rig.shell.state().osd.is_none(),
        "the panel shows it already"
    );
}

#[test]
fn power_mode_and_caffeinate_tiles() {
    let mut rig = Rig::open();
    rig.tap("qs-power-mode");
    rig.drill("qs-power-mode");
    rig.tap("qs-profile-performance");
    for profile in [PowerProfile::PowerSaver, PowerProfile::Performance] {
        let command = Command::SetPowerProfile(profile);
        assert!(rig.sent().contains(&command), "{command:?}");
    }
    rig.press(Key::Escape, None);

    rig.tap("qs-caffeinate");
    assert!(rig.shell.state().prefs.keep_awake.on());
    let before = rig.sent().len();
    rig.event(ShellEvent::Service(Event::Idle(Idle::Waited(5))));
    assert_eq!(rig.sent().len(), before, "nothing dims, locks or suspends");
    // Its page sets a time from one row of presets, and shows the one running.
    rig.drill("qs-caffeinate");
    let preset = |i: usize| NodeKey::named("qs-awake-for").child(("seg cell", i));
    rig.tap_node(preset(2));
    assert!(matches!(
        rig.shell.state().prefs.keep_awake,
        triton::prefs::Timed::Until(_)
    ));
    assert_eq!(rig.shell.state().keep_awake_chosen, Some(60));
    // The last one is until turned off.
    rig.tap_node(preset(6));
    assert_eq!(rig.shell.state().prefs.keep_awake, triton::prefs::Timed::On);
    // Every preset and the lid row fit on the card.
    for i in 0..7 {
        let cell = rig.session.hit_rect_key(preset(i)).expect("preset shown");
        let card = rig
            .session
            .hit_rect("qs-page-caffeinate")
            .expect("page shown");
        assert!(cell.x + cell.w <= card.x + card.w + 0.5, "preset {i} fits");
    }
    assert!(rig.session.hit_rect("qs-awake-lid").is_some());
}

#[test]
fn dark_mode_airplane_and_vpn_tiles() {
    let mut rig = Rig::open();
    let before = rig.shell.state().theme.variant;
    rig.tap("qs-dark");
    assert_ne!(rig.shell.state().theme.variant, before);

    let vpn = rig.shell.state().system.network.vpns[0].id.clone();
    rig.tap("qs-vpn");
    rig.tap("qs-vpn");
    rig.tap("qs-airplane");
    for expected in [
        Command::SetVpn(vpn.clone(), true),
        Command::SetVpn(vpn, false),
        Command::SetAirplane(true),
    ] {
        assert!(rig.sent().contains(&expected), "{expected:?}");
    }
    assert_eq!(rig.shell.state().system.airplane, Some(true));
    assert!(!rig.shell.state().system.network.wifi_enabled);
    assert!(rig.is_open());
}

#[test]
fn keyboard_light_and_monitor_sliders() {
    let mut rig = Rig::open();
    let monitor = triton_services::Monitor {
        bus: 5,
        name: "Desk".to_owned(),
        percent: 40,
    };
    rig.update(Update::Monitors(vec![monitor]));
    rig.render();
    for key in ["qs-monitor-5", "qs-keyboard-light"] {
        let track = rig.session.hit_rect(key).expect(key);
        rig.click_at(track.x + track.w * 0.98, track.y + track.h * 0.5);
        rig.render();
    }
    assert!(
        rig.sent()
            .iter()
            .any(|c| matches!(c, Command::SetMonitorBrightness(5, level) if *level > 90))
    );
    assert!(rig.sent().contains(&Command::SetKeyboardLight(3)));
}

#[test]
fn volume_slider_sets_level_and_unmutes() {
    let mut rig = Rig::open();
    rig.tap("qs-sound");
    let track = rig.session.hit_rect("qs-volume").expect("volume slider");
    rig.click_at(track.x + track.w * 0.25, track.y + track.h * 0.5);
    assert_eq!(rig.shell.state().system.audio.volume, 25);
    assert!(!rig.shell.state().system.audio.muted);
}

#[test]
fn controls_without_hardware_are_not_shown() {
    let mut rig = Rig::open();
    let mut system = fake::state();
    system.bluetooth.present = false;
    system.audio.available = false;
    rig.update(Update::Bluetooth(system.bluetooth));
    rig.update(Update::Audio(system.audio));
    rig.update(Update::Brightness(None));
    rig.update(Update::NightLight(None));
    rig.update(Update::Airplane(None));
    let mut network = system.network;
    network.vpns.clear();
    rig.update(Update::Network(Box::new(network)));
    rig.render();
    for key in [
        "qs-bluetooth",
        "qs-sound",
        "qs-night",
        "qs-vpn",
        "qs-airplane",
        "qs-brightness",
        "qs-volume",
    ] {
        assert!(rig.session.hit_rect(key).is_none(), "{key}");
    }
    assert!(rig.session.hit_rect("qs-wifi").is_some());
}

#[test]
fn saved_and_open_networks_connect_at_once() {
    let mut rig = Rig::open();
    rig.drill("qs-wifi");
    assert_eq!(rig.page(), Page::Wifi);
    assert!(rig.sent().contains(&Command::ScanWifi), "entry scans");

    rig.tap("qs-net-Proteus");
    assert_eq!(rig.joining(), None);
    assert_eq!(rig.link("Proteus"), LinkState::Connected);

    rig.tap("qs-disconnect");
    assert_eq!(rig.link("Proteus"), LinkState::Idle);
}

#[test]
fn secured_network_asks_for_a_password_and_reports_a_wrong_one() {
    let mut rig = Rig::open();
    rig.drill("qs-wifi");
    rig.tap("qs-net-Nereid");
    assert_eq!(rig.joining().as_deref(), Some("Nereid"));
    assert_eq!(rig.link("Nereid"), LinkState::Idle);

    rig.tap("qs-wifi-password");
    rig.type_text("nope");
    rig.press(Key::Enter, None);
    assert!(rig.sent().contains(&Command::ConnectWifi {
        ssid: "Nereid".to_owned(),
        password: Some(Secret::new("nope")),
    }));
    assert!(rig.tree().contains("Wrong password"));
    assert_eq!(rig.joining().as_deref(), Some("Nereid"), "prompt stays");

    for _ in 0..4 {
        rig.press(Key::BackSpace, None);
    }
    rig.type_text(fake::FAKE_PASSWORD);
    rig.press(Key::Enter, None);
    assert_eq!(rig.link("Nereid"), LinkState::Connected);
    assert_eq!(rig.joining(), None, "prompt closes once connected");
}

#[test]
fn the_typed_password_is_masked_and_never_in_the_tree() {
    let mut rig = Rig::open();
    rig.drill("qs-wifi");
    rig.tap("qs-net-Nereid");
    rig.tap("qs-wifi-password");
    rig.type_text("hunter22");
    assert!(!rig.tree().contains("hunter22"));
    assert!(!format!("{:?}", rig.sent()).contains("hunter22"));
}

#[test]
fn escape_steps_back_before_it_dismisses() {
    let mut rig = Rig::open();
    rig.drill("qs-wifi");
    rig.tap("qs-net-Nereid");
    rig.tap("qs-wifi-password");
    rig.press(Key::Escape, None);
    assert_eq!(rig.joining(), None, "first the prompt");
    assert_eq!(rig.page(), Page::Wifi);

    rig.press(Key::Escape, None);
    assert_eq!(rig.page(), Page::Main, "then the page");
    assert!(rig.is_open());

    rig.press(Key::Escape, None);
    assert!(!rig.is_open(), "then the panel");
}

#[test]
fn forgetting_a_network_makes_it_ask_again() {
    let mut rig = Rig::open();
    rig.drill("qs-wifi");
    rig.tap("qs-forget-Neptune");
    assert!(rig.sent().contains(&Command::ForgetWifi {
        ssid: "Neptune".to_owned()
    }));
}

#[test]
fn a_network_still_joining_can_be_stopped_and_kept_from_joining() {
    let mut rig = Rig::open();
    rig.drill("qs-wifi");
    let mut network = rig.shell.state().system.network.clone();
    for ap in &mut network.access_points {
        ap.state = if ap.ssid == "Proteus" {
            LinkState::Connecting
        } else {
            LinkState::Idle
        };
    }
    rig.update(Update::Network(Box::new(network)));
    assert!(rig.tree().contains("Stop"));

    rig.tap("qs-wifi-auto-Proteus");
    assert!(rig.sent().contains(&Command::SetAutoconnect {
        ssid: "Proteus".to_owned(),
        on: false,
    }));
    rig.tap("qs-disconnect");
    assert!(rig.sent().contains(&Command::DisconnectWifi));
    assert_eq!(rig.link("Proteus"), LinkState::Idle);
}

#[test]
fn a_saved_network_out_of_use_opens_its_settings_without_joining() {
    let mut rig = Rig::open();
    rig.drill("qs-wifi");
    assert!(rig.session.hit_rect("qs-wifi-auto-Proteus").is_none());

    rig.tap("qs-net-options-Proteus");
    assert_eq!(rig.link("Proteus"), LinkState::Idle, "not joined");
    rig.tap("qs-wifi-auto-Proteus");
    assert!(rig.sent().contains(&Command::SetAutoconnect {
        ssid: "Proteus".to_owned(),
        on: false,
    }));
    assert!(rig.tree().contains("Not automatic"));

    rig.tap("qs-net-options-Proteus");
    rig.render();
    assert!(
        rig.session.hit_rect("qs-wifi-auto-Proteus").is_none(),
        "closes"
    );
    // Unsaved networks have nothing to set.
    assert!(rig.session.hit_rect("qs-net-options-Nereid").is_none());
}

#[test]
fn wifi_off_explains_itself() {
    let mut rig = Rig::open();
    rig.drill("qs-wifi");
    rig.tap("qs-wifi-switch");
    assert!(rig.tree().contains("Wi-Fi is off"));
}

#[test]
fn bluetooth_page_discovers_only_while_shown() {
    let mut rig = Rig::open();
    rig.tap("qs-bluetooth");
    rig.drill("qs-bluetooth");
    assert!(rig.sent().contains(&Command::SetDiscovery(true)));
    let device = rig.shell.state().system.bluetooth.devices[0].id.clone();
    rig.tap(&format!("qs-device-{device}"));
    assert!(rig.sent().contains(&Command::ConnectDevice(device)));

    rig.tap("qs-back");
    assert_eq!(rig.sent().last(), Some(&Command::SetDiscovery(false)));
}

#[test]
fn closing_the_panel_stops_discovery() {
    let mut rig = Rig::open();
    rig.tap("qs-bluetooth");
    rig.drill("qs-bluetooth");
    rig.command(PanelCommand::Hide);
    assert_eq!(rig.sent().last(), Some(&Command::SetDiscovery(false)));
}

#[test]
fn sound_page_switches_output_and_mutes_the_microphone() {
    let mut rig = Rig::open();
    rig.drill("qs-sound");
    let other = rig
        .shell
        .state()
        .system
        .audio
        .outputs
        .iter()
        .find(|d| !d.is_default)
        .expect("second output")
        .id
        .clone();
    rig.tap(&format!("qs-output-{other}"));
    let output = rig.shell.state().system.audio.default_output();
    assert_eq!(output.map(|d| d.id.clone()), Some(other));

    rig.tap("qs-mic-mute");
    assert!(rig.shell.state().system.audio.mic_muted);
}

#[test]
fn outside_changes_raise_the_osd_only_while_the_panel_is_closed() {
    let mut rig = Rig::new();
    rig.update(Update::Brightness(Some(30)));
    assert!(rig.shell.state().osd.is_some());

    let mut rig = Rig::open();
    rig.update(Update::Brightness(Some(30)));
    assert!(rig.shell.state().osd.is_none());
}

#[test]
fn dismissed_panel_lingers_while_it_leaves() {
    let mut rig = Rig::open();
    let (id, spec) = rig.panel().expect("panel mounted");
    assert!(spec.linger, "the engine keeps it for the exit");
    rig.command(PanelCommand::Hide);
    assert!(rig.panel().is_none(), "dropped from the list at once");

    rig.session.render_surface(&mut rig.shell, id, spec.sizing);
    assert!(rig.session.has_mounted_presence());
    for _ in 0..20 {
        rig.session.advance(Duration::from_millis(100));
        rig.session.render_surface(&mut rig.shell, id, spec.sizing);
    }
    assert!(!rig.session.has_mounted_presence(), "the exit settles");
    let _ = rig.shell.on_surface_removed(id, rig.session.now());
    assert!(rig.shell.state().panel.is_none());
}

#[test]
fn a_bluetooth_device_is_trusted_its_codec_picked_and_forgotten() {
    let mut rig = Rig::open();
    rig.tap("qs-bluetooth");
    rig.drill("qs-bluetooth");
    rig.tap("qs-device-buds");
    rig.tap("qs-device-more-buds");
    assert!(rig.tree().contains("Music · AAC"));
    rig.tap("qs-device-trust");
    rig.tap("qs-profile-headset-head-unit-msbc");
    rig.tap("qs-device-forget");
    let sent = rig.sent();
    for expected in [
        Command::TrustDevice("buds".to_owned(), false),
        Command::SetCardProfile {
            card: "bluez_card.00_1A_7D_DA_71_48".to_owned(),
            profile: "headset-head-unit-msbc".to_owned(),
        },
        Command::ForgetDevice("buds".to_owned()),
    ] {
        assert!(sent.contains(&expected), "{expected:?}");
    }
    // Back on the list, without the forgotten one.
    assert!(!rig.tree().contains("Pixel Buds"));
}

#[test]
fn the_output_port_and_card_profile_can_be_chosen() {
    let mut rig = Rig::open();
    rig.drill("qs-sound");
    let rect = rig.session.hit_rect("qs-output-port").expect("ports");
    rig.click_at(rect.x + rect.w * 0.75, rect.y + rect.h * 0.5);
    rig.tap("qs-profile-pro-audio");
    let sent = rig.sent();
    assert!(sent.contains(&Command::SetPort {
        input: false,
        device: "speakers".to_owned(),
        port: "headphones".to_owned(),
    }));
    assert!(sent.contains(&Command::SetCardProfile {
        card: "pci".to_owned(),
        profile: "pro-audio".to_owned(),
    }));
}

#[test]
fn the_network_in_use_can_be_shared_kept_from_joining_and_tethered() {
    let mut rig = Rig::open();
    rig.drill("qs-wifi");
    assert!(
        rig.tree()
            .contains("5 GHz · 866 Mb/s · WPA2 · 192.168.1.20")
    );
    rig.tap("qs-wifi-auto-Neptune");
    rig.tap("qs-wifi-share-Neptune");
    assert!(rig.tree().contains("Password: correct horse"));
    rig.tap("qs-share-done");
    assert!(rig.shell.state().system.wifi_share.is_none(), "not kept");
    rig.tap("qs-hotspot");
    for expected in [
        Command::SetAutoconnect {
            ssid: "Neptune".to_owned(),
            on: false,
        },
        Command::ShareWifi(Some("Neptune".to_owned())),
        Command::ShareWifi(None),
        Command::SetHotspot(true),
    ] {
        assert!(rig.sent().contains(&expected), "{expected:?}");
    }
    assert!(rig.tree().contains("Sharing this connection"));
}

#[test]
fn a_login_page_is_offered_when_the_network_asks_for_one() {
    let mut rig = Rig::open();
    let mut network = rig.shell.state().system.network.clone();
    network.portal = true;
    network.portal_uri = Some("http://check.example/".to_owned());
    rig.update(Update::Network(Box::new(network)));
    rig.drill("qs-wifi");
    rig.tap("qs-wifi-portal");
    assert!(!rig.is_open(), "the panel steps aside for the browser");
}

#[test]
fn a_reading_tile_turns_the_popout_into_its_graph() {
    let mut rig = Rig::new();
    rig.shell.state_mut().prefs.qs_tiles =
        triton::surfaces::panel::quick_settings::Tiles::parse("memory processor dark-mode");
    // Nothing else shows the readings, so the tiles start the watch.
    rig.shell.state_mut().prefs.bar_stats = triton::state::BarStats {
        cpu: false,
        cpu_temp: false,
        memory: false,
        gpu: false,
        network: false,
        disk: false,
    };
    rig.command(PanelCommand::Show);
    rig.command(PanelCommand::Hide);
    assert!(rig.sent().contains(&Command::WatchStats(false)));
    rig.command(PanelCommand::Show);
    rig.render();
    assert_eq!(rig.sent().last(), Some(&Command::WatchStats(true)));
    assert!(rig.session.hit_rect("qs-wifi").is_none());
    rig.tap("qs-reading-cpu");
    let panel = rig.shell.state().panel.as_ref().expect("open");
    assert_eq!(panel.kind(), PanelKind::Stats);
    assert_eq!(
        rig.shell.state().stats_view().map(|v| v.device),
        Some(triton::monitor::Device::Cpu)
    );
}
