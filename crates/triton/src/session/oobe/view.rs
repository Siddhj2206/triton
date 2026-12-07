//! View for `triton oobe` using Triton's two-pane Material 3 Futura window
//! grammar (`nav_item` rail, `page_heading`, `section`, `list_group`,
//! `list_row_text`, `search_field`, `wave_avatar`, `wavy_ring`, `tag`).

use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::SIZE;
use triton_design::typography::{TypeStyle, Weight};
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, FontSpec, NodeKey, ViewContext, box_, col, icon, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, CapsHint, Chip, ChipKind, IconButton, ListFill, PasswordField,
    PasswordStatus, PasswordStyle, PillStatus, Progress, SearchField, SectionStyle, TagSize,
    TextInput, button, card, chip, icon_button, list_group, list_row, list_row_text,
    password_field, row_inks, search_field, section, switch, tag, text_input, wave_avatar,
    wavy_progress, wavy_ring,
};
use triton_services::LinkState;

use super::{
    KEYBOARD_LAYOUTS, OobeApp, OobeMsg, OobeStep, confirm_key, keyboard_test_key, luks_pass_key,
    password_key, real_name_key, tz_search_key, username_key, wifi_pass_key,
};
use crate::keys::KeyPress;
use crate::session::face::rgba;
use crate::session::passwd;
use crate::session::setup::{
    self, BannerTone, RAIL_WIDTH, SHEET_WIDTH, STAGE_PAD_X, SetupShell, StepRailItem, info_banner,
    strength_meter,
};

type Part = Element<OobeMsg>;

pub(super) fn screen(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let (step_index, _) = app.step_position();
    let active_steps = app.active_steps();

    let rail: Vec<StepRailItem<OobeMsg>> = active_steps
        .iter()
        .enumerate()
        .map(|(idx, &step)| {
            let (step_icon, label) = match step {
                OobeStep::Welcome => (Icon::Keyboard, "Keyboard"),
                OobeStep::Wifi => (Icon::Wifi, "Wi-Fi"),
                OobeStep::Timezone => (Icon::Schedule, "Timezone"),
                OobeStep::Account => (Icon::Person, "Account"),
                OobeStep::Fingerprint => (Icon::Fingerprint, "Fingerprint"),
                OobeStep::Security => (Icon::Lock, "Security"),
                OobeStep::Finish => (Icon::CheckCircle, "Finish"),
            };
            let detail = match step {
                OobeStep::Welcome => KEYBOARD_LAYOUTS
                    .get(app.selected_layout)
                    .map(|(code, _)| code.to_uppercase()),
                OobeStep::Account => app.created_username.clone(),
                _ => None,
            };
            StepRailItem {
                key: NodeKey::named(&format!("oobe-rail-{idx}")),
                icon: step_icon,
                label,
                selected: step == app.step,
                done: idx < step_index,
                detail: (idx >= step_index).then_some(detail).flatten(),
                on_click: None,
            }
        })
        .collect();

    let (title, subtitle) = match app.step {
        OobeStep::Welcome => (
            "Welcome to Mercury",
            "Choose your keyboard layout to get started.",
        ),
        OobeStep::Wifi => (
            "Connect to Wi-Fi",
            "Connect to the internet for time sync and default applications, or skip for now.",
        ),
        OobeStep::Timezone => (
            "Select your timezone",
            "Choose your region so your clock and calendar stay accurate.",
        ),
        OobeStep::Account => (
            "Create your account",
            "Set up your personal Mercury account backed by systemd-homed.",
        ),
        OobeStep::Fingerprint => (
            "Set up fingerprint",
            "Touch your fingerprint sensor repeatedly to unlock Mercury with a tap.",
        ),
        OobeStep::Security => (
            "Device security",
            "Optional hardware-backed boot security for this machine.",
        ),
        OobeStep::Finish => (
            if app.finishing {
                "Finishing setup"
            } else {
                "You're all set"
            },
            if app.finishing {
                "Applying your final system settings and preparing your desktop…"
            } else {
                "Mercury is ready. Enjoy your new desktop."
            },
        ),
    };

    let body = match app.step {
        OobeStep::Welcome => welcome_step(app, ctx),
        OobeStep::Wifi => wifi_step(app, ctx),
        OobeStep::Timezone => timezone_step(app, ctx),
        OobeStep::Account => account_step(app, ctx),
        OobeStep::Fingerprint => fingerprint_step(app, ctx),
        OobeStep::Security => security_step(app, ctx),
        OobeStep::Finish => finish_step(app, ctx),
    };

    let (footer_left, footer_right) = footer_buttons(app, ctx);

    setup::setup_screen(
        &app.theme,
        &app.backdrop,
        ctx,
        SetupShell {
            root_key: "triton-oobe",
            brand_tag: "First-Boot Setup",
            mock: app.mock,
            rail,
            title,
            subtitle,
            error: app.error.as_deref(),
            on_restart: OobeMsg::Restart,
            on_shutdown: OobeMsg::ShutDown,
            on_key: Box::new(OobeMsg::Key),
            body,
            footer_left,
            footer_right,
        },
    )
}

fn welcome_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let mut rows_col = col().w_full().gap(8.0);
    let mut iter = KEYBOARD_LAYOUTS.iter().enumerate();
    loop {
        let mut r = row().w_full().gap(8.0);
        let mut count = 0;
        for _ in 0..4 {
            if let Some((idx, &(_, label))) = iter.next() {
                r = r.child(chip(
                    &app.theme,
                    Chip {
                        key: NodeKey::named(&format!("oobe-kb-layout-{idx}")),
                        label: label.to_owned(),
                        kind: ChipKind::Filter,
                        selected: app.selected_layout == idx,
                        on_click: Some(ClickHandler::new(move || OobeMsg::SelectLayout(idx))),
                        ..Chip::default()
                    },
                ));
                count += 1;
            }
        }
        if count == 0 {
            break;
        }
        rows_col = rows_col.child(r);
    }

    col()
        .w_full()
        .gap(20.0)
        .child(section(
            "Keyboard layout",
            SectionStyle::Group,
            rows_col,
            &app.theme,
        ))
        .child(section(
            "Try typing",
            SectionStyle::Group,
            text_input(
                &app.theme,
                ctx.interaction,
                ctx.text,
                &app.keyboard_test,
                TextInput {
                    key: keyboard_test_key(),
                    placeholder: "Type here to test your keyboard…".to_owned(),
                    lead_icon: Some(Icon::Keyboard),
                    on_event: Some(Box::new(|ev| {
                        KeyPress::from_event(ev).map(OobeMsg::KeyboardTestKey)
                    })),
                    ..TextInput::default()
                },
            ),
            &app.theme,
        ))
}

fn wifi_signal_icon(strength: u8) -> Icon {
    match strength {
        75..=100 => Icon::NetworkWifi,
        50..=74 => Icon::NetworkWifi3Bar,
        25..=49 => Icon::NetworkWifi2Bar,
        _ => Icon::NetworkWifi1Bar,
    }
}

fn wifi_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let mut body = col().w_full().gap(14.0);

    let header = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(text(
            if app.is_online() {
                "Connected"
            } else {
                "Available networks"
            },
            FontSpec::from_type_style(TypeStyle::LABEL_L).weight(Weight::Medium),
            rgba(s.on_surface_variant),
        ))
        .child(icon_button(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named("oobe-wifi-scan"),
                icon: Icon::Sync,
                tone: ButtonTone::Neutral,
                size: ButtonSize::S,
                on_click: Some(ClickHandler::new(|| OobeMsg::ScanWifi)),
                ..IconButton::default()
            },
        ));
    body = body.child(header);

    if app.network.access_points.is_empty() {
        body = body.child(info_banner(
            &app.theme,
            Icon::WifiOff,
            BannerTone::Info,
            "No Wi-Fi networks found",
            Some("You can skip this step and connect later in Settings."),
        ));
    } else {
        let rows = app
            .network
            .access_points
            .iter()
            .take(6)
            .enumerate()
            .map(|(idx, ap)| {
                let connected = ap.state == LinkState::Connected;
                let selected = connected || app.selected_ssid.as_deref() == Some(ap.ssid.as_str());
                let ssid = ap.ssid.clone();
                let (fg, sub) = row_inks(selected, &app.theme);
                let status = if connected {
                    "Connected"
                } else if app.wifi_connecting
                    && app.selected_ssid.as_deref() == Some(ap.ssid.as_str())
                {
                    "Connecting…"
                } else if ap.saved {
                    "Saved"
                } else if ap.secure {
                    "Secured"
                } else {
                    "Open"
                };
                let badge = if connected {
                    tag(
                        "Connected",
                        Some(Icon::CheckCircle),
                        PillStatus::Primary,
                        TagSize::S,
                        &app.theme,
                    )
                } else if ap.secure {
                    tag(
                        "Secured",
                        Some(Icon::Lock),
                        PillStatus::Neutral,
                        TagSize::S,
                        &app.theme,
                    )
                } else {
                    tag("Open", None, PillStatus::Neutral, TagSize::S, &app.theme)
                };
                list_row(
                    NodeKey::named(&format!("oobe-wifi-ap-{idx}")),
                    ListFill::Container,
                    selected,
                    &app.theme,
                    Some(ClickHandler::new(move || OobeMsg::SelectWifi(ssid.clone()))),
                    [
                        icon(
                            wifi_signal_icon(ap.strength),
                            IconStyle::Outlined,
                            SIZE.icon_m,
                            fg,
                        ),
                        list_row_text(
                            &ap.ssid,
                            Some(&format!("{status} · {}%", ap.strength)),
                            selected,
                            &app.theme,
                        ),
                        badge,
                        icon(
                            if connected {
                                Icon::CheckCircle
                            } else {
                                Icon::ChevronRight
                            },
                            if connected {
                                IconStyle::Filled
                            } else {
                                IconStyle::Outlined
                            },
                            SIZE.icon_m,
                            if connected { rgba(s.primary) } else { sub },
                        ),
                    ],
                )
            });
        body = body.child(list_group(ListFill::Container, &app.theme, rows));
    }

    if let Some(ssid) = &app.selected_ssid
        && let Some(ap) = app.network.access_points.iter().find(|a| a.ssid == *ssid)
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
                &app.wifi_password,
                PasswordField {
                    key: wifi_pass_key(),
                    style: PasswordStyle::Field,
                    status: PasswordStatus::Idle,
                    busy: app.wifi_connecting,
                    lead_icon: Some(Icon::Key),
                    caps_lock: CapsHint::Hidden,
                    placeholder: format!("Password for {ssid}"),
                    revealed: app.revealed,
                    on_toggle_reveal: Some(ClickHandler::new(|| OobeMsg::ToggleReveal)),
                    on_event: Some(Box::new(|ev| {
                        KeyPress::from_event(ev).map(OobeMsg::WifiPassKey)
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
                    disabled: app.wifi_connecting || app.wifi_password.value.is_empty(),
                    on_click: Some(ClickHandler::new(|| OobeMsg::ConnectWifi)),
                    ..Button::default()
                },
            ));
        body = body.child(prompt);
    }

    body
}

fn timezone_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let query = app.tz_search.value.trim().to_ascii_lowercase();
    let matches: Vec<&String> = app
        .zones
        .iter()
        .filter(|z| {
            query.is_empty()
                || z.to_ascii_lowercase().contains(&query)
                || z.replace('_', " ").to_ascii_lowercase().contains(&query)
        })
        .take(6)
        .collect();

    let rows = matches.iter().enumerate().map(|(idx, zone)| {
        let selected = **zone == app.selected_tz;
        let z = (*zone).clone();
        let (fg, sub) = row_inks(selected, &app.theme);
        list_row(
            NodeKey::named(&format!("oobe-tz-row-{idx}")),
            ListFill::Container,
            selected,
            &app.theme,
            Some(ClickHandler::new(move || {
                OobeMsg::SelectTimezone(z.clone())
            })),
            [
                icon(Icon::Public, IconStyle::Outlined, SIZE.icon_m, fg),
                list_row_text(&zone.replace('_', " "), None, selected, &app.theme),
                icon(
                    if selected {
                        Icon::CheckCircle
                    } else {
                        Icon::ChevronRight
                    },
                    if selected {
                        IconStyle::Filled
                    } else {
                        IconStyle::Outlined
                    },
                    SIZE.icon_m,
                    if selected { rgba(s.primary) } else { sub },
                ),
            ],
        )
    });

    col()
        .w_full()
        .gap(16.0)
        .child(search_field(
            &app.theme,
            ctx.interaction,
            ctx.text,
            &app.tz_search,
            SearchField {
                key: tz_search_key(),
                placeholder: "Search city or region (e.g. New York, London, Kolkata)…".to_owned(),
                on_event: Some(Box::new(|ev| {
                    KeyPress::from_event(ev).map(OobeMsg::TzSearchKey)
                })),
                ..SearchField::default()
            },
        ))
        .child(section(
            "Regions",
            SectionStyle::Group,
            list_group(ListFill::Container, &app.theme, rows),
            &app.theme,
        ))
}

fn account_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    if let Some(user) = &app.created_username {
        return info_banner(
            &app.theme,
            Icon::CheckCircle,
            BannerTone::Info,
            &format!("Account \"{user}\" created"),
            Some("Your systemd-homed profile is ready. Continue to finish setup."),
        );
    }

    let preview_name = if app.real_name.value.trim().is_empty() {
        "New User"
    } else {
        app.real_name.value.trim()
    };
    let preview_user = if app.username.value.trim().is_empty() {
        "@username".to_owned()
    } else {
        format!("@{}", app.username.value.trim())
    };
    let initials = passwd::initials(preview_name);

    let profile_preview = card(&app.theme).w_full().child(
        row()
            .w_full()
            .items_center()
            .gap(16.0)
            .child(wave_avatar(initials, 56.0, &app.theme))
            .child(
                col()
                    .flex_1()
                    .min_w(0.0)
                    .gap(3.0)
                    .child(text(
                        preview_name.to_owned(),
                        FontSpec::from_type_style(TypeStyle::TITLE_L).weight(Weight::Semibold),
                        rgba(s.on_surface),
                    ))
                    .child(text(
                        preview_user,
                        FontSpec::from_type_style(TypeStyle::BODY_M),
                        rgba(s.on_surface_variant),
                    )),
            )
            .child(tag(
                "Administrator",
                Some(Icon::Key),
                PillStatus::Primary,
                TagSize::S,
                &app.theme,
            )),
    );

    let issue = app.account_issue();
    let confirm_status = if issue.is_some() && !app.confirm.value.is_empty() {
        PasswordStatus::Wrong
    } else {
        PasswordStatus::Idle
    };

    let mut form = col()
        .w_full()
        .gap(10.0)
        .child(text_input(
            &app.theme,
            ctx.interaction,
            ctx.text,
            &app.real_name,
            TextInput {
                key: real_name_key(),
                placeholder: "Full name".to_owned(),
                lead_icon: Some(Icon::Person),
                on_event: Some(Box::new(|ev| {
                    KeyPress::from_event(ev).map(OobeMsg::RealNameKey)
                })),
                ..TextInput::default()
            },
        ))
        .child(text_input(
            &app.theme,
            ctx.interaction,
            ctx.text,
            &app.username,
            TextInput {
                key: username_key(),
                placeholder: "Username (e.g. ada)".to_owned(),
                lead_icon: Some(Icon::Home),
                on_event: Some(Box::new(|ev| {
                    KeyPress::from_event(ev).map(OobeMsg::UsernameKey)
                })),
                ..TextInput::default()
            },
        ))
        .child(password_field(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            ctx.text,
            &app.password,
            PasswordField {
                key: password_key(),
                style: PasswordStyle::Field,
                status: PasswordStatus::Idle,
                busy: app.creating_account,
                lead_icon: Some(Icon::Key),
                caps_lock: CapsHint::Hidden,
                placeholder: "Password".to_owned(),
                revealed: app.revealed,
                on_toggle_reveal: Some(ClickHandler::new(|| OobeMsg::ToggleReveal)),
                on_event: Some(Box::new(|ev| {
                    KeyPress::from_event(ev).map(OobeMsg::PasswordKey)
                })),
                ..PasswordField::default()
            },
        ))
        .child(password_field(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            ctx.text,
            &app.confirm,
            PasswordField {
                key: confirm_key(),
                style: PasswordStyle::Field,
                status: confirm_status,
                busy: app.creating_account,
                lead_icon: Some(Icon::Key),
                caps_lock: CapsHint::Hidden,
                placeholder: "Confirm password".to_owned(),
                revealed: app.revealed,
                on_toggle_reveal: Some(ClickHandler::new(|| OobeMsg::ToggleReveal)),
                on_event: Some(Box::new(|ev| {
                    KeyPress::from_event(ev).map(OobeMsg::ConfirmKey)
                })),
                ..PasswordField::default()
            },
        ));

    if !app.password.value.is_empty() {
        form = form.child(strength_meter(&app.theme, &app.password.value));
    }

    if let Some(msg) = issue
        && (!app.username.value.is_empty()
            || !app.password.value.is_empty()
            || !app.confirm.value.is_empty())
    {
        form = form.child(text(
            msg.to_owned(),
            FontSpec::from_type_style(TypeStyle::BODY_S),
            rgba(s.error),
        ));
    }

    col()
        .w_full()
        .gap(16.0)
        .child(profile_preview)
        .child(section(
            "Credentials",
            SectionStyle::Group,
            form,
            &app.theme,
        ))
}

fn fingerprint_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let progress = if app.enroll.stages > 0 {
        (app.enroll.passed as f32 / app.enroll.stages as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let done = app.enroll.done && app.enroll.status == "enroll-completed";
    let status_text = match app.enroll.status.as_str() {
        "enroll-completed" => "Fingerprint enrolled!".to_owned(),
        "enroll-stage-passed" => format!(
            "Good! Touch the sensor again ({} of {})",
            app.enroll.passed, app.enroll.stages
        ),
        "enroll-retry-scan" | "enroll-swipe-too-short" | "enroll-finger-not-centered" => {
            "Didn't quite catch that — center your finger and try again.".to_owned()
        }
        "enroll-disconnected" | "enroll-unknown-error" => {
            "Fingerprint reader interrupted.".to_owned()
        }
        _ => "Place and lift your finger on the sensor.".to_owned(),
    };

    let ring = box_()
        .size(120.0, 120.0)
        .items_center()
        .justify_center()
        .child(wavy_ring(120.0, 6.0, progress, &app.theme, ctx.anim))
        .child(icon(
            if done {
                Icon::CheckCircle
            } else {
                Icon::Fingerprint
            },
            if done {
                IconStyle::Filled
            } else {
                IconStyle::Outlined
            },
            44.0,
            rgba(s.primary),
        ));

    let mut content = card(&app.theme)
        .w_full()
        .py(24.0)
        .gap(16.0)
        .items_center()
        .child(ring)
        .child(tag(
            &format!("{} / {} scans", app.enroll.passed, app.enroll.stages),
            None,
            if done {
                PillStatus::Primary
            } else {
                PillStatus::Neutral
            },
            TagSize::M,
            &app.theme,
        ))
        .child(text(
            status_text,
            FontSpec::from_type_style(TypeStyle::TITLE_M).weight(Weight::Medium),
            rgba(s.on_surface),
        ));

    if app.mock && !done {
        content = content.child(button(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("oobe-fprint-mock-touch"),
                label: "Simulate sensor touch".to_owned(),
                lead_icon: Some(Icon::Fingerprint),
                tone: ButtonTone::Tonal,
                size: ButtonSize::M,
                on_click: Some(ClickHandler::new(|| OobeMsg::SimulateFingerTouch)),
                ..Button::default()
            },
        ));
    } else if !app.enroll_active && !done {
        content = content.child(button(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("oobe-fprint-retry"),
                label: "Try again".to_owned(),
                lead_icon: Some(Icon::Sync),
                tone: ButtonTone::Tonal,
                size: ButtonSize::M,
                on_click: Some(ClickHandler::new(|| OobeMsg::RetryFingerprint)),
                ..Button::default()
            },
        ));
    }

    content
}

fn security_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let mut rows = Vec::new();

    if app.caps.has_luks_root && app.caps.has_tpm2 {
        rows.push(list_row(
            NodeKey::named("oobe-sec-tpm2"),
            ListFill::Container,
            false,
            &app.theme,
            Some(ClickHandler::new(|| OobeMsg::ToggleTpm2)),
            [
                icon(Icon::Key, IconStyle::Outlined, SIZE.icon_m, rgba(s.primary)),
                list_row_text(
                    "TPM2 automatic disk unlock",
                    Some("Bind LUKS2 unlock to your TPM2 chip (PCR 7) so you don't type the disk passphrase on every boot."),
                    false,
                    &app.theme,
                ),
                switch(
                    NodeKey::named("oobe-sec-tpm2-switch"),
                    app.enroll_tpm2,
                    false,
                    &app.theme,
                    ctx.interaction,
                    ctx.anim,
                    || OobeMsg::ToggleTpm2,
                ),
            ],
        ));
    }

    if app.caps.is_uefi && !app.caps.secure_boot_enabled {
        rows.push(list_row(
            NodeKey::named("oobe-sec-sb"),
            ListFill::Container,
            false,
            &app.theme,
            Some(ClickHandler::new(|| OobeMsg::ToggleSecureBoot)),
            [
                icon(
                    Icon::Lock,
                    IconStyle::Outlined,
                    SIZE.icon_m,
                    rgba(s.primary),
                ),
                list_row_text(
                    "Enroll Secure Boot keys",
                    Some("Enroll Mercury's Secure Boot keys into firmware (requires Setup Mode)."),
                    false,
                    &app.theme,
                ),
                switch(
                    NodeKey::named("oobe-sec-sb-switch"),
                    app.enroll_secure_boot,
                    false,
                    &app.theme,
                    ctx.interaction,
                    ctx.anim,
                    || OobeMsg::ToggleSecureBoot,
                ),
            ],
        ));
    }

    let mut body = col().w_full().gap(16.0).child(section(
        "Hardware security",
        SectionStyle::Group,
        list_group(ListFill::Container, &app.theme, rows),
        &app.theme,
    ));

    if app.enroll_tpm2 {
        body = body.child(section(
            "LUKS disk passphrase",
            SectionStyle::Group,
            password_field(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                ctx.text,
                &app.luks_passphrase,
                PasswordField {
                    key: luks_pass_key(),
                    style: PasswordStyle::Field,
                    status: PasswordStatus::Idle,
                    lead_icon: Some(Icon::Key),
                    caps_lock: CapsHint::Hidden,
                    placeholder: "Current LUKS disk passphrase".to_owned(),
                    revealed: app.revealed,
                    on_toggle_reveal: Some(ClickHandler::new(|| OobeMsg::ToggleReveal)),
                    on_event: Some(Box::new(|ev| {
                        KeyPress::from_event(ev).map(OobeMsg::LuksPassKey)
                    })),
                    ..PasswordField::default()
                },
            ),
            &app.theme,
        ));
    }

    body
}

fn finish_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    if app.finishing {
        let bar_w = (SHEET_WIDTH - RAIL_WIDTH - STAGE_PAD_X * 2.0 - 40.0).max(240.0);
        return card(&app.theme)
            .w_full()
            .py(28.0)
            .gap(16.0)
            .items_center()
            .child(wavy_progress(
                NodeKey::named("oobe-finish-progress"),
                bar_w * 0.65,
                4.0,
                Progress::Indeterminate,
                &app.theme,
                ctx.anim,
            ))
            .child(text(
                "Finalizing Mercury first-boot setup…",
                FontSpec::from_type_style(TypeStyle::BODY_M),
                rgba(s.on_surface_variant),
            ));
    }

    if let Some(res) = &app.finish_result {
        let mut rows = Vec::new();
        if let Some(user) = &app.created_username {
            rows.push(finish_row(
                &app.theme,
                "user",
                Icon::Person,
                "Account",
                user,
            ));
        }
        rows.push(finish_row(
            &app.theme,
            "tz",
            Icon::Schedule,
            "Timezone",
            &app.selected_tz.replace('_', " "),
        ));
        if !res.tpm2_enrolled_devices.is_empty() {
            rows.push(finish_row(
                &app.theme,
                "tpm2",
                Icon::Key,
                "TPM2 unlock",
                "Enrolled",
            ));
        }
        if res.secure_boot_enrolled {
            rows.push(finish_row(
                &app.theme,
                "sb",
                Icon::Lock,
                "Secure Boot",
                "Keys enrolled",
            ));
        }
        return section(
            "Setup summary",
            SectionStyle::Group,
            list_group(ListFill::Container, &app.theme, rows),
            &app.theme,
        );
    }

    info_banner(
        &app.theme,
        Icon::Warning,
        BannerTone::Warning,
        "First-boot setup did not complete",
        Some("Go back to review your settings or try again."),
    )
}

fn finish_row(
    theme: &triton_kit::Theme,
    id: &str,
    row_icon: Icon,
    label: &str,
    value: &str,
) -> Part {
    let s = &theme.scheme;
    list_row(
        NodeKey::named(&format!("oobe-finish-{id}")),
        ListFill::Container,
        false,
        theme,
        None,
        [
            icon(row_icon, IconStyle::Outlined, SIZE.icon_m, rgba(s.primary)),
            list_row_text(label, None, false, theme),
            text(
                value.to_owned(),
                FontSpec::from_type_style(TypeStyle::BODY_M).weight(Weight::Medium),
                rgba(s.on_surface),
            ),
        ],
    )
}

fn footer_buttons(app: &OobeApp, ctx: &mut ViewContext<'_>) -> (Vec<Part>, Vec<Part>) {
    let mut left = Vec::new();
    let mut right = Vec::new();

    if app.step_before(app.step).is_some() && !app.creating_account && !app.finishing {
        left.push(button(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("oobe-back"),
                label: "Back".to_owned(),
                lead_icon: Some(Icon::ArrowBack),
                tone: ButtonTone::Text,
                size: ButtonSize::M,
                on_click: Some(ClickHandler::new(|| OobeMsg::Back)),
                ..Button::default()
            },
        ));
    }

    match app.step {
        OobeStep::Wifi | OobeStep::Fingerprint => {
            right.push(button(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                Button {
                    key: NodeKey::named("oobe-skip"),
                    label: "Skip".to_owned(),
                    tone: ButtonTone::Text,
                    size: ButtonSize::M,
                    on_click: Some(ClickHandler::new(|| OobeMsg::Skip)),
                    ..Button::default()
                },
            ));
            right.push(button(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                Button {
                    key: NodeKey::named("oobe-next"),
                    label: "Continue".to_owned(),
                    trail_icon: Some(Icon::ArrowForward),
                    tone: ButtonTone::Filled,
                    size: ButtonSize::L,
                    disabled: !app.can_advance(),
                    on_click: Some(ClickHandler::new(|| OobeMsg::Next)),
                    ..Button::default()
                },
            ));
        }
        OobeStep::Welcome | OobeStep::Timezone | OobeStep::Account | OobeStep::Security => {
            let label = match app.step {
                OobeStep::Account if app.creating_account => "Creating account…",
                OobeStep::Security => "Finish setup",
                _ => "Continue",
            };
            right.push(button(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                Button {
                    key: NodeKey::named("oobe-next"),
                    label: label.to_owned(),
                    trail_icon: Some(Icon::ArrowForward),
                    tone: ButtonTone::Filled,
                    size: ButtonSize::L,
                    disabled: !app.can_advance(),
                    on_click: Some(ClickHandler::new(|| OobeMsg::Next)),
                    ..Button::default()
                },
            ));
        }
        OobeStep::Finish => {
            if !app.finishing && app.finish_result.is_some() {
                right.push(button(
                    &app.theme,
                    ctx.interaction,
                    ctx.anim,
                    Button {
                        key: NodeKey::named("oobe-done"),
                        label: "Start Using Mercury".to_owned(),
                        lead_icon: Some(Icon::RocketLaunch),
                        tone: ButtonTone::Filled,
                        size: ButtonSize::L,
                        on_click: Some(ClickHandler::new(|| OobeMsg::FinishDone)),
                        ..Button::default()
                    },
                ));
            }
        }
    }

    (left, right)
}
