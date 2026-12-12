use super::*;
pub(crate) fn wifi(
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
        triton_kit::Switch {
            key: NodeKey::named("qs-wifi-switch"),
            checked: net.wifi_enabled,
            disabled: false,
        },
        theme,
        ctx.widgets(),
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
            ));
        }
        for ap in &net.access_points {
            let join = view.join.as_ref().filter(|j| j.ssid == ap.ssid);
            let open = view.network.as_ref() == Some(&ap.ssid);
            rows.push(network_row(ap, state, open, ctx));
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
    let color = if connected {
        theme.scheme.on_secondary_container
    } else {
        theme.scheme.on_surface_variant
    };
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
            ctx.widgets(),
            IconButton::new(format!("qs-net-options-{}", ap.ssid), which)
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(message(QsMessage::NetworkOptions(ap.ssid.clone()))),
        ));
    }
    list_row(
        triton_kit::ListRow {
            key: Some(NodeKey::named(&format!("qs-net-{}", ap.ssid))),
            selected: connected,
            on_click: Some(ClickHandler::new(message(QsMessage::SelectNetwork(
                ap.ssid.clone(),
            )))),
            below: None,
        },
        theme,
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
            theme.scheme.on_surface_variant,
        ),
        row()
            .flex_1()
            .min_w(0.0)
            .child(list_row_text("Hotspot", Some(&note), false, theme)),
    ];
    if let Some(name) = name {
        children.push(icon_button(
            theme,
            ctx.widgets(),
            IconButton::new("qs-hotspot-share", Icon::QrCode)
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(message(QsMessage::ShareWifi(Some(name.to_owned())))),
        ));
    }
    children.push(switch(
        triton_kit::Switch {
            key: NodeKey::named("qs-hotspot-switch"),
            checked: on,
            disabled: false,
        },
        theme,
        ctx.widgets(),
        message(QsMessage::SetHotspot(!on)),
    ));
    list_group(
        host.fill,
        theme,
        vec![list_row(
            triton_kit::ListRow {
                key: Some(NodeKey::named("qs-hotspot")),
                selected: false,
                on_click: Some(ClickHandler::new(message(QsMessage::SetHotspot(!on)))),
                below: None,
            },
            theme,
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
        ctx.widgets(),
        Button::new("qs-share-done", "Done")
            .tone(ButtonTone::Veil)
            .size(ButtonSize::S)
            .on_click(message(QsMessage::ShareWifi(None))),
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
            triton_kit::Switch {
                key: NodeKey::named(&format!("qs-wifi-auto-{}", ap.ssid)),
                checked: auto,
                disabled: false,
            },
            theme,
            ctx.widgets(),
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
            ctx.widgets(),
            Button::new(&key, label)
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(message(msg)),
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
    let field = password_field(
        theme,
        ctx.widgets(),
        &join.input,
        PasswordField {
            shake_trigger: join.failures,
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
        text_input(
            theme,
            ctx.interaction,
            identity,
            TextInput {
                key: identity_key(),
                placeholder: "User name".to_owned(),
                lead_icon: None,
                radius: triton_design::shape::RADII.full,
                error: None,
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
        .child_opt(identity)
        .child(field)
}
