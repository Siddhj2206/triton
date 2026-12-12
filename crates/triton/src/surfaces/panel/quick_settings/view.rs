use super::*;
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

pub(super) fn message(message: QsMessage) -> impl Fn() -> ShellMessage + 'static {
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
pub(crate) fn awake_status(state: &ShellState) -> Option<String> {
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

pub(crate) fn profile_icon(profile: PowerProfile) -> Icon {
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
