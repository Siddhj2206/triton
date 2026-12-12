use super::*;
pub(crate) fn bluetooth(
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
