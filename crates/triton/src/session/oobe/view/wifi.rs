use super::super::AccountMsg;
use super::super::WifiMsg;
use super::*;
pub(super) fn wifi_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let mut body = col().w_full().gap(14.0);

    let header = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(section_header(
            if app.is_online() {
                "Connected"
            } else {
                "Networks"
            },
            SectionStyle::Group,
            &app.theme,
        ))
        .child({
            use triton_kit::MotionExt as _;
            icon_button(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                IconButton {
                    key: NodeKey::named("oobe-wifi-scan"),
                    icon: Icon::Sync,
                    tone: ButtonTone::Neutral,
                    size: ButtonSize::S,
                    on_click: Some(ClickHandler::new(|| OobeMsg::Wifi(WifiMsg::ScanWifi))),
                    ..IconButton::default()
                },
            )
            .cycle_rotate("oobe-wifi-scan-phase", app.wifi.network.scanning, ctx.anim)
        });
    body = body.child(header);

    if app.wifi.network.access_points.is_empty() {
        body = body.child(info_banner(
            &app.theme,
            Icon::WifiOff,
            BannerTone::Info,
            "No Wi-Fi networks found",
            Some("You can skip this step and connect later in Settings."),
        ));
    } else {
        let rows = app
            .wifi
            .network
            .access_points
            .iter()
            .take(6)
            .enumerate()
            .map(|(idx, ap)| {
                let connected = ap.state == LinkState::Connected;
                let selected =
                    connected || app.wifi.selected_ssid.as_deref() == Some(ap.ssid.as_str());
                let ssid = ap.ssid.clone();
                let (fg, sub) = row_inks(selected, &app.theme);
                let status = if connected {
                    "Connected"
                } else if app.wifi.wifi_connecting
                    && app.wifi.selected_ssid.as_deref() == Some(ap.ssid.as_str())
                {
                    "Connecting…"
                } else if ap.saved {
                    "Saved"
                } else if ap.secure {
                    "Password required"
                } else {
                    "Open network"
                };
                let mut row_items: Vec<Part> = vec![
                    icon(
                        crate::surfaces::panel::quick_settings::signal_icon(ap.strength),
                        IconStyle::Outlined,
                        SIZE.icon_m,
                        fg,
                    ),
                    list_row_text(&ap.ssid, Some(status), selected, &app.theme),
                ];
                if ap.secure && !connected {
                    row_items.push(icon(Icon::Lock, IconStyle::Outlined, SIZE.icon_s, sub));
                }
                if connected {
                    row_items.push(tag(
                        "Connected",
                        Some(Icon::CheckCircle),
                        PillStatus::Primary,
                        TagSize::S,
                        &app.theme,
                    ));
                }
                row_items.push(if connected {
                    icon(
                        Icon::CheckCircle,
                        IconStyle::Filled,
                        SIZE.icon_m,
                        rgba(s.primary),
                    )
                } else {
                    box_().size(SIZE.icon_m, SIZE.icon_m)
                });
                list_row(
                    NodeKey::named(&format!("oobe-wifi-ap-{idx}")),
                    ListFill::Container,
                    selected,
                    &app.theme,
                    Some(ClickHandler::new(move || {
                        OobeMsg::Wifi(WifiMsg::SelectWifi(ssid.clone()))
                    })),
                    row_items,
                )
            });
        body = body.child(list_group(ListFill::Container, &app.theme, rows));
    }

    if let Some(ssid) = &app.wifi.selected_ssid
        && let Some(ap) = app
            .wifi
            .network
            .access_points
            .iter()
            .find(|a| a.ssid == *ssid)
        && ap.secure
        && !ap.saved
        && ap.state != LinkState::Connected
    {
        let prompt = row()
            .w_full()
            .gap(10.0)
            .items_center()
            .child(box_().flex_1().child(password_field(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                ctx.text,
                &app.wifi.wifi_password,
                PasswordField {
                    key: NodeKey::named("oobe-wifi-pass"),
                    style: PasswordStyle::Field,
                    status: PasswordStatus::Idle,
                    busy: app.wifi.wifi_connecting,
                    lead_icon: Some(Icon::Key),
                    caps_lock: CapsHint::Hidden,
                    placeholder: format!("Password for {ssid}"),
                    revealed: app.account.revealed,
                    on_toggle_reveal: Some(ClickHandler::new(|| {
                        OobeMsg::Account(AccountMsg::ToggleReveal)
                    })),
                    on_event: Some(Box::new(|ev| {
                        KeyPress::from_event(ev)
                            .map(|press| OobeMsg::Wifi(WifiMsg::WifiPassKey(press)))
                    })),
                    ..PasswordField::default()
                },
            )))
            .child(button(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                Button {
                    key: NodeKey::named("oobe-wifi-join"),
                    label: "Connect".to_owned(),
                    tone: ButtonTone::Tonal,
                    size: ButtonSize::M,
                    disabled: app.wifi.wifi_connecting || app.wifi.wifi_password.value.is_empty(),
                    on_click: Some(ClickHandler::new(|| OobeMsg::Wifi(WifiMsg::ConnectWifi))),
                    ..Button::default()
                },
            ));
        body = body.child(prompt);
    }

    body
}
