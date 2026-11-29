//! Quick Settings: toggles, levels and media, with sub-pages for Wi-Fi,
//! Bluetooth and sound.
//!
//! Only controls that do something are shown (`docs/design-spec.md`): a tile or
//! row exists only when the matching hardware or service does.

mod pages;

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::quick_settings as m;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, ImageStyle, Key, NodeKey, Rgba, Theme, ViewContext, box_, col, icon, image,
    row, text,
};
use triton_kit::{
    ButtonSize, ButtonTone, IconButton, SliderOptions, SliderSurface, TextInputAction,
    TextInputState, ToggleTile, icon_button, panel, slider, toggle_tile,
};
use triton_services::{Command, LinkState, MediaAction, MediaPlayer, Secret, SystemState};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::pictures::PictureKey;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// Which page of the panel is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Page {
    #[default]
    Main,
    Wifi,
    Bluetooth,
    Sound,
}

/// The password prompt for a secured network that is not saved yet.
#[derive(Debug, Clone)]
pub struct Join {
    pub ssid: String,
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
#[non_exhaustive]
pub enum QsMessage {
    Show(Page),
    ToggleWifi,
    ToggleBluetooth,
    ToggleMute,
    ToggleNightLight,
    SetBrightness(u8),
    SetVolume(u8),
    SetMicVolume(u8),
    ToggleMicMute,
    Scan,
    SelectNetwork(String),
    JoinKey(KeyPress),
    JoinSubmit,
    JoinReveal,
    JoinCancel,
    Disconnect,
    Forget(String),
    ToggleDevice(String),
    SelectOutput(String),
    SelectInput(String),
    Media(MediaAction),
}

/// Focus and hit-test key of the Wi-Fi password field.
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
            QsMessage::Media(action) => system
                .media
                .as_ref()
                .map(|player| service(Command::Media(player.id.clone(), action)))
                .into_iter()
                .collect(),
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
            self.join = Some(Join {
                ssid,
                input: TextInputState::new(""),
                revealed: false,
                submitted: false,
                failures: 0,
            });
            return vec![Effect::Focus(password_key())];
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

    fn submit(&mut self) -> Vec<Effect> {
        let Some(join) = self.join.as_mut().filter(|j| !j.input.value.is_empty()) else {
            return Vec::new();
        };
        join.submitted = true;
        vec![service(Command::ConnectWifi {
            ssid: join.ssid.clone(),
            password: Some(Secret::new(join.input.value.clone())),
        })]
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

/// The pictures the panel wants decoded.
pub(crate) fn pictures(system: &SystemState) -> Option<PictureKey> {
    let art = system.media.as_ref()?.art_path.as_ref()?;
    Some(PictureKey::File(art.into()))
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let body = match view.page {
        Page::Main => main_page(state, ctx),
        Page::Wifi => pages::wifi(view, state, ctx),
        Page::Bluetooth => pages::bluetooth(state, ctx),
        Page::Sound => pages::sound(state, ctx),
    };
    // No fixed height, and `PAD_Y` above: the title's line box and the last
    // row carry their own air, so what you see is `PAD` from every edge.
    let element = panel(Material::Glass, RADII.panel, &state.theme)
        .id(NodeKey::named("qs-panel"))
        .w(m::WIDTH)
        .p(Edges::new(
            m::PAD_Y,
            m::PAD,
            bottom_pad(view.page, &state.system),
            m::PAD,
        ))
        .gap(m::GAP)
        .child(body);

    let on_sub_page = view.page != Page::Main;
    Card {
        element,
        placement: Placement::TopRight,
        on_key: Box::new(move |press: &KeyPress| {
            (on_sub_page && press.key == Key::Escape)
                .then_some(ShellMessage::QuickSettings(QsMessage::Show(Page::Main)))
        }),
    }
}

/// A slider row carries its own air below the track; anything solid in last
/// place needs the full side padding to sit evenly.
fn bottom_pad(page: Page, system: &SystemState) -> f32 {
    let ends_in_slider = page == Page::Main
        && system.media.is_none()
        && (system.brightness.is_some() || system.audio.available);
    if ends_in_slider { m::PAD_Y } else { m::PAD }
}

fn message(message: QsMessage) -> impl Fn() -> ShellMessage + 'static {
    move || ShellMessage::QuickSettings(message.clone())
}

fn main_page(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let system = &state.system;
    let mut page = col().gap(m::GAP).child(header(state));
    if let Some(grid) = tiles(state, ctx) {
        page = page.child(grid);
    }
    if let Some(percent) = system.brightness {
        page = page.child(level_row(
            "qs-brightness",
            Icon::BrightnessHigh,
            percent,
            QsMessage::SetBrightness,
            theme,
            ctx,
        ));
    }
    if system.audio.available {
        let glyph = if system.audio.muted {
            Icon::VolumeOff
        } else {
            Icon::VolumeUp
        };
        page = page.child(level_row(
            "qs-volume",
            glyph,
            system.audio.volume,
            QsMessage::SetVolume,
            theme,
            ctx,
        ));
    }
    if let Some(player) = &system.media {
        page = page.child(media_row(player, state, ctx));
    }
    page
}

/// Title and, on a machine with a battery, its charge and time left.
fn header(state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let mut header = row().items_center().child(row().flex_1().child(text(
        "Quick Settings",
        TypeStyle::TITLE_M,
        theme.scheme.on_surface,
    )));
    if let Some(battery) = state.system.power.battery {
        let glyph = if battery.charging {
            Icon::BatteryChargingFull
        } else {
            Icon::BatteryFull
        };
        let mut label = format!("{}%", battery.percent);
        if let Some(seconds) = battery.seconds_left {
            let suffix = if battery.charging { "to full" } else { "left" };
            label = format!("{label} · {} {suffix}", duration_label(seconds));
        }
        header = header.child(
            row()
                .gap(4.0)
                .items_center()
                .child(icon(
                    glyph,
                    IconStyle::Outlined,
                    SIZE.icon_s,
                    theme.scheme.on_surface_variant,
                ))
                .child(text(
                    label,
                    TypeStyle::BODY_S,
                    theme.scheme.on_surface_variant,
                )),
        );
    }
    header
}

/// `3 h 05 m` or `12 m`.
fn duration_label(seconds: u64) -> String {
    let minutes = seconds / 60;
    if minutes >= 60 {
        format!("{} h {:02} m", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} m")
    }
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

fn tile_list(system: &SystemState) -> Vec<Tile> {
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
    tiles
}

/// The two-column toggle grid, or nothing without any toggle.
fn tiles(state: &ShellState, ctx: &mut ViewContext<'_>) -> Option<Element<ShellMessage>> {
    let width = (m::WIDTH - 2.0 * m::PAD - m::GAP) / 2.0;
    let mut cells: Vec<Element<ShellMessage>> = tile_list(&state.system)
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
                .clip()
                .child(toggle_tile(&state.theme, ctx.anim, spec))
        })
        .collect();
    if cells.is_empty() {
        return None;
    }
    let mut grid = col().gap(m::GAP);
    while !cells.is_empty() {
        let rest = cells.split_off(cells.len().min(2));
        grid = grid.child(row().gap(m::GAP).children(cells));
        cells = rest;
    }
    Some(grid)
}

/// Glyph plus an on-glass slider filling the rest of the panel width.
fn level_row(
    key: &'static str,
    glyph: Icon,
    percent: u8,
    msg: fn(u8) -> QsMessage,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let width = m::WIDTH - 2.0 * m::PAD - SIZE.icon_l - m::GAP;
    row()
        .gap(m::GAP)
        .items_center()
        .child(box_().size(SIZE.icon_l, SIZE.icon_l).child(icon(
            glyph,
            IconStyle::Outlined,
            SIZE.icon_l,
            theme.scheme.on_surface_variant,
        )))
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

/// Cover art, what is playing and transport controls.
fn media_row(
    player: &MediaPlayer,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let art = player
        .art_path
        .as_ref()
        .and_then(|path| state.pictures.get(&PictureKey::File(path.into())));
    let cover = match art {
        Some(id) => image(id, ImageStyle::default())
            .size(m::ART, m::ART)
            .flex_shrink(0.0)
            .rounded(RADII.sm),
        None => box_()
            .size(m::ART, m::ART)
            .flex_shrink(0.0)
            .items_center()
            .justify_center()
            .rounded(RADII.sm)
            .bg(theme.veil())
            .child(icon(
                Icon::MusicNote,
                IconStyle::Outlined,
                SIZE.icon_m,
                theme.scheme.on_surface_variant,
            )),
    };
    let subtitle = if player.artist.is_empty() {
        &player.app
    } else {
        &player.artist
    };
    let texts = col()
        .flex_1()
        .min_w(0.0)
        .clip()
        .child(text(
            player.title.clone(),
            TypeStyle::LABEL_L,
            Rgba::from_color(theme.scheme.on_surface),
        ))
        .child(text(
            subtitle.clone(),
            TypeStyle::BODY_S,
            Rgba::from_color(theme.scheme.on_surface_variant),
        ));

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
                on_click: Some(Box::new(message(QsMessage::Media(action)))),
            },
        )
    };
    let play = if player.playing {
        Icon::Pause
    } else {
        Icon::PlayArrow
    };
    let controls = row()
        .items_center()
        .flex_shrink(0.0)
        .child(button(
            "qs-media-previous",
            Icon::SkipPrevious,
            ButtonTone::Text,
            player.can_previous,
            MediaAction::Previous,
        ))
        .child(button(
            "qs-media-play",
            play,
            ButtonTone::Tonal,
            true,
            MediaAction::PlayPause,
        ))
        .child(button(
            "qs-media-next",
            Icon::SkipNext,
            ButtonTone::Text,
            player.can_next,
            MediaAction::Next,
        ));

    row()
        .gap(m::GAP)
        .items_center()
        .child(cover)
        .child(texts)
        .child(controls)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration_label(59), "0 m");
        assert_eq!(duration_label(12 * 60), "12 m");
        assert_eq!(duration_label(3 * 3600 + 5 * 60), "3 h 05 m");
    }
}
