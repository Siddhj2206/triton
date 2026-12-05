//! Quick Settings: toggles and levels, with sub-pages for Wi-Fi,
//! Bluetooth and sound.
//!
//! Only controls that do something are shown: a tile or
//! row exists only when the matching hardware or service does.

mod layout;
mod pages;

pub use layout::{TileId, Tiles};

pub(crate) use pages::{Host, bluetooth_content, signal_icon, sound_content, wifi_content};

use crate::metric::quick_settings as m;
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Edges, Element, NodeKey, ViewContext, box_, col, icon, row, text};
use triton_kit::Theme;
use triton_kit::{
    ButtonSize, ButtonTone, IconButton, SliderOptions, SliderSurface, TextInputAction,
    TextInputState, ToggleTile, icon_button, slider, toggle_tile,
};
use triton_services::{Command, LinkState, PowerProfile, Secret, SystemState, WifiSecurity};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::monitor::Device;
use crate::shell::ShellMessage;
use crate::state::{BarStats, ShellState};
use triton_design::color::Variant;

/// Which page of the panel is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Main,
    Wifi,
    Bluetooth,
    Sound,
    Power,
    Caffeinate,
    Vpn,
}

/// The password prompt for a secured network that is not saved yet.
#[derive(Debug, Clone)]
pub struct Join {
    pub ssid: String,
    /// The user name, for an enterprise network.
    pub identity: Option<TextInputState>,
    pub input: TextInputState,
    pub revealed: bool,
    /// A password was sent and the answer is pending.
    pub submitted: bool,
    /// Rejected attempts, which replays the shake.
    pub failures: u64,
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub page: Page,
    pub join: Option<Join>,
    /// The Bluetooth device shown at length.
    pub device: Option<String>,
    /// A network's QR code was asked for and is shown when it arrives.
    pub sharing: bool,
    /// The saved network whose settings are open, though it is not in use.
    pub network: Option<String>,
}

/// Interaction messages from the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QsMessage {
    Show(Page),
    /// Open the power menu.
    Power,
    /// Open the Settings window.
    Settings,
    ToggleWifi,
    ToggleBluetooth,
    ToggleMute,
    ToggleNightLight,
    ToggleDarkMode,
    ToggleAirplane,
    /// Follow the accelerometer, or keep the screen as it is.
    ToggleAutoRotate,
    /// Off if one is on, else the first.
    ToggleVpn,
    SelectVpn(String),
    /// Between balanced and saving power.
    TogglePowerMode,
    SelectPowerProfile(PowerProfile),
    ToggleKeepAwake,
    /// Caffeinate for this many minutes, or until turned off for none.
    KeepAwakeFor(u32),
    KeepAwakeLid(bool),
    SetBrightness(u8),
    /// A monitor's bus and its level.
    SetMonitorBrightness(u8, u8),
    /// The keyboard light as a share of its range.
    SetKeyboardLight(u8),
    SetVolume(u8),
    SetMicVolume(u8),
    ToggleMicMute,
    Scan,
    SelectNetwork(String),
    /// Open or close a saved network's settings without joining it.
    NetworkOptions(String),
    JoinKey(KeyPress),
    /// Typed into the user name of an enterprise network.
    JoinIdentity(KeyPress),
    JoinSubmit,
    JoinReveal,
    JoinCancel,
    Disconnect,
    Forget(String),
    /// Show a saved network (or the hotspot) as a QR code; `None` puts it away.
    ShareWifi(Option<String>),
    SetAutoconnect(String, bool),
    SetHotspot(bool),
    /// Open the network's login page.
    OpenPortal,
    ToggleDevice(String),
    /// Show a Bluetooth device at length, or go back to the list.
    DeviceDetails(Option<String>),
    TrustDevice(String, bool),
    ForgetDevice(String),
    /// A sound card's profile: card, then profile.
    SetCardProfile(String, String),
    /// A connector: of an input, the device, the port.
    SetPort(bool, String, String),
    SelectOutput(String),
    SelectInput(String),
}

/// Focus and hit-test key of the Wi-Fi password field.
pub fn identity_key() -> NodeKey {
    NodeKey::named("qs-wifi-identity")
}

pub fn password_key() -> NodeKey {
    NodeKey::named("qs-wifi-password")
}

fn service(command: Command) -> Effect {
    Effect::Service(command)
}

impl State {
    /// Apply `message` and say what the shell must do about it.
    pub(crate) fn update(&mut self, message: QsMessage, system: &SystemState) -> Vec<Effect> {
        match message {
            QsMessage::Show(page) => self.show(page, system),
            // The shell handles these before this page sees them.
            QsMessage::Power
            | QsMessage::Settings
            | QsMessage::ToggleKeepAwake
            | QsMessage::KeepAwakeFor(_)
            | QsMessage::KeepAwakeLid(_)
            | QsMessage::ToggleAutoRotate
            | QsMessage::ToggleDarkMode => Vec::new(),
            QsMessage::ToggleWifi => {
                self.join = None;
                vec![service(Command::SetWifi(!system.network.wifi_enabled))]
            }
            QsMessage::ToggleBluetooth => {
                let on = !system.bluetooth.powered;
                let mut effects = vec![service(Command::SetBluetooth(on))];
                if on && self.page == Page::Bluetooth {
                    effects.push(service(Command::SetDiscovery(true)));
                }
                effects
            }
            QsMessage::ToggleMute => vec![service(Command::SetMuted(!system.audio.muted))],
            QsMessage::ToggleMicMute => {
                vec![service(Command::SetMicMuted(!system.audio.mic_muted))]
            }
            QsMessage::ToggleNightLight => system
                .night_light
                .map(|on| Effect::NightLight(!on))
                .into_iter()
                .collect(),
            QsMessage::ToggleAirplane => system
                .airplane
                .map(|on| service(Command::SetAirplane(!on)))
                .into_iter()
                .collect(),
            QsMessage::ToggleVpn => toggle_vpn(system),
            QsMessage::SelectVpn(id) => system
                .network
                .vpns
                .iter()
                .filter(|vpn| vpn.id == id)
                .map(|vpn| service(Command::SetVpn(id.clone(), vpn.state == LinkState::Idle)))
                .collect(),
            QsMessage::TogglePowerMode => {
                let profile = match system.power.active_profile {
                    Some(PowerProfile::Balanced) => PowerProfile::PowerSaver,
                    _ => PowerProfile::Balanced,
                };
                vec![service(Command::SetPowerProfile(profile))]
            }
            QsMessage::SelectPowerProfile(profile) => {
                vec![service(Command::SetPowerProfile(profile))]
            }
            QsMessage::SetBrightness(percent) => {
                vec![service(Command::SetBrightness(percent))]
            }
            QsMessage::SetMonitorBrightness(bus, percent) => {
                vec![service(Command::SetMonitorBrightness(bus, percent))]
            }
            // The keyboard has a few steps; the slider goes to the nearest.
            QsMessage::SetKeyboardLight(percent) => system
                .power
                .keyboard_light
                .map(|light| {
                    let step = (u32::from(percent) * u32::from(light.max) + 50) / 100;
                    u8::try_from(step).unwrap_or(light.max)
                })
                .filter(|step| Some(*step) != system.power.keyboard_light.map(|l| l.level))
                .map(|step| service(Command::SetKeyboardLight(step)))
                .into_iter()
                .collect(),
            // Dragging the level is also how you unmute.
            QsMessage::SetVolume(percent) => {
                let mut effects = vec![service(Command::SetVolume(percent))];
                if system.audio.muted {
                    effects.push(service(Command::SetMuted(false)));
                }
                effects
            }
            QsMessage::SetMicVolume(percent) => vec![service(Command::SetMicVolume(percent))],
            QsMessage::Scan => vec![service(Command::ScanWifi)],
            QsMessage::SelectNetwork(ssid) => self.select_network(ssid, system),
            QsMessage::NetworkOptions(ssid) => {
                self.network = (self.network.as_ref() != Some(&ssid)).then_some(ssid);
                Vec::new()
            }
            QsMessage::JoinKey(press) => self.join_key(&press),
            QsMessage::JoinSubmit => self.submit(),
            QsMessage::JoinIdentity(press) => self.identity_key_pressed(&press),
            QsMessage::JoinReveal => {
                if let Some(join) = &mut self.join {
                    join.revealed = !join.revealed;
                }
                Vec::new()
            }
            QsMessage::JoinCancel => {
                self.join = None;
                Vec::new()
            }
            QsMessage::Disconnect => vec![service(Command::DisconnectWifi)],
            QsMessage::Forget(ssid) => {
                if self.network.as_ref() == Some(&ssid) {
                    self.network = None;
                }
                vec![service(Command::ForgetWifi { ssid })]
            }
            QsMessage::ShareWifi(ssid) => {
                self.sharing = ssid.is_some();
                vec![service(Command::ShareWifi(ssid))]
            }
            QsMessage::SetAutoconnect(ssid, on) => {
                vec![service(Command::SetAutoconnect { ssid, on })]
            }
            QsMessage::SetHotspot(on) => vec![service(Command::SetHotspot(on))],
            // GNOME opens the connectivity check, which the portal redirects.
            QsMessage::OpenPortal => {
                let uri = system
                    .network
                    .portal_uri
                    .clone()
                    .unwrap_or_else(|| "http://nmcheck.gnome.org/".to_owned());
                vec![
                    Effect::Niri(crate::niri::ipc::NiriAction::Spawn(vec![
                        "xdg-open".to_owned(),
                        uri,
                    ])),
                    Effect::Close,
                ]
            }
            QsMessage::ToggleDevice(id) => Self::toggle_device(id, system),
            QsMessage::DeviceDetails(id) => {
                self.device = id;
                Vec::new()
            }
            QsMessage::TrustDevice(id, on) => vec![service(Command::TrustDevice(id, on))],
            QsMessage::ForgetDevice(id) => {
                self.device = None;
                vec![service(Command::ForgetDevice(id))]
            }
            QsMessage::SetCardProfile(card, profile) => {
                vec![service(Command::SetCardProfile { card, profile })]
            }
            QsMessage::SetPort(input, device, port) => vec![service(Command::SetPort {
                input,
                device,
                port,
            })],
            QsMessage::SelectOutput(id) => vec![service(Command::SetOutput(id))],
            QsMessage::SelectInput(id) => vec![service(Command::SetInput(id))],
        }
    }

    fn show(&mut self, page: Page, system: &SystemState) -> Vec<Effect> {
        let mut effects = self.leave();
        self.page = page;
        match page {
            Page::Wifi if system.network.wifi_enabled => {
                effects.push(service(Command::ScanWifi));
            }
            Page::Bluetooth if system.bluetooth.powered => {
                effects.push(service(Command::SetDiscovery(true)));
            }
            _ => {}
        }
        effects
    }

    /// `Esc`: put away a prompt, a QR code or a device, then go back to the
    /// tiles. `None` on the tiles, where `Esc` closes the panel.
    pub(crate) fn back(&mut self, system: &SystemState) -> Option<Vec<Effect>> {
        if self.join.take().is_some() || self.device.take().is_some() {
            return Some(Vec::new());
        }
        if std::mem::take(&mut self.sharing) {
            return Some(vec![service(Command::ShareWifi(None))]);
        }
        (self.page != Page::Main).then(|| self.show(Page::Main, system))
    }

    /// Undo what the current page started, as it is left or the panel closes.
    pub(crate) fn leave(&mut self) -> Vec<Effect> {
        self.join = None;
        self.device = None;
        let mut effects = Vec::new();
        // The key is not kept about once it is out of sight.
        if std::mem::take(&mut self.sharing) {
            effects.push(service(Command::ShareWifi(None)));
        }
        if self.page == Page::Bluetooth {
            effects.push(service(Command::SetDiscovery(false)));
        }
        effects
    }

    fn select_network(&mut self, ssid: String, system: &SystemState) -> Vec<Effect> {
        let Some(ap) = system
            .network
            .access_points
            .iter()
            .find(|ap| ap.ssid == ssid)
        else {
            return Vec::new();
        };
        if ap.state != LinkState::Idle {
            return Vec::new();
        }
        let failed = system.network.failed_ssid.as_ref() == Some(&ssid);
        // A saved profile that just failed has a stale password: ask again.
        if ap.secure && (!ap.saved || failed) {
            let first = if ap.enterprise {
                identity_key()
            } else {
                password_key()
            };
            self.join = Some(Join {
                identity: ap.enterprise.then(|| TextInputState::new("")),
                ssid,
                input: TextInputState::new(""),
                revealed: false,
                submitted: false,
                failures: 0,
            });
            return vec![Effect::Focus(first)];
        }
        self.join = None;
        vec![service(Command::ConnectWifi {
            ssid,
            password: None,
        })]
    }

    fn join_key(&mut self, press: &KeyPress) -> Vec<Effect> {
        let Some(join) = &mut self.join else {
            return Vec::new();
        };
        match join.input.apply_key(&press.to_event()) {
            Some(TextInputAction::Submit) => self.submit(),
            Some(TextInputAction::Escape) => {
                self.join = None;
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn identity_key_pressed(&mut self, press: &KeyPress) -> Vec<Effect> {
        let Some(identity) = self.join.as_mut().and_then(|j| j.identity.as_mut()) else {
            return Vec::new();
        };
        match identity.apply_key(&press.to_event()) {
            Some(TextInputAction::Submit) => vec![Effect::Focus(password_key())],
            _ => Vec::new(),
        }
    }

    fn submit(&mut self) -> Vec<Effect> {
        let Some(join) = self.join.as_mut().filter(|j| !j.input.value.is_empty()) else {
            return Vec::new();
        };
        let ssid = join.ssid.clone();
        let password = Secret::new(join.input.value.clone());
        let command = match &join.identity {
            Some(identity) if identity.value.is_empty() => {
                return vec![Effect::Focus(identity_key())];
            }
            Some(identity) => Command::JoinWifi {
                ssid,
                hidden: false,
                security: WifiSecurity::Enterprise {
                    identity: identity.value.clone(),
                    password,
                    ttls: false,
                },
            },
            None => Command::ConnectWifi {
                ssid,
                password: Some(password),
            },
        };
        join.submitted = true;
        vec![service(command)]
    }

    fn toggle_device(id: String, system: &SystemState) -> Vec<Effect> {
        let Some(device) = system.bluetooth.devices.iter().find(|d| d.id == id) else {
            return Vec::new();
        };
        match device.state {
            LinkState::Idle => vec![service(Command::ConnectDevice(id))],
            LinkState::Connected => vec![service(Command::DisconnectDevice(id))],
            LinkState::Connecting => Vec::new(),
        }
    }

    /// Follow the outcome of a join: close the prompt once connected, flag a
    /// rejected password.
    pub(crate) fn sync(&mut self, system: &SystemState) {
        let Some(join) = &mut self.join else {
            return;
        };
        let connected = system
            .network
            .access_points
            .iter()
            .any(|ap| ap.ssid == join.ssid && ap.state == LinkState::Connected);
        if connected {
            self.join = None;
        } else if join.submitted && system.network.failed_ssid.as_ref() == Some(&join.ssid) {
            join.submitted = false;
            join.failures += 1;
        }
    }
}

/// Disconnect what is on; with nothing on, connect the first.
fn toggle_vpn(system: &SystemState) -> Vec<Effect> {
    let vpns = &system.network.vpns;
    let on: Vec<Effect> = vpns
        .iter()
        .filter(|vpn| vpn.state != LinkState::Idle)
        .map(|vpn| service(Command::SetVpn(vpn.id.clone(), false)))
        .collect();
    if !on.is_empty() {
        return on;
    }
    vpns.first()
        .map(|vpn| service(Command::SetVpn(vpn.id.clone(), true)))
        .into_iter()
        .collect()
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let body = match view.page {
        Page::Main => main_page(state, ctx),
        Page::Wifi => pages::wifi(view, state, ctx),
        Page::Bluetooth => pages::bluetooth(view, state, ctx),
        Page::Sound => pages::sound(state, ctx),
        Page::Power => pages::power(state, ctx),
        Page::Caffeinate => pages::caffeinate(state, ctx),
        Page::Vpn => pages::vpn(state, ctx),
    };
    let element = col()
        .id(NodeKey::named("qs-panel"))
        .w(m::WIDTH)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .child(body);

    Card {
        element,
        hints: Vec::new(),
        placement: Placement::Hang,
        backdrop: ShellMessage::DismissPanel,
        on_key: Box::new(|_: &KeyPress| None),
    }
}

fn message(message: QsMessage) -> impl Fn() -> ShellMessage + 'static {
    move || ShellMessage::QuickSettings(message.clone())
}

fn main_page(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let system = &state.system;
    let mut page = col().gap(m::GAP).child(header(state, ctx));
    if let Some(grid) = tiles(state, ctx) {
        page = page.child(grid);
    }
    let mut sliders = col().gap(m::TILE_GAP);
    if let Some(percent) = system.brightness {
        let lead = level_icon(Icon::BrightnessHigh, theme);
        sliders = sliders.child(level_row(
            "qs-brightness",
            lead,
            (percent, 100),
            QsMessage::SetBrightness,
            theme,
            ctx,
        ));
    }
    for monitor in &system.monitors {
        let bus = monitor.bus;
        let lead = level_icon(Icon::Monitor, theme);
        sliders = sliders.child(level_row(
            &format!("qs-monitor-{bus}"),
            lead,
            (monitor.percent, 100),
            move |percent| QsMessage::SetMonitorBrightness(bus, percent),
            theme,
            ctx,
        ));
    }
    if let Some(light) = system.power.keyboard_light {
        let lead = level_icon(Icon::Keyboard, theme);
        let percent = u32::from(light.level) * 100 / u32::from(light.max);
        sliders = sliders.child(level_row(
            "qs-keyboard-light",
            lead,
            (u8::try_from(percent).unwrap_or(100), 100),
            QsMessage::SetKeyboardLight,
            theme,
            ctx,
        ));
    }
    if system.audio.available {
        let muted = system.audio.muted;
        let lead = mute_button(muted, theme, ctx);
        sliders = sliders.child(level_row(
            "qs-volume",
            lead,
            (
                if muted { 0 } else { system.audio.volume },
                state.max_volume(),
            ),
            QsMessage::SetVolume,
            theme,
            ctx,
        ));
    }
    let any_level = system.brightness.is_some()
        || !system.monitors.is_empty()
        || system.power.keyboard_light.is_some()
        || system.audio.available;
    if any_level {
        page = page.child(sliders);
    }
    page
}

/// Title and, on a machine with a battery, its charge and time left.
fn header(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let mut button = |key: &'static str, glyph, msg| {
        icon_button(
            theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named(key),
                icon: glyph,
                toggled: false,
                tone: ButtonTone::Veil,
                size: ButtonSize::M,
                disabled: false,
                on_click: Some(ClickHandler::new(message(msg))),
            },
        )
    };
    let settings = button("qs-settings", Icon::Settings, QsMessage::Settings);
    let power = button("qs-power", Icon::PowerSettingsNew, QsMessage::Power);
    row()
        .h(SIZE.control_m)
        .gap(m::TILE_GAP)
        .items_center()
        .child(row().flex_1().child(text(
            "Quick settings",
            TypeStyle::TITLE_L,
            theme.scheme.on_surface,
        )))
        .child(settings)
        .child(power)
}

struct Tile {
    key: &'static str,
    glyph: Icon,
    title: &'static str,
    subtitle: String,
    on: bool,
    /// What a tap on the tile sends.
    toggle: ShellMessage,
    page: Option<Page>,
}

/// When Caffeinate ends, as the clock reads: `Until 14:30`.
fn awake_until(state: &ShellState) -> Option<String> {
    let crate::prefs::Timed::Until(end) = state.prefs.keep_awake else {
        return None;
    };
    crate::surfaces::panel::until_label(end, state.prefs.twelve_hour)
}

/// Caffeinate's state in a sentence, while it is on.
pub(super) fn awake_status(state: &ShellState) -> Option<String> {
    match state.prefs.keep_awake {
        crate::prefs::Timed::Off => None,
        crate::prefs::Timed::On => Some("On until turned off".to_owned()),
        crate::prefs::Timed::Until(_) => awake_until(state).map(|until| format!("On · {until}")),
    }
}

fn on_off(on: bool) -> String {
    if on { "On" } else { "Off" }.to_owned()
}

fn tile_list(state: &ShellState) -> Vec<Tile> {
    state
        .prefs
        .qs_tiles
        .shown()
        .into_iter()
        .filter_map(|id| tile(id, state))
        .collect()
}

/// `id`'s tile, or nothing when the machine has none to show.
fn tile(id: TileId, state: &ShellState) -> Option<Tile> {
    let system = &state.system;
    let net = &system.network;
    Some(match id {
        TileId::Wifi => {
            if !net.wifi_present {
                return None;
            }
            let on = net.wifi_enabled;
            Tile {
                key: "qs-wifi",
                glyph: if on { Icon::Wifi } else { Icon::WifiOff },
                title: "Wi-Fi",
                subtitle: net
                    .active_wifi()
                    .filter(|_| on)
                    .map_or_else(|| on_off(on), |ap| ap.ssid.clone()),
                on,
                toggle: qs(QsMessage::ToggleWifi),
                page: Some(Page::Wifi),
            }
        }
        TileId::Bluetooth => {
            let bt = &system.bluetooth;
            if !bt.present {
                return None;
            }
            let on = bt.powered;
            Tile {
                key: "qs-bluetooth",
                glyph: if on {
                    Icon::Bluetooth
                } else {
                    Icon::BluetoothDisabled
                },
                title: "Bluetooth",
                subtitle: bt
                    .connected()
                    .next()
                    .filter(|_| on)
                    .map_or_else(|| on_off(on), |d| d.name.clone()),
                on,
                toggle: qs(QsMessage::ToggleBluetooth),
                page: Some(Page::Bluetooth),
            }
        }
        TileId::Sound => {
            let audio = &system.audio;
            if !audio.available {
                return None;
            }
            let on = !audio.muted;
            Tile {
                key: "qs-sound",
                glyph: if on { Icon::VolumeUp } else { Icon::VolumeOff },
                title: "Sound",
                subtitle: if on {
                    audio
                        .default_output()
                        .map_or_else(|| on_off(true), |d| d.label.clone())
                } else {
                    "Muted".to_owned()
                },
                on,
                toggle: qs(QsMessage::ToggleMute),
                page: Some(Page::Sound),
            }
        }
        TileId::Vpn => {
            let vpns = &net.vpns;
            if vpns.is_empty() {
                return None;
            }
            let active = vpns.iter().find(|vpn| vpn.state != LinkState::Idle);
            Tile {
                key: "qs-vpn",
                glyph: Icon::VpnKey,
                title: "VPN",
                subtitle: match active {
                    Some(vpn) if vpn.state == LinkState::Connecting => "Connecting…".to_owned(),
                    Some(vpn) => vpn.name.clone(),
                    None => on_off(false),
                },
                on: active.is_some(),
                toggle: qs(QsMessage::ToggleVpn),
                page: (vpns.len() > 1).then_some(Page::Vpn),
            }
        }
        TileId::NightLight => {
            let on = system.night_light?;
            Tile {
                key: "qs-night",
                glyph: Icon::Nightlight,
                title: "Night light",
                subtitle: on_off(on),
                on,
                toggle: qs(QsMessage::ToggleNightLight),
                page: None,
            }
        }
        TileId::DarkMode => {
            let dark = state.theme.variant == Variant::Dark;
            Tile {
                key: "qs-dark",
                glyph: Icon::DarkMode,
                title: "Dark mode",
                subtitle: on_off(dark),
                on: dark,
                toggle: qs(QsMessage::ToggleDarkMode),
                page: None,
            }
        }
        TileId::Power => {
            let profile = system.power.active_profile?;
            Tile {
                key: "qs-power-mode",
                glyph: profile_icon(profile),
                title: "Power",
                subtitle: profile.label().to_owned(),
                on: profile != PowerProfile::Balanced,
                toggle: qs(QsMessage::TogglePowerMode),
                page: Some(Page::Power),
            }
        }
        TileId::Caffeinate => Tile {
            key: "qs-caffeinate",
            glyph: Icon::Coffee,
            title: "Caffeinate",
            subtitle: awake_until(state).unwrap_or_else(|| on_off(state.prefs.keep_awake.on())),
            on: state.prefs.keep_awake.on(),
            toggle: qs(QsMessage::ToggleKeepAwake),
            page: Some(Page::Caffeinate),
        },
        TileId::AutoRotate => {
            system.orientation?;
            let on = !state.prefs.rotation_lock;
            Tile {
                key: "qs-rotate",
                glyph: Icon::ScreenRotation,
                title: "Auto rotate",
                subtitle: on_off(on),
                on,
                toggle: qs(QsMessage::ToggleAutoRotate),
                page: None,
            }
        }
        TileId::Airplane => {
            let on = system.airplane?;
            Tile {
                key: "qs-airplane",
                glyph: Icon::AirplanemodeActive,
                title: "Airplane mode",
                subtitle: on_off(on),
                on,
                toggle: qs(QsMessage::ToggleAirplane),
                page: None,
            }
        }
        TileId::Reading(device) => reading_tile(device, state)?,
    })
}

/// One of the machine's readings: its figures, lit while one is high, and
/// its graph a tap away in the same popout.
fn reading_tile(device: Device, state: &ShellState) -> Option<Tile> {
    let shown = BarStats {
        cpu: device == Device::Cpu,
        cpu_temp: device == Device::Cpu,
        memory: device == Device::Memory,
        gpu: device == Device::Gpu,
        network: device == Device::Network,
        disk: device == Device::Disk,
    };
    let (_, figures) = crate::monitor::bar_readings(shown, state.system.stats.as_deref())
        .into_iter()
        .next()?;
    // Figures not read yet say nothing, unless none is read.
    let subtitle = figures
        .iter()
        .filter(|f| f.text != "—")
        .map(|f| match f.arrow {
            Some(crate::monitor::Arrow::Down) => format!("↓ {}", f.text),
            Some(crate::monitor::Arrow::Up) => format!("↑ {}", f.text),
            None => f.text.clone(),
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let subtitle = if subtitle.is_empty() {
        "—".to_owned()
    } else {
        subtitle
    };
    Some(Tile {
        key: match device {
            Device::Cpu => "qs-reading-cpu",
            Device::Memory => "qs-reading-memory",
            Device::Gpu => "qs-reading-gpu",
            Device::Network => "qs-reading-network",
            Device::Disk => "qs-reading-disk",
        },
        glyph: device.icon(),
        title: device.name(),
        subtitle,
        on: figures
            .iter()
            .any(|f| f.level != crate::monitor::Level::Calm),
        toggle: ShellMessage::StatsClicked(device),
        page: None,
    })
}

fn qs(message: QsMessage) -> ShellMessage {
    ShellMessage::QuickSettings(message)
}

pub(super) fn profile_icon(profile: PowerProfile) -> Icon {
    match profile {
        PowerProfile::PowerSaver => Icon::BatterySaver,
        PowerProfile::Balanced => Icon::Balance,
        PowerProfile::Performance => Icon::Bolt,
    }
}

/// The two-column toggle grid, or nothing without any toggle.
fn tiles(state: &ShellState, ctx: &mut ViewContext<'_>) -> Option<Element<ShellMessage>> {
    let width = (m::WIDTH - 2.0 * m::PAD - m::TILE_GAP) / 2.0;
    let mut cells: Vec<Element<ShellMessage>> = tile_list(state)
        .into_iter()
        .map(|tile| {
            let spec = ToggleTile {
                key: NodeKey::named(tile.key),
                icon: tile.glyph,
                title: tile.title.to_owned(),
                subtitle: Some(tile.subtitle),
                on: tile.on,
                on_click: Some(ClickHandler::new(move || tile.toggle.clone())),
                on_sub_page: tile
                    .page
                    .map(|page| ClickHandler::new(message(QsMessage::Show(page)))),
            };
            // A long network or device name must not widen its column.
            row()
                .w(width)
                .child(toggle_tile(&state.theme, ctx.anim, spec))
        })
        .collect();
    if cells.is_empty() {
        return None;
    }
    let mut grid = col().gap(m::TILE_GAP);
    while !cells.is_empty() {
        let rest = cells.split_off(cells.len().min(2));
        grid = grid.child(row().gap(m::TILE_GAP).children(cells));
        cells = rest;
    }
    Some(grid)
}

/// The square a slider's leading glyph sits in.
fn level_icon(glyph: Icon, theme: &Theme) -> Element<ShellMessage> {
    box_()
        .size(SIZE.control_m, SIZE.control_m)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .child(icon(
            glyph,
            IconStyle::Outlined,
            SIZE.icon_l,
            theme.scheme.on_surface_variant,
        ))
}

/// The volume row's glyph doubles as the mute button.
fn mute_button(muted: bool, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    icon_button(
        theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named("qs-mute"),
            icon: if muted {
                Icon::VolumeOff
            } else {
                Icon::VolumeUp
            },
            toggled: false,
            tone: ButtonTone::Text,
            size: ButtonSize::M,
            disabled: false,
            on_click: Some(ClickHandler::new(message(QsMessage::ToggleMute))),
        },
    )
}

/// A leading control plus an on-glass slider filling the rest of the panel.
fn level_row(
    key: &str,
    lead: Element<ShellMessage>,
    (percent, max): (u8, u8),
    msg: impl Fn(u8) -> QsMessage + 'static,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let width = m::WIDTH - 2.0 * m::PAD - SIZE.control_m - m::TILE_GAP;
    let max = f32::from(max.max(1));
    row()
        .gap(m::TILE_GAP)
        .items_center()
        .child(lead)
        .child(slider(
            NodeKey::named(key),
            f32::from(percent).min(max) / max,
            width,
            SliderOptions {
                surface: SliderSurface::OnGlass,
                ..SliderOptions::default()
            },
            theme,
            ctx.interaction,
            ctx.anim,
            move |v| {
                let percent = (v.clamp(0.0, 1.0) * max).round() as u8;
                ShellMessage::QuickSettings(msg(percent))
            },
        ))
}
