//! The Wi-Fi, Bluetooth, sound, power, Caffeinate and VPN sub-pages.

use crate::metric::quick_settings as m;
use triton_design::icon::{Icon, IconStyle};
use triton_design::motion::Motion;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, NodeKey, Rgba, SubtreeTransform, ViewContext, col, icon, row, text};
use triton_kit::Theme;
use triton_kit::{
    Button, ButtonSize, ButtonTone, IconButton, ListFill, PasswordField, ScrollAreaOptions,
    ScrollExtent, SearchField, SearchMode, SegmentedItem, SegmentedStyle, SliderOptions,
    SliderSurface, button, empty_state, icon_button, list_group, list_row, list_row_text,
    password_field, scroll_area, search_field, segmented, slider, switch,
};
use triton_kit::{SectionStyle, section_header};
use triton_services::{
    AccessPoint, AudioCard, AudioDevice, BluetoothDevice, CardProfile, DeviceKind, LinkState,
};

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
        use triton_kit::MotionExt as _;
        trailing.push(
            icon_action(
                "qs-wifi-scan",
                Icon::Sync,
                net.scanning,
                QsMessage::Scan,
                theme,
                ctx,
            )
            .cycle_rotate("qs-wifi-scan-phase", net.scanning, ctx.anim),
        );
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

    let shared = state.system.wifi_share.as_ref().filter(|_| view.sharing);
    let body = if let Some(shared) = shared {
        share_card(shared, host, theme, ctx)
    } else if !net.wifi_enabled {
        placeholder(
            Icon::WifiOff,
            "Wi-Fi is off",
            "Turn it on to see networks",
            theme,
        )
    } else if let Some(name) = &net.hotspot {
        col().gap(m::GAP).child(placeholder(
            Icon::Wifi,
            "Sharing this connection",
            &format!("Others can join “{name}”"),
            theme,
        ))
    } else if net.access_points.is_empty() {
        let title = if net.scanning {
            "Searching…"
        } else {
            "No networks found"
        };
        placeholder(Icon::Wifi, title, "Networks in range appear here", theme)
    } else {
        let mut rows = Rows::new();
        if net.portal {
            rows.push(entry(
                NodeKey::named("qs-wifi-portal"),
                Icon::Info,
                "Log in to network",
                Some("This network asks you to sign in first"),
                Some(Icon::ChevronRight),
                false,
                QsMessage::OpenPortal,
                theme,
                host.fill,
            ));
        }
        for ap in &net.access_points {
            let join = view.join.as_ref().filter(|j| j.ssid == ap.ssid);
            let open = view.network.as_ref() == Some(&ap.ssid);
            rows.push(network_row(ap, state, open, host.fill, ctx));
            // One in use or being joined can always be stopped; a saved one
            // can be changed without joining it.
            if ap.state != LinkState::Idle || (ap.saved && open) {
                rows.push(network_actions(ap, state, ctx));
            }
            if let Some(join) = join {
                let failed = net.failed_ssid.as_ref() == Some(&ap.ssid) && !join.submitted;
                rows.push(join_row(join, failed, host, theme, ctx));
            }
        }
        list("qs-wifi-list", rows, host, theme, ctx)
    };
    // Sharing the connection, beneath whatever the page shows.
    let body = if net.wifi_enabled && shared.is_none() {
        col()
            .gap(m::GAP)
            .child(body)
            .child(hotspot_row(net.hotspot.as_deref(), host, theme, ctx))
    } else {
        body
    };

    (trailing, body)
}

pub(super) fn bluetooth(
    view: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (trailing, body) = bluetooth_content(state, view.device.as_deref(), PANEL, ctx);
    page(
        "qs-page-bluetooth",
        "Bluetooth",
        trailing,
        body,
        &state.theme,
        ctx,
    )
}

/// The Bluetooth switch, and the devices, or the one `open` at length.
pub(crate) fn bluetooth_content(
    state: &ShellState,
    open: Option<&str>,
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
    } else if let Some(device) = open.and_then(|id| bt.devices.iter().find(|d| d.id == id)) {
        device_details(device, state, host, ctx)
    } else {
        let rows = bt
            .devices
            .iter()
            .map(|d| device_row(d, theme, host.fill, ctx))
            .collect();
        list("qs-bluetooth-list", rows, host, theme, ctx)
    };
    (trailing, body)
}

/// One device at length: how it connects, its sound, and forgetting it
/// (dux-shell's `BluetoothDetail.qml`).
fn device_details(
    device: &BluetoothDevice,
    state: &ShellState,
    host: Host,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let id = device.id.clone();
    let back = icon_action(
        "qs-device-back",
        Icon::ArrowBack,
        false,
        QsMessage::DeviceDetails(None),
        theme,
        ctx,
    );
    let head = row()
        .gap(m::GAP)
        .items_center()
        .child(back)
        .child(icon(
            kind_icon(device.kind),
            IconStyle::Outlined,
            SIZE.icon_m,
            Rgba::from_color(theme.scheme.on_surface_variant),
        ))
        .child(row().flex_1().min_w(0.0).child(list_row_text(
            &device.name,
            Some(&device_status(device)),
            false,
            theme,
        )));
    let connected = device.state == LinkState::Connected;
    let mut rows = vec![entry(
        NodeKey::named("qs-device-link"),
        if connected {
            Icon::BluetoothDisabled
        } else {
            Icon::BluetoothConnected
        },
        if connected { "Disconnect" } else { "Connect" },
        None,
        None,
        false,
        QsMessage::ToggleDevice(id.clone()),
        theme,
        host.fill,
    )];
    if device.paired {
        let trusted = device.trusted;
        let toggle = QsMessage::TrustDevice(id.clone(), !trusted);
        rows.push(list_row(
            NodeKey::named("qs-device-trust"),
            host.fill,
            false,
            theme,
            Some(ClickHandler::new(message(toggle.clone()))),
            [
                icon(
                    Icon::Sync,
                    IconStyle::Outlined,
                    SIZE.icon_m,
                    Rgba::from_color(theme.scheme.on_surface_variant),
                ),
                row().flex_1().min_w(0.0).child(list_row_text(
                    "Connect automatically",
                    Some("Without asking, when it is in range"),
                    false,
                    theme,
                )),
                switch(
                    NodeKey::named("qs-device-trust-switch"),
                    trusted,
                    false,
                    theme,
                    ctx.interaction,
                    ctx.anim,
                    message(toggle),
                ),
            ],
        ));
    }
    let mut body = col()
        .gap(m::GAP)
        .child(head)
        .child(list_group(host.fill, theme, rows));
    let card = device
        .address
        .as_deref()
        .and_then(|address| state.system.audio.bluetooth_card(address))
        .filter(|card| connected && card.profiles.len() > 1);
    if let Some(card) = card {
        body = body.child(section("Sound", host, theme)).child(list_group(
            host.fill,
            theme,
            profile_rows(card, theme, host.fill),
        ));
    }
    if device.paired {
        let forget = button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("qs-device-forget"),
                label: "Forget this device".to_owned(),
                lead_icon: Some(Icon::Delete),
                trail_icon: None,
                tone: ButtonTone::Destructive,
                size: ButtonSize::S,
                disabled: false,
                on_click: Some(ClickHandler::new(message(QsMessage::ForgetDevice(id)))),
            },
        );
        body = body.child(row().justify_end().child(forget));
    }
    body
}

/// A card profile in words: a Bluetooth headset's says what it is for and
/// with which codec.
fn profile_words(profile: &CardProfile) -> (String, Option<&'static str>) {
    let codec = profile
        .label
        .rsplit_once("codec ")
        .map(|(_, codec)| codec.trim_end_matches(')').trim().to_owned());
    let with = |what: &str| match &codec {
        Some(codec) => format!("{what} · {codec}"),
        None => what.to_owned(),
    };
    if profile.name.starts_with("a2dp") {
        (with("Music"), Some("Best sound, without the microphone"))
    } else if profile.name.starts_with("headset") {
        (with("Calls"), Some("With the microphone, plainer sound"))
    } else {
        (profile.label.clone(), None)
    }
}

/// A card's profiles to choose from, the one in use checked.
fn profile_rows(card: &AudioCard, theme: &Theme, fill: ListFill) -> Rows {
    card.profiles
        .iter()
        .map(|profile| {
            let (title, note) = profile_words(profile);
            let on = profile.name == card.active;
            let glyph = if profile.name.starts_with("headset") {
                Icon::HeadsetMic
            } else if profile.name.starts_with("a2dp") {
                Icon::MusicNote
            } else {
                Icon::Tune
            };
            entry(
                NodeKey::named(&format!("qs-profile-{}", profile.name)),
                glyph,
                &title,
                note,
                on.then_some(Icon::Check),
                on,
                QsMessage::SetCardProfile(card.name.clone(), profile.name.clone()),
                theme,
                fill,
            )
        })
        .collect()
}

/// A device's connectors as one connected group, when it has a choice.
fn port_picker(
    key: &str,
    device: &AudioDevice,
    input: bool,
    host: Host,
    theme: &Theme,
) -> Option<Element<ShellMessage>> {
    if device.ports.len() < 2 {
        return None;
    }
    let chosen = device
        .ports
        .iter()
        .position(|p| Some(&p.name) == device.port.as_ref());
    let items = device
        .ports
        .iter()
        .map(|port| SegmentedItem {
            icon: None,
            label: Some(port.label.clone()),
            on_click: Some(ClickHandler::new(message(QsMessage::SetPort(
                input,
                device.id.clone(),
                port.name.clone(),
            )))),
        })
        .collect();
    let group = segmented(
        NodeKey::named(key),
        SegmentedStyle::Veil,
        chosen,
        theme,
        items,
    );
    Some(
        col()
            .gap(m::GAP)
            .child(section("Port", host, theme))
            .child(row().w(host.width).child(group.flex_1())),
    )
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
        // How the output in use is reached, and how its card is used.
        if let Some(output) = audio.outputs.iter().find(|d| d.is_default) {
            body = body.child_opt(port_picker("qs-output-port", output, false, host, theme));
            if let Some(card) = audio.card_of(output).filter(|c| c.profiles.len() > 1) {
                body = body
                    .child(section("Profile", host, theme))
                    .child(list_group(
                        host.fill,
                        theme,
                        profile_rows(card, theme, host.fill),
                    ));
            }
        }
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
        let port = audio
            .inputs
            .iter()
            .find(|d| d.is_default)
            .and_then(|input| port_picker("qs-input-port", input, true, host, theme));
        body = body
            .child(section("Input", host, theme))
            .child(list("qs-input-list", rows, host, theme, ctx))
            .child_opt(port)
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
    (15, "15m"),
    (30, "30m"),
    (60, "1h"),
    (120, "2h"),
    (240, "4h"),
    (480, "8h"),
    (0, ""),
];

pub(super) fn caffeinate(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let awake = state.prefs.keep_awake;
    let trailing = vec![switch(
        NodeKey::named("qs-caffeinate-switch"),
        awake.on(),
        false,
        theme,
        ctx.interaction,
        ctx.anim,
        message(QsMessage::ToggleKeepAwake),
    )];
    let status = super::awake_status(state)
        .unwrap_or_else(|| "Nothing dims, locks or sleeps for being idle.".to_owned());
    // The running preset: on with no end is until turned off.
    let running = match awake {
        crate::prefs::Timed::Off => None,
        crate::prefs::Timed::On => Some(0),
        crate::prefs::Timed::Until(_) => state.keep_awake_chosen.filter(|&m| m != 0),
    };
    let items = AWAKE_FOR
        .iter()
        .map(|&(minutes, label)| SegmentedItem {
            icon: (minutes == 0).then_some(Icon::Infinity),
            label: (minutes != 0).then(|| label.to_owned()),
            on_click: Some(ClickHandler::new(message(QsMessage::KeepAwakeFor(minutes)))),
        })
        .collect();
    let presets = triton_kit::segmented_animated(
        NodeKey::named("qs-awake-for"),
        SegmentedStyle::Veil,
        running.and_then(|r| AWAKE_FOR.iter().position(|&(m, _)| m == r)),
        theme,
        ctx.anim,
        items,
    );
    let lid = vec![entry(
        NodeKey::named("qs-awake-lid"),
        Icon::LaptopMac,
        "Stay awake with the lid closed",
        Some("While Caffeinate is on"),
        state.prefs.keep_awake_lid.then_some(Icon::Check),
        false,
        QsMessage::KeepAwakeLid(!state.prefs.keep_awake_lid),
        theme,
        PANEL.fill,
    )];
    let body = col()
        .gap(m::GAP)
        .child(
            text(status, TypeStyle::BODY_M, theme.scheme.on_surface_variant)
                .text_wrap()
                .w_full(),
        )
        .child(presets)
        .child(list("qs-awake-list", lid, PANEL, theme, ctx));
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
            on_click: Some(ClickHandler::new(message(action))),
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
    let style = if host.scrolls {
        SectionStyle::List
    } else {
        SectionStyle::Group
    };
    section_header(title, style, theme)
}

/// A grouped list that scrolls only once it outgrows the panel.
fn list(
    key: &'static str,
    rows: Rows,
    host: Host,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let group = list_group(host.fill, theme, rows);
    if !host.scrolls {
        return group;
    }
    scroll_area(
        NodeKey::named(key),
        ScrollExtent::AtMost(m::LIST_MAX),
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
        Some(ClickHandler::new(message(action))),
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

/// A click joins the network; a saved one's own button opens its settings.
fn network_row(
    ap: &AccessPoint,
    state: &ShellState,
    open: bool,
    fill: ListFill,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let failed = state.system.network.failed_ssid.as_ref() == Some(&ap.ssid);
    let status = match ap.state {
        LinkState::Connected => Some("Connected"),
        LinkState::Connecting => Some("Connecting…"),
        LinkState::Idle if failed => Some("Couldn’t connect"),
        LinkState::Idle if ap.saved && !ap.autoconnect => Some("Saved · Not automatic"),
        LinkState::Idle if ap.saved => Some("Saved"),
        LinkState::Idle => None,
    };
    let connected = ap.state == LinkState::Connected;
    let color = Rgba::from_color(if connected {
        theme.scheme.on_secondary_container
    } else {
        theme.scheme.on_surface_variant
    });
    let glyph = |g| icon(g, IconStyle::Outlined, SIZE.icon_m, color);
    let trail = if connected {
        Some(Icon::Check)
    } else {
        ap.secure.then_some(Icon::Lock)
    };
    let mut children = vec![
        glyph(signal_icon(ap.strength)),
        // Names are arbitrary: cut them rather than push the glyph out.
        row()
            .flex_1()
            .min_w(0.0)
            .child(list_row_text(&ap.ssid, status, connected, theme)),
    ];
    children.extend(trail.map(glyph));
    if ap.saved && ap.state == LinkState::Idle {
        let which = if open {
            Icon::ExpandLess
        } else {
            Icon::ExpandMore
        };
        children.push(icon_button(
            theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named(&format!("qs-net-options-{}", ap.ssid)),
                icon: which,
                toggled: false,
                tone: ButtonTone::Text,
                size: ButtonSize::S,
                disabled: false,
                on_click: Some(ClickHandler::new(message(QsMessage::NetworkOptions(
                    ap.ssid.clone(),
                )))),
            },
        ));
    }
    list_row(
        NodeKey::named(&format!("qs-net-{}", ap.ssid)),
        fill,
        connected,
        theme,
        Some(ClickHandler::new(message(QsMessage::SelectNetwork(
            ap.ssid.clone(),
        )))),
        children,
    )
}

/// The hotspot switch, and its code while it is on.
fn hotspot_row(
    name: Option<&str>,
    host: Host,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let on = name.is_some();
    let note = name.map_or_else(
        || "Share this connection with others".to_owned(),
        |name| format!("Sharing as “{name}”"),
    );
    let mut children = vec![
        icon(
            Icon::Wifi,
            IconStyle::Outlined,
            SIZE.icon_m,
            Rgba::from_color(theme.scheme.on_surface_variant),
        ),
        row()
            .flex_1()
            .min_w(0.0)
            .child(list_row_text("Hotspot", Some(&note), false, theme)),
    ];
    if let Some(name) = name {
        children.push(icon_button(
            theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named("qs-hotspot-share"),
                icon: Icon::QrCode,
                toggled: false,
                tone: ButtonTone::Text,
                size: ButtonSize::S,
                disabled: false,
                on_click: Some(ClickHandler::new(message(QsMessage::ShareWifi(Some(
                    name.to_owned(),
                ))))),
            },
        ));
    }
    children.push(switch(
        NodeKey::named("qs-hotspot-switch"),
        on,
        false,
        theme,
        ctx.interaction,
        ctx.anim,
        message(QsMessage::SetHotspot(!on)),
    ));
    list_group(
        host.fill,
        theme,
        vec![list_row(
            NodeKey::named("qs-hotspot"),
            host.fill,
            false,
            theme,
            Some(ClickHandler::new(message(QsMessage::SetHotspot(!on)))),
            children,
        )],
    )
}

/// A network as a QR code phones can join from, with its key spelled out.
fn share_card(
    shared: &triton_services::WifiShare,
    host: Host,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let size = (host.width * 0.6).min(240.0);
    let code = crate::util::qr::qr(&shared.qr_text(), size, RADII.md);
    let key = shared.password.as_ref().map_or_else(
        || "No password".to_owned(),
        |p| format!("Password: {}", p.expose()),
    );
    let done = button(
        theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("qs-share-done"),
            label: "Done".to_owned(),
            tone: ButtonTone::Veil,
            size: ButtonSize::S,
            on_click: Some(ClickHandler::new(message(QsMessage::ShareWifi(None)))),
            ..Button::default()
        },
    );
    col()
        .id(NodeKey::named("qs-share"))
        .items_center()
        .gap(m::GAP)
        .py(m::GAP)
        .child_opt(code)
        .child(text(
            shared.ssid.clone(),
            TypeStyle::TITLE_M,
            theme.scheme.on_surface,
        ))
        .child(text(
            key,
            TypeStyle::BODY_M,
            theme.scheme.on_surface_variant,
        ))
        .child(text(
            "Point a phone's camera at the code to join",
            TypeStyle::BODY_S,
            theme.scheme.on_surface_variant,
        ))
        .child(done)
}

/// A network at length, and what can be done with it: the one in use, the
/// one being joined, or a saved one opened.
fn network_actions(
    ap: &AccessPoint,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let net = &state.system.network;
    let address = net
        .links
        .iter()
        .find(|l| !l.wired)
        .and_then(|l| l.addresses.iter().find(|a| !a.contains(':')))
        .map(|a| a.split('/').next().unwrap_or(a).to_owned());
    let facts: Vec<String> = net
        .wifi_details
        .iter()
        .filter(|_| ap.state == LinkState::Connected)
        .flat_map(|d| {
            let band = if d.frequency_mhz >= 5900 {
                "6 GHz"
            } else if d.frequency_mhz >= 4900 {
                "5 GHz"
            } else {
                "2.4 GHz"
            };
            [
                band.to_owned(),
                format!("{} Mb/s", d.bitrate_mbps),
                d.security.clone(),
            ]
        })
        .chain(address.filter(|_| ap.state == LinkState::Connected))
        .collect();
    let auto = ap.autoconnect;
    let toggle = QsMessage::SetAutoconnect(ap.ssid.clone(), !auto);
    let autoconnect = row()
        .gap(m::GAP)
        .items_center()
        .child(row().flex_1().min_w(0.0).child(text(
            "Connect automatically",
            TypeStyle::BODY_M,
            theme.scheme.on_surface,
        )))
        .child(switch(
            NodeKey::named(&format!("qs-wifi-auto-{}", ap.ssid)),
            auto,
            false,
            theme,
            ctx.interaction,
            ctx.anim,
            message(toggle),
        ));
    let buttons = network_buttons(ap, theme, ctx);
    col()
        .gap(8.0)
        .p(triton_engine::Edges::xy(crate::metric::list::PAD_X, 10.0))
        .child_opt((!facts.is_empty()).then(|| {
            text(
                facts.join(" · "),
                TypeStyle::BODY_S,
                theme.scheme.on_surface_variant,
            )
        }))
        .child_opt(ap.saved.then_some(autoconnect))
        .child(buttons)
}

fn network_buttons(
    ap: &AccessPoint,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let mut action = |key: String, label: &str, msg| {
        button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named(&key),
                label: label.to_owned(),
                tone: ButtonTone::Text,
                size: ButtonSize::S,
                on_click: Some(ClickHandler::new(message(msg))),
                ..Button::default()
            },
        )
    };
    let stop = match ap.state {
        LinkState::Connected => Some("Disconnect"),
        // Gives up now rather than when the attempt times out, and keeps
        // the card free to find other networks.
        LinkState::Connecting => Some("Stop"),
        LinkState::Idle => None,
    };
    let saved = ap.saved.then(|| {
        [
            action(
                format!("qs-wifi-share-{}", ap.ssid),
                "Share",
                QsMessage::ShareWifi(Some(ap.ssid.clone())),
            ),
            action(
                format!("qs-forget-{}", ap.ssid),
                "Forget",
                QsMessage::Forget(ap.ssid.clone()),
            ),
        ]
    });
    row()
        .w_full()
        .justify_end()
        .gap(8.0)
        .children(saved.into_iter().flatten())
        .child_opt(
            stop.map(|label| action("qs-disconnect".to_owned(), label, QsMessage::Disconnect)),
        )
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
        crate::session::signin::shake("qs-join-shake", join.failures, ctx)
    } else {
        0.0
    };
    let field = password_field(
        theme,
        ctx.interaction,
        ctx.anim,
        ctx.text,
        &join.input,
        PasswordField {
            key: password_key(),
            placeholder: "Password".to_owned(),
            revealed: join.revealed,
            error: failed.then(|| "Wrong password".to_owned()),
            caps_lock_override: None,
            on_toggle_reveal: Some(ClickHandler::new(message(QsMessage::JoinReveal))),
            on_submit: Some(ClickHandler::new(message(QsMessage::JoinSubmit))),
            on_event: Some(Box::new(|event| {
                KeyPress::from_event(event)
                    .map(|press| ShellMessage::QuickSettings(QsMessage::JoinKey(press)))
            })),
            ..PasswordField::default()
        },
    );
    let identity = join.identity.as_ref().map(|identity| {
        search_field(
            theme,
            ctx.interaction,
            ctx.text,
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

fn device_status(device: &BluetoothDevice) -> String {
    match (device.state, device.battery) {
        (LinkState::Connected, Some(battery)) => format!("Connected · {battery}%"),
        (LinkState::Connected, None) => "Connected".to_owned(),
        (LinkState::Connecting, _) => "Connecting…".to_owned(),
        (LinkState::Idle, _) if device.failed && device.paired => "Couldn't connect".to_owned(),
        (LinkState::Idle, _) if device.failed => "Pairing failed".to_owned(),
        (LinkState::Idle, Some(battery)) if device.paired => format!("Paired · {battery}%"),
        (LinkState::Idle, _) if device.paired => "Paired".to_owned(),
        (LinkState::Idle, _) => "Available".to_owned(),
    }
}

/// A click connects or disconnects; a paired device's own button opens it.
fn device_row(
    device: &BluetoothDevice,
    theme: &Theme,
    fill: ListFill,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let connected = device.state == LinkState::Connected;
    let color = Rgba::from_color(if connected {
        theme.scheme.on_secondary_container
    } else {
        theme.scheme.on_surface_variant
    });
    let status = device_status(device);
    let lead = if device.failed {
        icon(
            Icon::Error,
            IconStyle::Outlined,
            SIZE.icon_m,
            Rgba::from_color(theme.scheme.error),
        )
    } else {
        icon(
            kind_icon(device.kind),
            IconStyle::Outlined,
            SIZE.icon_m,
            color,
        )
    };
    let more = device.paired.then(|| {
        icon_button(
            theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named(&format!("qs-device-more-{}", device.id)),
                icon: Icon::ChevronRight,
                toggled: false,
                tone: ButtonTone::Text,
                size: ButtonSize::S,
                disabled: false,
                on_click: Some(ClickHandler::new(message(QsMessage::DeviceDetails(Some(
                    device.id.clone(),
                ))))),
            },
        )
    });
    let mut children = vec![
        lead,
        row().flex_1().min_w(0.0).child(list_row_text(
            &device.name,
            Some(&status),
            connected,
            theme,
        )),
    ];
    children.extend(connected.then(|| icon(Icon::Check, IconStyle::Outlined, SIZE.icon_m, color)));
    children.extend(more);
    list_row(
        NodeKey::named(&format!("qs-device-{}", device.id)),
        fill,
        connected,
        theme,
        Some(ClickHandler::new(message(QsMessage::ToggleDevice(
            device.id.clone(),
        )))),
        children,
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
