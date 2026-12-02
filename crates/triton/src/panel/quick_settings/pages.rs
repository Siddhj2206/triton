//! The Wi-Fi, Bluetooth, sound, power, Caffeinate and VPN sub-pages.

use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::quick_settings as m;
use triton_design::motion::Motion;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Element, NodeKey, Rgba, SubtreeTransform, Theme, ViewContext, col, icon, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, IconButton, ListFill, PasswordField, ScrollAreaOptions,
    SearchField, SearchMode, SliderOptions, SliderSurface, button, empty_state, icon_button,
    list_group, list_row, list_row_text, password_field, scroll_area, search_field, slider, switch,
};
use triton_services::{AccessPoint, AudioDevice, BluetoothDevice, DeviceKind, LinkState};

use super::{Join, Page, QsMessage, State, identity_key, message, password_key};
use crate::keys::KeyPress;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// How far a sub-page slides in from the right.
const SLIDE: f32 = 24.0;

type Rows = Vec<Element<ShellMessage>>;

/// Where a page's controls are shown: the panel, or a Settings page.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Host {
    pub width: f32,
    /// Long lists scroll in place; otherwise whatever holds them does.
    pub scrolls: bool,
    pub fill: ListFill,
    pub slider: SliderSurface,
}

const PANEL: Host = Host {
    width: m::WIDTH - 2.0 * m::PAD,
    scrolls: true,
    fill: ListFill::Veil,
    slider: SliderSurface::OnGlass,
};

pub(super) fn wifi(
    view: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (trailing, body) = wifi_content(view, state, PANEL, ctx);
    page("qs-page-wifi", "Wi-Fi", trailing, body, &state.theme, ctx)
}

/// The Wi-Fi switch and scan button, and the networks.
pub(crate) fn wifi_content(
    view: &State,
    state: &ShellState,
    host: Host,
    ctx: &mut ViewContext<'_>,
) -> (Rows, Element<ShellMessage>) {
    let net = &state.system.network;
    let theme = &state.theme;
    let mut trailing = Vec::new();
    if net.wifi_enabled {
        trailing.push(icon_action(
            "qs-wifi-scan",
            Icon::Sync,
            net.scanning,
            QsMessage::Scan,
            theme,
            ctx,
        ));
    }
    trailing.push(switch(
        NodeKey::named("qs-wifi-switch"),
        net.wifi_enabled,
        false,
        theme,
        ctx.interaction,
        ctx.anim,
        message(QsMessage::ToggleWifi),
    ));

    let body = if !net.wifi_enabled {
        placeholder(
            Icon::WifiOff,
            "Wi-Fi is off",
            "Turn it on to see networks",
            theme,
        )
    } else if net.access_points.is_empty() {
        let title = if net.scanning {
            "Searching…"
        } else {
            "No networks found"
        };
        placeholder(Icon::Wifi, title, "Networks in range appear here", theme)
    } else {
        let mut rows = Rows::new();
        for ap in &net.access_points {
            let join = view.join.as_ref().filter(|j| j.ssid == ap.ssid);
            rows.push(network_row(ap, state, host.fill));
            if ap.state == LinkState::Connected {
                rows.push(connected_actions(ap, theme, ctx));
            }
            if let Some(join) = join {
                let failed = net.failed_ssid.as_ref() == Some(&ap.ssid) && !join.submitted;
                rows.push(join_row(join, failed, host, theme, ctx));
            }
        }
        list("qs-wifi-list", rows, host, theme, ctx)
    };

    (trailing, body)
}

pub(super) fn bluetooth(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let (trailing, body) = bluetooth_content(state, PANEL, ctx);
    page(
        "qs-page-bluetooth",
        "Bluetooth",
        trailing,
        body,
        &state.theme,
        ctx,
    )
}

/// The Bluetooth switch, and the devices.
pub(crate) fn bluetooth_content(
    state: &ShellState,
    host: Host,
    ctx: &mut ViewContext<'_>,
) -> (Rows, Element<ShellMessage>) {
    let bt = &state.system.bluetooth;
    let theme = &state.theme;
    let trailing = vec![switch(
        NodeKey::named("qs-bluetooth-switch"),
        bt.powered,
        false,
        theme,
        ctx.interaction,
        ctx.anim,
        message(QsMessage::ToggleBluetooth),
    )];
    let body = if !bt.powered {
        placeholder(
            Icon::BluetoothDisabled,
            "Bluetooth is off",
            "Turn it on to connect devices",
            theme,
        )
    } else if bt.devices.is_empty() {
        let title = if bt.discovering {
            "Searching…"
        } else {
            "No devices found"
        };
        placeholder(
            Icon::Bluetooth,
            title,
            "Put your device in pairing mode",
            theme,
        )
    } else {
        let rows = bt
            .devices
            .iter()
            .map(|d| device_row(d, theme, host.fill))
            .collect();
        list("qs-bluetooth-list", rows, host, theme, ctx)
    };
    (trailing, body)
}

pub(super) fn sound(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let body = sound_content(state, PANEL, ctx);
    page(
        "qs-page-sound",
        "Sound",
        Vec::new(),
        body,
        &state.theme,
        ctx,
    )
}

/// The outputs and inputs to choose from, and the microphone's level.
pub(crate) fn sound_content(
    state: &ShellState,
    host: Host,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let audio = &state.system.audio;
    let theme = &state.theme;
    let mut rows = Rows::new();
    for device in &audio.outputs {
        rows.push(audio_row(
            "qs-output",
            device,
            Icon::Speaker,
            QsMessage::SelectOutput(device.id.clone()),
            theme,
            host.fill,
        ));
    }
    let mut body = col().gap(m::GAP);
    if rows.is_empty() {
        body = body.child(placeholder(
            Icon::VolumeOff,
            "No output devices",
            "Plug in speakers or headphones",
            theme,
        ));
    } else {
        body = body.child(section("Output", host, theme)).child(list(
            "qs-output-list",
            rows,
            host,
            theme,
            ctx,
        ));
    }
    if !audio.inputs.is_empty() {
        let rows = audio
            .inputs
            .iter()
            .map(|device| {
                audio_row(
                    "qs-input",
                    device,
                    Icon::Mic,
                    QsMessage::SelectInput(device.id.clone()),
                    theme,
                    host.fill,
                )
            })
            .collect();
        body = body
            .child(section("Input", host, theme))
            .child(list("qs-input-list", rows, host, theme, ctx))
            .child(mic_level(state, host, ctx));
    }
    body
}

pub(super) fn power(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let power = &state.system.power;
    let rows: Rows = power
        .profiles
        .iter()
        .map(|&profile| {
            let active = power.active_profile == Some(profile);
            entry(
                NodeKey::named(&format!("qs-profile-{}", profile.wire_name())),
                super::profile_icon(profile),
                profile.label(),
                None,
                active.then_some(Icon::Check),
                active,
                QsMessage::SelectPowerProfile(profile),
                theme,
                PANEL.fill,
            )
        })
        .collect();
    let body = list("qs-profile-list", rows, PANEL, theme, ctx);
    page("qs-page-power", "Power mode", Vec::new(), body, theme, ctx)
}

/// The times Caffeinate can be on for, in minutes; none is until turned off.
pub(crate) const AWAKE_FOR: [(u32, &str); 7] = [
    (15, "15 minutes"),
    (30, "30 minutes"),
    (60, "1 hour"),
    (120, "2 hours"),
    (240, "4 hours"),
    (480, "8 hours"),
    (0, "Until turned off"),
];

pub(super) fn caffeinate(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let awake = state.keep_awake;
    let trailing = vec![switch(
        NodeKey::named("qs-caffeinate-switch"),
        awake.on(),
        false,
        theme,
        ctx.interaction,
        ctx.anim,
        message(QsMessage::ToggleKeepAwake),
    )];
    let status = super::awake_status(state).unwrap_or_else(|| {
        "Nothing dims, locks or sleeps for being idle. Pick how long".to_owned()
    });
    let mut rows: Rows = AWAKE_FOR
        .iter()
        .map(|&(minutes, label)| {
            let current = minutes == 0 && awake == crate::prefs::Timed::On;
            entry(
                NodeKey::named(&format!("qs-awake-{minutes}")),
                if minutes == 0 {
                    Icon::Coffee
                } else {
                    Icon::Schedule
                },
                label,
                None,
                current.then_some(Icon::Check),
                current,
                QsMessage::KeepAwakeFor(minutes),
                theme,
                PANEL.fill,
            )
        })
        .collect();
    rows.push(entry(
        NodeKey::named("qs-awake-lid"),
        Icon::LaptopMac,
        "Stay awake with the lid closed",
        Some("While Caffeinate is on"),
        state.keep_awake_lid.then_some(Icon::Check),
        false,
        QsMessage::KeepAwakeLid(!state.keep_awake_lid),
        theme,
        PANEL.fill,
    ));
    let body = col()
        .gap(m::GAP)
        .child(text(
            status,
            TypeStyle::BODY_M,
            theme.scheme.on_surface_variant,
        ))
        .child(list("qs-awake-list", rows, PANEL, theme, ctx));
    page(
        "qs-page-caffeinate",
        "Caffeinate",
        trailing,
        body,
        theme,
        ctx,
    )
}

pub(super) fn vpn(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let rows: Rows = state
        .system
        .network
        .vpns
        .iter()
        .map(|vpn| {
            let on = vpn.state == LinkState::Connected;
            let status = (vpn.state == LinkState::Connecting).then_some("Connecting…");
            entry(
                NodeKey::named(&format!("qs-vpn-{}", vpn.id)),
                Icon::VpnKey,
                &vpn.name,
                status,
                on.then_some(Icon::Check),
                on,
                QsMessage::SelectVpn(vpn.id.clone()),
                theme,
                PANEL.fill,
            )
        })
        .collect();
    let body = list("qs-vpn-list", rows, PANEL, theme, ctx);
    page("qs-page-vpn", "VPN", Vec::new(), body, theme, ctx)
}

/// Back, title and the page's own controls above `body`, sliding in.
fn page(
    key: &'static str,
    title: &str,
    trailing: Rows,
    body: Element<ShellMessage>,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let offset = ctx
        .anim
        .animate_from(NodeKey::named(key), SLIDE, 0.0, Motion::ENTER);
    let back = icon_action(
        "qs-back",
        Icon::ArrowBack,
        false,
        QsMessage::Show(Page::Main),
        theme,
        ctx,
    );
    let header = row()
        .gap(m::GAP)
        .items_center()
        .child(back)
        .child(row().flex_1().child(text(
            title.to_owned(),
            TypeStyle::TITLE_M,
            theme.scheme.on_surface,
        )))
        .children(trailing);
    col()
        .id(NodeKey::named(key))
        .gap(m::GAP)
        .transform(SubtreeTransform {
            translate_x: offset,
            ..SubtreeTransform::IDENTITY
        })
        .child(header)
        .child(body)
}

fn icon_action(
    key: &'static str,
    glyph: Icon,
    disabled: bool,
    action: QsMessage,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    icon_button(
        theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(key),
            icon: glyph,
            toggled: false,
            tone: ButtonTone::Text,
            size: ButtonSize::S,
            disabled,
            on_click: Some(Box::new(message(action))),
        },
    )
}

fn placeholder(glyph: Icon, title: &str, subtitle: &str, theme: &Theme) -> Element<ShellMessage> {
    col()
        .py(m::GAP)
        .child(empty_state(Some(glyph), title, Some(subtitle), theme))
}

/// The name over a list, as whatever holds it names its groups.
fn section(title: &str, host: Host, theme: &Theme) -> Element<ShellMessage> {
    if host.scrolls {
        return text(
            title.to_uppercase(),
            TypeStyle::LABEL_S,
            theme.scheme.on_surface_variant,
        );
    }
    row().px(m::PAD).child(text(
        title.to_owned(),
        TypeStyle::LABEL_L,
        theme.scheme.primary,
    ))
}

/// A grouped list that scrolls only once it outgrows the panel.
fn list(
    key: &'static str,
    rows: Rows,
    host: Host,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let estimate = rows.len() as f32 * SIZE.list_row_min;
    let group = list_group(host.fill, theme, rows);
    if !host.scrolls || estimate <= m::LIST_MAX {
        return group;
    }
    scroll_area(
        NodeKey::named(key),
        m::LIST_MAX,
        ScrollAreaOptions {
            bleed: m::PAD,
            ..ScrollAreaOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        [group.flex_shrink(0.0)],
    )
}

/// Leading glyph, two lines of text and an optional trailing glyph.
#[expect(
    clippy::too_many_arguments,
    reason = "one row's content, spelled out at each of the three call sites"
)]
fn entry(
    key: NodeKey,
    lead: Icon,
    title: &str,
    supporting: Option<&str>,
    trail: Option<Icon>,
    selected: bool,
    action: QsMessage,
    theme: &Theme,
    fill: ListFill,
) -> Element<ShellMessage> {
    let color = Rgba::from_color(if selected {
        theme.scheme.on_secondary_container
    } else {
        theme.scheme.on_surface_variant
    });
    let glyph = |g| icon(g, IconStyle::Outlined, SIZE.icon_m, color);
    let mut children = vec![
        glyph(lead),
        // Names are arbitrary: cut them rather than push the glyph out.
        row()
            .flex_1()
            .min_w(0.0)
            .child(list_row_text(title, supporting, selected, theme)),
    ];
    children.extend(trail.map(glyph));
    list_row(
        key,
        fill,
        selected,
        theme,
        Some(Box::new(message(action))),
        children,
    )
}

pub(crate) fn signal_icon(strength: u8) -> Icon {
    match strength {
        0..=30 => Icon::NetworkWifi1Bar,
        31..=55 => Icon::NetworkWifi2Bar,
        56..=80 => Icon::NetworkWifi3Bar,
        _ => Icon::NetworkWifi,
    }
}

fn network_row(ap: &AccessPoint, state: &ShellState, fill: ListFill) -> Element<ShellMessage> {
    let failed = state.system.network.failed_ssid.as_ref() == Some(&ap.ssid);
    let status = match ap.state {
        LinkState::Connected => Some("Connected"),
        LinkState::Connecting => Some("Connecting…"),
        LinkState::Idle if failed => Some("Couldn’t connect"),
        LinkState::Idle if ap.saved => Some("Saved"),
        LinkState::Idle => None,
    };
    let connected = ap.state == LinkState::Connected;
    let trail = if connected {
        Some(Icon::Check)
    } else {
        ap.secure.then_some(Icon::Lock)
    };
    entry(
        NodeKey::named(&format!("qs-net-{}", ap.ssid)),
        signal_icon(ap.strength),
        &ap.ssid,
        status,
        trail,
        connected,
        QsMessage::SelectNetwork(ap.ssid.clone()),
        &state.theme,
        fill,
    )
}

fn connected_actions(
    ap: &AccessPoint,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let mut action = |key: &'static str, label: &str, msg| {
        button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named(key),
                label: label.to_owned(),
                tone: ButtonTone::Text,
                size: ButtonSize::S,
                on_click: Some(Box::new(message(msg))),
                ..Button::default()
            },
        )
    };
    row()
        .justify_end()
        .p(triton_engine::Edges::xy(m::GAP, m::GAP * 0.5))
        .gap(m::GAP)
        .child(action(
            "qs-forget",
            "Forget",
            QsMessage::Forget(ap.ssid.clone()),
        ))
        .child(action("qs-disconnect", "Disconnect", QsMessage::Disconnect))
}

/// The password prompt under the network being joined.
fn join_row(
    join: &Join,
    failed: bool,
    host: Host,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let offset = if join.failures > 0 {
        crate::signin::shake("qs-join-shake", join.failures, ctx)
    } else {
        0.0
    };
    let field = password_field(
        &join.input,
        PasswordField {
            key: password_key(),
            placeholder: "Password".to_owned(),
            revealed: join.revealed,
            error: failed.then(|| "Wrong password".to_owned()),
            caps_lock_override: None,
            on_toggle_reveal: Some(Box::new(message(QsMessage::JoinReveal))),
            on_submit: Some(Box::new(message(QsMessage::JoinSubmit))),
            on_event: Some(Box::new(|event| {
                KeyPress::from_event(event)
                    .map(|press| ShellMessage::QuickSettings(QsMessage::JoinKey(press)))
            })),
        },
        theme,
        ctx.interaction,
        ctx.anim,
        ctx.text,
    );
    let identity = join.identity.as_ref().map(|identity| {
        search_field(
            identity,
            SearchField {
                key: identity_key(),
                placeholder: "User name".to_owned(),
                mode: SearchMode::Command,
                keycap_hint: None,
                on_clear: None,
                on_event: Some(Box::new(|event| {
                    KeyPress::from_event(event)
                        .map(|press| ShellMessage::QuickSettings(QsMessage::JoinIdentity(press)))
                })),
            },
            theme,
            ctx.interaction,
            ctx.text,
        )
    });
    col()
        .p(triton_engine::Edges::xy(m::GAP, m::GAP))
        .gap(m::GAP)
        .w(host.width)
        .transform(SubtreeTransform {
            translate_x: offset,
            ..SubtreeTransform::IDENTITY
        })
        .child_opt(identity)
        .child(field)
}

fn kind_icon(kind: DeviceKind) -> Icon {
    match kind {
        DeviceKind::Audio => Icon::Headphones,
        DeviceKind::Phone => Icon::Smartphone,
        DeviceKind::Computer => Icon::LaptopMac,
        DeviceKind::Keyboard => Icon::Keyboard,
        DeviceKind::Mouse => Icon::Mouse,
        DeviceKind::Gamepad => Icon::SportsEsports,
        DeviceKind::Other => Icon::Bluetooth,
    }
}

fn device_row(device: &BluetoothDevice, theme: &Theme, fill: ListFill) -> Element<ShellMessage> {
    let connected = device.state == LinkState::Connected;
    let status = match (device.state, device.battery) {
        (LinkState::Connected, Some(battery)) => format!("Connected · {battery}%"),
        (LinkState::Connected, None) => "Connected".to_owned(),
        (LinkState::Connecting, _) => "Connecting…".to_owned(),
        (LinkState::Idle, _) if device.paired => "Paired".to_owned(),
        (LinkState::Idle, _) => "Available".to_owned(),
    };
    entry(
        NodeKey::named(&format!("qs-device-{}", device.id)),
        kind_icon(device.kind),
        &device.name,
        Some(&status),
        connected.then_some(Icon::Check),
        connected,
        QsMessage::ToggleDevice(device.id.clone()),
        theme,
        fill,
    )
}

fn audio_row(
    prefix: &str,
    device: &AudioDevice,
    glyph: Icon,
    action: QsMessage,
    theme: &Theme,
    fill: ListFill,
) -> Element<ShellMessage> {
    entry(
        NodeKey::named(&format!("{prefix}-{}", device.id)),
        glyph,
        &device.label,
        None,
        device.is_default.then_some(Icon::Check),
        device.is_default,
        action,
        theme,
        fill,
    )
}

fn mic_level(state: &ShellState, host: Host, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let audio = &state.system.audio;
    let theme = &state.theme;
    let glyph = if audio.mic_muted {
        Icon::MicOff
    } else {
        Icon::Mic
    };
    let mute = icon_action(
        "qs-mic-mute",
        glyph,
        false,
        QsMessage::ToggleMicMute,
        theme,
        ctx,
    );
    let width = host.width - SIZE.control_s - m::GAP;
    row().gap(m::GAP).items_center().child(mute).child(slider(
        NodeKey::named("qs-mic"),
        f32::from(audio.mic_volume.min(100)) / 100.0,
        width,
        SliderOptions {
            surface: host.slider,
            ..SliderOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        |v| {
            let percent = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
            ShellMessage::QuickSettings(QsMessage::SetMicVolume(percent))
        },
    ))
}
