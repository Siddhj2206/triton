//! View for `triton oobe` using Triton's two-pane Material 3 Futura window
//! grammar (`nav_item` rail, `page_heading`, `section`, `list_group`,
//! `list_row_text`, `search_field`, `segmented`, `wave_avatar`, `wavy_ring`,
//! `tag`).

use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::SIZE;
use triton_design::typography::{TypeStyle, Weight};
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, FontSpec, NodeKey, ViewContext, box_, col, icon, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, CapsHint, IconButton, ListFill, PasswordField, PasswordStatus,
    PasswordStyle, PillStatus, Progress, SearchField, SectionStyle, SegmentedItem, SegmentedStyle,
    TagSize, TextInput, button, card, icon_button, list_group, list_row, list_row_text,
    password_field, row_inks, search_field, section, section_header, segmented, switch, tag,
    text_input, wave_avatar, wavy_progress, wavy_ring,
};
use triton_services::LinkState;

use super::{
    OobeApp, OobeMsg, OobeStep, WelcomePicker, confirm_key, kb_search_key, keyboard_test_key,
    lang_search_key, luks_pass_key, password_key, real_name_key, tz_search_key, username_key,
    wifi_pass_key,
};
use crate::keys::KeyPress;
use crate::session::face::rgba;
use crate::session::passwd;
use crate::session::setup::{
    self, BannerTone, PickerMatch, RAIL_WIDTH, SHEET_WIDTH, STAGE_PAD_X, SearchablePicker,
    SetupShell, StepRailItem, info_banner, searchable_picker, strength_meter,
};
use crate::settings::FINGERS;

type Part = Element<OobeMsg>;

pub(super) fn screen(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let os = &app.os_name;
    let (step_index, _) = app.step_position();
    let active_steps = app.active_steps();
    let can_jump = !app.creating_account && !app.finishing && !app.handing_off;

    let rail: Vec<StepRailItem<OobeMsg>> = active_steps
        .iter()
        .enumerate()
        .map(|(idx, &step)| {
            let (step_icon, label) = match step {
                OobeStep::Welcome => (Icon::Language, "Language"),
                OobeStep::Wifi => (Icon::Wifi, "Wi-Fi"),
                OobeStep::Timezone => (Icon::Schedule, "Timezone"),
                OobeStep::Account => (Icon::Person, "Account"),
                OobeStep::Fingerprint => (Icon::Fingerprint, "Fingerprint"),
                OobeStep::Security => (Icon::Lock, "Security"),
                OobeStep::Finish => (Icon::CheckCircle, "Finish"),
            };
            let detail = match step {
                OobeStep::Welcome => Some(app.selected_layout.code.to_uppercase()),
                OobeStep::Account => app.created_username.clone(),
                _ => None,
            };
            let done = idx < step_index || (step == OobeStep::Wifi && app.is_online());
            let clickable = can_jump
                && step != app.step
                && (idx < step_index || (step == OobeStep::Wifi && app.is_online()));
            StepRailItem {
                key: NodeKey::named(&format!("oobe-rail-{idx}")),
                icon: step_icon,
                label,
                selected: step == app.step,
                done,
                detail: (!done).then_some(detail).flatten(),
                on_click: clickable.then(|| ClickHandler::new(move || OobeMsg::JumpTo(step))),
            }
        })
        .collect();

    let (title, subtitle) = match app.step {
        OobeStep::Welcome => (
            format!("Welcome to {os}"),
            "Choose your language and keyboard layout.",
        ),
        OobeStep::Wifi => (
            "Connect to Wi-Fi".to_owned(),
            "Connect to sync the clock and apps, or skip for now.",
        ),
        OobeStep::Timezone => (
            "Date & time".to_owned(),
            "Choose your time zone and clock sync preference.",
        ),
        OobeStep::Account => (
            "Create your account".to_owned(),
            "Set up your personal account for this device.",
        ),
        OobeStep::Fingerprint => (
            "Fingerprint".to_owned(),
            "Enroll a finger to unlock without typing your password.",
        ),
        OobeStep::Security => (
            "Device security".to_owned(),
            "Optional hardware-backed protection for startup.",
        ),
        OobeStep::Finish => (
            if app.handing_off {
                "Signing in".to_owned()
            } else if app.finishing {
                "Finishing setup".to_owned()
            } else {
                "All set".to_owned()
            },
            if app.handing_off {
                "Starting your desktop session…"
            } else if app.finishing {
                "Applying final settings…"
            } else {
                "Setup is complete. Your desktop is ready."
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
            os_name: os,
            brand_tag: "Initial setup",
            mock: app.mock,
            rail,
            title: &title,
            subtitle,
            error: app.error.as_deref(),
            power: None,
            on_key: Box::new(OobeMsg::Key),
            body,
            footer_left,
            footer_right,
        },
    )
}

fn welcome_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let lang_open = app.open_picker == Some(WelcomePicker::Language);
    let kb_open = app.open_picker == Some(WelcomePicker::Keyboard);

    let locale_matches: Vec<PickerMatch<OobeMsg>> = if lang_open {
        app.matching_locales(6)
            .into_iter()
            .enumerate()
            .map(|(idx, (code, name))| {
                let selected = code == app.selected_locale;
                let pick = code.clone();
                PickerMatch {
                    key: NodeKey::named(&format!("oobe-locale-match-{idx}")),
                    label: name,
                    supporting: Some(code),
                    selected,
                    on_click: ClickHandler::new(move || OobeMsg::SelectLocale(pick.clone())),
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    let kb_matches: Vec<PickerMatch<OobeMsg>> = if kb_open {
        app.matching_layouts(6)
            .into_iter()
            .enumerate()
            .map(|(idx, (layout, name))| {
                let selected = layout == app.selected_layout;
                let code = layout.code;
                let variant = layout.variant;
                PickerMatch {
                    key: NodeKey::named(&format!("oobe-kb-match-{idx}")),
                    label: name,
                    supporting: (!variant.is_empty()).then(|| format!("{code} · {variant}")),
                    selected,
                    on_click: ClickHandler::new(move || OobeMsg::SelectLayout {
                        code: code.clone(),
                        variant: variant.clone(),
                    }),
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    let current_locale = app.locale_display(&app.selected_locale);
    let current_layout = app.layout_display(&app.selected_layout);

    let lang_row = searchable_picker(
        &app.theme,
        ctx,
        SearchablePicker {
            button_key: NodeKey::named("oobe-lang-toggle"),
            search_key: lang_search_key(),
            icon: Icon::Language,
            label: "Language",
            current: &current_locale,
            open: lang_open,
            placeholder: "Search language or country…",
            query: &app.lang_search,
            on_toggle: ClickHandler::new(|| OobeMsg::ToggleWelcomePicker(WelcomePicker::Language)),
            on_search_event: Box::new(|ev| KeyPress::from_event(ev).map(OobeMsg::LangSearchKey)),
            matches: locale_matches,
        },
    );

    let kb_row = searchable_picker(
        &app.theme,
        ctx,
        SearchablePicker {
            button_key: NodeKey::named("oobe-kb-toggle"),
            search_key: kb_search_key(),
            icon: Icon::Keyboard,
            label: "Keyboard layout",
            current: &current_layout,
            open: kb_open,
            placeholder: "Search keyboard layout or language…",
            query: &app.kb_search,
            on_toggle: ClickHandler::new(|| OobeMsg::ToggleWelcomePicker(WelcomePicker::Keyboard)),
            on_search_event: Box::new(|ev| KeyPress::from_event(ev).map(OobeMsg::KbSearchKey)),
            matches: kb_matches,
        },
    );

    col()
        .w_full()
        .gap(20.0)
        .child(section(
            "Language & keyboard",
            SectionStyle::Group,
            list_group(ListFill::Container, &app.theme, [lang_row, kb_row]),
            &app.theme,
        ))
        .child(section(
            "Test keyboard",
            SectionStyle::Group,
            text_input(
                &app.theme,
                ctx.interaction,
                ctx.text,
                &app.keyboard_test,
                TextInput {
                    key: keyboard_test_key(),
                    placeholder: "Type here to test your keys…".to_owned(),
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
        .child(section_header(
            if app.is_online() {
                "Connected"
            } else {
                "Networks"
            },
            SectionStyle::Group,
            &app.theme,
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
                    "Password required"
                } else {
                    "Open network"
                };
                let mut row_items: Vec<Part> = vec![
                    icon(
                        wifi_signal_icon(ap.strength),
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
                    Some(ClickHandler::new(move || OobeMsg::SelectWifi(ssid.clone()))),
                    row_items,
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

    let ntp_row = list_row(
        NodeKey::named("oobe-tz-ntp-row"),
        ListFill::Container,
        false,
        &app.theme,
        Some(ClickHandler::new(|| OobeMsg::ToggleNtp)),
        [
            icon(
                Icon::Schedule,
                IconStyle::Outlined,
                SIZE.icon_m,
                rgba(s.on_surface),
            ),
            list_row_text(
                "Set time automatically",
                Some("Synchronize clock from the network"),
                false,
                &app.theme,
            ),
            switch(
                NodeKey::named("oobe-tz-ntp-switch"),
                app.auto_ntp,
                false,
                &app.theme,
                ctx.interaction,
                ctx.anim,
                || OobeMsg::ToggleNtp,
            ),
        ],
    );

    let query = app.tz_search.value.trim().to_ascii_lowercase();
    let matches: Vec<&String> = if query.is_empty() {
        app.zones
            .iter()
            .filter(|z| **z == app.selected_tz)
            .chain(app.zones.iter().filter(|z| **z != app.selected_tz))
            .take(6)
            .collect()
    } else {
        app.zones
            .iter()
            .filter(|z| {
                z.to_ascii_lowercase().contains(&query)
                    || z.replace('_', " ").to_ascii_lowercase().contains(&query)
            })
            .take(6)
            .collect()
    };

    let rows = matches.iter().enumerate().map(|(idx, zone)| {
        let selected = **zone == app.selected_tz;
        let z = (*zone).clone();
        let (fg, _) = row_inks(selected, &app.theme);
        let check = if selected {
            icon(
                Icon::CheckCircle,
                IconStyle::Filled,
                SIZE.icon_m,
                rgba(s.primary),
            )
        } else {
            box_().size(SIZE.icon_m, SIZE.icon_m)
        };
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
                check,
            ],
        )
    });

    col()
        .w_full()
        .gap(18.0)
        .child(section(
            "Clock",
            SectionStyle::Group,
            list_group(ListFill::Container, &app.theme, [ntp_row]),
            &app.theme,
        ))
        .child(section(
            "Time zone",
            SectionStyle::Group,
            col()
                .w_full()
                .gap(10.0)
                .child(search_field(
                    &app.theme,
                    ctx.interaction,
                    ctx.text,
                    &app.tz_search,
                    SearchField {
                        key: tz_search_key(),
                        placeholder: "Search city or region…".to_owned(),
                        on_event: Some(Box::new(|ev| {
                            KeyPress::from_event(ev).map(OobeMsg::TzSearchKey)
                        })),
                        ..SearchField::default()
                    },
                ))
                .child(list_group(ListFill::Container, &app.theme, rows)),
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
            Some("Your personal home directory is ready."),
        );
    }

    let preview_name = if app.real_name.value.trim().is_empty() {
        "New user"
    } else {
        app.real_name.value.trim()
    };
    let preview_user = if app.username.value.trim().is_empty() {
        "@username".to_owned()
    } else {
        format!("@{}", app.username.value.trim())
    };
    let initials = passwd::initials(preview_name);

    let profile_head = col()
        .w_full()
        .items_center()
        .gap(6.0)
        .child(wave_avatar(initials, 64.0, &app.theme))
        .child(text(
            preview_name.to_owned(),
            FontSpec::from_type_style(TypeStyle::TITLE_L).weight(Weight::Medium),
            rgba(s.on_surface),
        ))
        .child(text(
            preview_user,
            FontSpec::from_type_style(TypeStyle::BODY_S),
            rgba(s.on_surface_variant),
        ));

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
                placeholder: "User name".to_owned(),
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

    col().w_full().gap(16.0).child(profile_head).child(section(
        "Details",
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
        "enroll-completed" => "Fingerprint enrolled.".to_owned(),
        "enroll-stage-passed" => format!(
            "Touch the sensor again ({} of {})",
            app.enroll.passed, app.enroll.stages
        ),
        "enroll-retry-scan" | "enroll-swipe-too-short" | "enroll-finger-not-centered" => {
            "Center your finger on the sensor and try again.".to_owned()
        }
        "enroll-disconnected" | "enroll-unknown-error" => {
            "Fingerprint reader interrupted.".to_owned()
        }
        _ => "Place and lift your finger on the sensor.".to_owned(),
    };

    let finger_items: Vec<SegmentedItem<OobeMsg>> = FINGERS
        .iter()
        .enumerate()
        .map(|(idx, &(_, label))| SegmentedItem {
            icon: None,
            label: Some(label.to_owned()),
            on_click: Some(ClickHandler::new(move || OobeMsg::SelectFinger(idx))),
        })
        .collect();

    let ring = box_()
        .size(120.0, 120.0)
        .items_center()
        .justify_center()
        .child(
            wavy_ring(120.0, 6.0, progress, &app.theme, ctx.anim)
                .absolute()
                .inset_xy(0.0, 0.0),
        )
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

    let mut enroll_card = card(&app.theme)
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
        enroll_card = enroll_card.child(button(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("oobe-fprint-mock-touch"),
                label: "Simulate touch".to_owned(),
                lead_icon: Some(Icon::Fingerprint),
                tone: ButtonTone::Tonal,
                size: ButtonSize::M,
                on_click: Some(ClickHandler::new(|| OobeMsg::SimulateFingerTouch)),
                ..Button::default()
            },
        ));
    } else if !app.enroll_active && !done {
        enroll_card = enroll_card.child(button(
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

    col()
        .w_full()
        .gap(16.0)
        .child(section(
            "Finger",
            SectionStyle::Group,
            segmented(
                NodeKey::named("oobe-finger-seg"),
                SegmentedStyle::Standard,
                Some(app.selected_finger),
                &app.theme,
                finger_items,
            ),
            &app.theme,
        ))
        .child(enroll_card)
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
                    "TPM2 automatic unlock",
                    Some("Bind LUKS2 unlock to your TPM2 chip (PCR 7) at startup."),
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
                    Some("Enroll signing keys into firmware (requires Setup Mode)."),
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
        "Boot security",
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
    if app.finishing || app.handing_off {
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
                if app.handing_off {
                    "Starting your desktop session…".to_owned()
                } else {
                    format!("Finalizing {} setup…", app.os_name)
                },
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
            "lang",
            Icon::Language,
            "Language",
            &app.locale_display(&app.selected_locale),
        ));
        rows.push(finish_row(
            &app.theme,
            "kb",
            Icon::Keyboard,
            "Keyboard",
            &app.layout_display(&app.selected_layout),
        ));
        rows.push(finish_row(
            &app.theme,
            "tz",
            Icon::Schedule,
            "Time zone",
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
                "Enrolled",
            ));
        }
        return section(
            "Summary",
            SectionStyle::Group,
            list_group(ListFill::Container, &app.theme, rows),
            &app.theme,
        );
    }

    info_banner(
        &app.theme,
        Icon::Warning,
        BannerTone::Warning,
        "Setup did not complete",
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

    if app.step_before(app.step).is_some()
        && !app.creating_account
        && !app.finishing
        && !app.handing_off
    {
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
            if !app.finishing && !app.handing_off && app.finish_result.is_some() {
                right.push(button(
                    &app.theme,
                    ctx.interaction,
                    ctx.anim,
                    Button {
                        key: NodeKey::named("oobe-done"),
                        label: format!("Start {}", app.os_name),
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
