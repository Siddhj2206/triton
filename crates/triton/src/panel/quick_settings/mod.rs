//! Quick Settings: toggles, levels and media, with sub-pages for Wi-Fi,
//! Bluetooth and sound.
//!
//! Only controls that do something are shown (`docs/design-spec.md`): a tile or
//! row exists only when the matching hardware or service does.

mod pages;

pub(crate) use pages::{Host, bluetooth_content, sound_content, wifi_content};

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::quick_settings as m;
use triton_design::shape::{RADII, SIZE, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, ImageStyle, Key, NodeKey, Rgba, Theme, ViewContext, box_, col, icon, image,
    row, text,
};
use triton_kit::{
    ButtonSize, ButtonTone, IconButton, SliderOptions, SliderSurface, TextInputAction,
    TextInputState, ToggleTile, icon_button, panel, slider, toggle_tile,
};
use triton_services::{
    Command, LinkState, MediaAction, MediaPlayer, PowerProfile, Secret, SystemState, WifiSecurity,
};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::media;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// Which page of the panel is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Main,
    Wifi,
    Bluetooth,
    Sound,
    Power,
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
    /// Between balanced and saving power.
    TogglePowerMode,
    SelectPowerProfile(PowerProfile),
    ToggleKeepAwake,
    SetBrightness(u8),
    SetVolume(u8),
    SetMicVolume(u8),
    ToggleMicMute,
    Scan,
    SelectNetwork(String),
    JoinKey(KeyPress),
    /// Typed into the user name of an enterprise network.
    JoinIdentity(KeyPress),
    JoinSubmit,
    JoinReveal,
    JoinCancel,
    Disconnect,
    Forget(String),
    ToggleDevice(String),
    SelectOutput(String),
    SelectInput(String),
    /// For the player the row shows.
    Media(String, MediaAction),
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
            QsMessage::Power | QsMessage::Settings | QsMessage::ToggleKeepAwake => Vec::new(),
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
                .map(|on| service(Command::SetNightLight(!on)))
                .into_iter()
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
            QsMessage::Forget(ssid) => vec![service(Command::ForgetWifi { ssid })],
            QsMessage::ToggleDevice(id) => Self::toggle_device(id, system),
            QsMessage::SelectOutput(id) => vec![service(Command::SetOutput(id))],
            QsMessage::SelectInput(id) => vec![service(Command::SetInput(id))],
            QsMessage::Media(player, action) => vec![service(Command::Media(player, action))],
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

    /// Undo what the current page started, as it is left or the panel closes.
    pub(crate) fn leave(&mut self) -> Vec<Effect> {
        self.join = None;
        if self.page == Page::Bluetooth {
            vec![service(Command::SetDiscovery(false))]
        } else {
            Vec::new()
        }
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
        if press.key == Key::Escape {
            self.join = None;
            return Vec::new();
        }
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
        if press.key == Key::Escape {
            self.join = None;
            return Vec::new();
        }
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

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let body = match view.page {
        Page::Main => main_page(state, ctx),
        Page::Wifi => pages::wifi(view, state, ctx),
        Page::Bluetooth => pages::bluetooth(state, ctx),
        Page::Sound => pages::sound(state, ctx),
        Page::Power => pages::power(state, ctx),
    };
    let element = panel(Material::Glass, RADII.panel, &state.theme)
        .id(NodeKey::named("qs-panel"))
        .w(m::WIDTH)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .child(body);

    let on_sub_page = view.page != Page::Main;
    Card {
        element,
        placement: Placement::TopRight,
        backdrop: ShellMessage::DismissPanel,
        on_key: Box::new(move |press: &KeyPress| {
            (on_sub_page && press.key == Key::Escape)
                .then_some(ShellMessage::QuickSettings(QsMessage::Show(Page::Main)))
        }),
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
            percent,
            QsMessage::SetBrightness,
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
            if muted { 0 } else { system.audio.volume },
            QsMessage::SetVolume,
            theme,
            ctx,
        ));
    }
    if system.brightness.is_some() || system.audio.available {
        page = page.child(sliders);
    }
    if let Some(player) = state.media.current(&system.media) {
        page = page.child(media_row(player, state, ctx));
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
                on_click: Some(Box::new(message(msg))),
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
    toggle: QsMessage,
    page: Option<Page>,
}

fn on_off(on: bool) -> String {
    if on { "On" } else { "Off" }.to_owned()
}

fn tile_list(state: &ShellState) -> Vec<Tile> {
    let system = &state.system;
    let mut tiles = Vec::new();
    let net = &system.network;
    if net.wifi_present {
        let on = net.wifi_enabled;
        tiles.push(Tile {
            key: "qs-wifi",
            glyph: if on { Icon::Wifi } else { Icon::WifiOff },
            title: "Wi-Fi",
            subtitle: net
                .active_wifi()
                .filter(|_| on)
                .map_or_else(|| on_off(on), |ap| ap.ssid.clone()),
            on,
            toggle: QsMessage::ToggleWifi,
            page: Some(Page::Wifi),
        });
    }
    let bt = &system.bluetooth;
    if bt.present {
        let on = bt.powered;
        tiles.push(Tile {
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
            toggle: QsMessage::ToggleBluetooth,
            page: Some(Page::Bluetooth),
        });
    }
    let audio = &system.audio;
    if audio.available {
        let on = !audio.muted;
        tiles.push(Tile {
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
            toggle: QsMessage::ToggleMute,
            page: Some(Page::Sound),
        });
    }
    if let Some(on) = system.night_light {
        tiles.push(Tile {
            key: "qs-night",
            glyph: Icon::Nightlight,
            title: "Night light",
            subtitle: on_off(on),
            on,
            toggle: QsMessage::ToggleNightLight,
            page: None,
        });
    }
    if let Some(profile) = system.power.active_profile {
        tiles.push(Tile {
            key: "qs-power-mode",
            glyph: profile_icon(profile),
            title: "Power",
            subtitle: profile.label().to_owned(),
            on: profile != PowerProfile::Balanced,
            toggle: QsMessage::TogglePowerMode,
            page: Some(Page::Power),
        });
    }
    tiles.push(Tile {
        key: "qs-caffeinate",
        glyph: Icon::Coffee,
        title: "Caffeinate",
        subtitle: on_off(state.keep_awake),
        on: state.keep_awake,
        toggle: QsMessage::ToggleKeepAwake,
        page: None,
    });
    tiles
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
                on_click: Some(Box::new(message(tile.toggle))),
                on_sub_page: tile.page.map(|page| {
                    Box::new(message(QsMessage::Show(page))) as Box<dyn Fn() -> ShellMessage>
                }),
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
            on_click: Some(Box::new(message(QsMessage::ToggleMute))),
        },
    )
}

/// A leading control plus an on-glass slider filling the rest of the panel.
fn level_row(
    key: &'static str,
    lead: Element<ShellMessage>,
    percent: u8,
    msg: fn(u8) -> QsMessage,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let width = m::WIDTH - 2.0 * m::PAD - SIZE.control_m - m::TILE_GAP;
    row()
        .gap(m::TILE_GAP)
        .items_center()
        .child(lead)
        .child(slider(
            NodeKey::named(key),
            f32::from(percent.min(100)) / 100.0,
            width,
            SliderOptions {
                surface: SliderSurface::OnGlass,
                ..SliderOptions::default()
            },
            theme,
            ctx.interaction,
            ctx.anim,
            move |v| {
                let percent = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
                ShellMessage::QuickSettings(msg(percent))
            },
        ))
}

fn media_cover(player: &MediaPlayer, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let art = media::art_key(player).and_then(|key| state.pictures.get(&key));
    match art {
        Some(id) => image(id, ImageStyle::default())
            .size(m::ART, m::ART)
            .flex_shrink(0.0)
            .rounded(m::ART * 0.5),
        None => box_()
            .size(m::ART, m::ART)
            .flex_shrink(0.0)
            .items_center()
            .justify_center()
            .rounded(m::ART * 0.5)
            .bg(theme.veil())
            .child(icon(
                Icon::MusicNote,
                IconStyle::Outlined,
                SIZE.icon_m,
                theme.scheme.on_surface_variant,
            )),
    }
}

/// Cover art, what is playing and transport controls.
fn media_row(
    player: &MediaPlayer,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let cover = media_cover(player, state);
    let subtitle = if player.artist.is_empty() {
        &player.app
    } else {
        &player.artist
    };
    let texts = col()
        .flex_1()
        .min_w(0.0)
        .child(
            text(
                player.title.clone(),
                TypeStyle::LABEL_L,
                Rgba::from_color(theme.scheme.on_surface),
            )
            .truncate(),
        )
        .child(
            text(
                subtitle.clone(),
                TypeStyle::BODY_S,
                Rgba::from_color(theme.scheme.on_surface_variant),
            )
            .truncate(),
        );

    let mut button = |key: &'static str, glyph, tone, enabled: bool, action| {
        icon_button(
            theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named(key),
                icon: glyph,
                toggled: false,
                tone,
                size: ButtonSize::S,
                disabled: !enabled,
                on_click: Some(Box::new(message(QsMessage::Media(
                    player.id.clone(),
                    action,
                )))),
            },
        )
    };
    let play = if player.playing {
        Icon::Pause
    } else {
        Icon::PlayArrow
    };
    let controls = row()
        .gap(SPACE[0])
        .items_center()
        .flex_shrink(0.0)
        .child(button(
            "qs-media-previous",
            Icon::SkipPrevious,
            ButtonTone::Veil,
            player.can_previous,
            MediaAction::Previous,
        ))
        .child(button(
            "qs-media-play",
            play,
            ButtonTone::Filled,
            true,
            MediaAction::PlayPause,
        ))
        .child(button(
            "qs-media-next",
            Icon::SkipNext,
            ButtonTone::Veil,
            player.can_next,
            MediaAction::Next,
        ));

    row()
        .gap(m::GAP)
        .p(Edges::all(m::MEDIA_PAD))
        .items_center()
        .rounded(RADII.full)
        .smoothing(0.0)
        .bg(theme.veil())
        .child(cover)
        .child(texts)
        .child(controls)
}
