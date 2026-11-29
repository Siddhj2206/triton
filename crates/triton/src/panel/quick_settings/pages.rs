//! The Wi-Fi, Bluetooth and sound sub-pages.

use std::time::Duration;

use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::quick_settings as m;
use triton_design::motion::{Easing, Spring};
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Element, Keyframes, NodeKey, Rgba, SubtreeTransform, Theme, ViewContext, col, icon, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, IconButton, ListFill, PASSWORD_SHAKE_AMPLITUDE, PasswordField,
    ScrollAreaOptions, SliderOptions, SliderSurface, button, empty_state, icon_button, list_group,
    list_row, list_row_text, password_field, scroll_area, slider, switch,
};
use triton_services::{AccessPoint, AudioDevice, BluetoothDevice, DeviceKind, LinkState};

use super::{Join, Page, QsMessage, State, message, password_key};
use crate::keys::KeyPress;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// How far a sub-page slides in from the right.
const SLIDE: f32 = 24.0;

type Rows = Vec<Element<ShellMessage>>;

fn content_width() -> f32 {
    m::WIDTH - 2.0 * m::PAD
}

pub(super) fn wifi(
    view: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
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
            rows.push(network_row(ap, state));
            if ap.state == LinkState::Connected {
                rows.push(connected_actions(ap, theme, ctx));
            }
            if let Some(join) = join {
                let failed = net.failed_ssid.as_ref() == Some(&ap.ssid) && !join.submitted;
                rows.push(join_row(join, failed, theme, ctx));
            }
        }
        list("qs-wifi-list", rows, theme, ctx)
    };

    page("qs-page-wifi", "Wi-Fi", trailing, body, theme, ctx)
}

pub(super) fn bluetooth(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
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
        let rows = bt.devices.iter().map(|d| device_row(d, theme)).collect();
        list("qs-bluetooth-list", rows, theme, ctx)
    };
    page("qs-page-bluetooth", "Bluetooth", trailing, body, theme, ctx)
}

pub(super) fn sound(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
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
        body = body
            .child(section("Output", theme))
            .child(list("qs-output-list", rows, theme, ctx));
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
                )
            })
            .collect();
        body = body
            .child(section("Input", theme))
            .child(list("qs-input-list", rows, theme, ctx))
            .child(mic_level(state, ctx));
    }
    page("qs-page-sound", "Sound", Vec::new(), body, theme, ctx)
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
        .animate_from(NodeKey::named(key), SLIDE, 0.0, Spring::SPATIAL);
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

fn section(title: &str, theme: &Theme) -> Element<ShellMessage> {
    text(
        title.to_owned(),
        TypeStyle::LABEL_S,
        theme.scheme.on_surface_variant,
    )
}

/// A grouped list that scrolls only once it outgrows the panel.
fn list(
    key: &'static str,
    rows: Rows,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let estimate = rows.len() as f32 * SIZE.list_row_min;
    let group = list_group(ListFill::Veil, theme, rows);
    if estimate <= m::LIST_MAX {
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
        ListFill::Veil,
        selected,
        theme,
        Some(Box::new(message(action))),
        children,
    )
}

fn signal_icon(strength: u8) -> Icon {
    match strength {
        0..=30 => Icon::NetworkWifi1Bar,
        31..=55 => Icon::NetworkWifi2Bar,
        56..=80 => Icon::NetworkWifi3Bar,
        _ => Icon::NetworkWifi,
    }
}

fn network_row(ap: &AccessPoint, state: &ShellState) -> Element<ShellMessage> {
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
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let offset = if join.failures > 0 {
        let a = PASSWORD_SHAKE_AMPLITUDE;
        let shake = Keyframes::new(Duration::from_millis(300), 0.0_f32)
            .at(0.2, -a, Easing::Linear)
            .at(0.45, a, Easing::Linear)
            .at(0.7, -a * 0.5, Easing::Linear)
            .at(1.0, 0.0, Easing::Linear);
        ctx.anim
            .keyframes_with_trigger(NodeKey::named("qs-join-shake"), &shake, join.failures)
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
    row()
        .p(triton_engine::Edges::xy(m::GAP, m::GAP))
        .transform(SubtreeTransform {
            translate_x: offset,
            ..SubtreeTransform::IDENTITY
        })
        .child(row().w(content_width() - 2.0 * m::GAP).child(field))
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

fn device_row(device: &BluetoothDevice, theme: &Theme) -> Element<ShellMessage> {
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
    )
}

fn audio_row(
    prefix: &str,
    device: &AudioDevice,
    glyph: Icon,
    action: QsMessage,
    theme: &Theme,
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
    )
}

fn mic_level(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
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
    let width = content_width() - SIZE.control_s - m::GAP;
    row().gap(m::GAP).items_center().child(mute).child(slider(
        NodeKey::named("qs-mic"),
        f32::from(audio.mic_volume.min(100)) / 100.0,
        width,
        SliderOptions {
            surface: SliderSurface::OnGlass,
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
