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

use super::{OobeApp, OobeMsg, OobeStep, WelcomePicker};
use crate::keys::KeyPress;
use crate::session::face::rgba;
use crate::session::passwd;
use crate::session::setup::{
    self, BannerTone, PickerMatch, RAIL_WIDTH, SHEET_WIDTH, STAGE_PAD_X, SearchablePicker,
    SetupShell, StepRailItem, info_banner, searchable_picker, strength_meter, summary_row,
};
use crate::settings::FINGERS;

type Part = Element<OobeMsg>;

pub(super) fn screen(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let os = &app.os_name;
    let (step_index, _) = app.step_position();
    let active_steps = app.active_steps();
    let can_jump = !app.account.creating_account
        && !app.finish.finishing
        && !app.finish.handing_off
        && app.finish.finish_result.is_none();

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
                OobeStep::Welcome => Some(app.welcome.selected_layout.code.to_uppercase()),
                OobeStep::Account => app.account.created_username.clone(),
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
            if app.finish.handing_off {
                "Signing in".to_owned()
            } else if app.finish.finishing {
                "Finishing setup".to_owned()
            } else {
                "All set".to_owned()
            },
            if app.finish.handing_off {
                "Starting your desktop session…"
            } else if app.finish.finishing {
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
            on_key: Box::new(OobeMsg::Key),
            body,
            footer_left,
            footer_right,
        },
    )
}

fn footer_buttons(app: &OobeApp, ctx: &mut ViewContext<'_>) -> (Vec<Part>, Vec<Part>) {
    let mut left = Vec::new();
    let mut right = Vec::new();

    if app.step_before(app.step).is_some()
        && !app.account.creating_account
        && !app.finish.finishing
        && !app.finish.handing_off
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
                OobeStep::Account if app.account.creating_account => "Creating account…",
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
            if !app.finish.finishing
                && !app.finish.handing_off
                && app.finish.finish_result.is_some()
            {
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
mod welcome;
use welcome::welcome_step;
mod wifi;
use wifi::wifi_step;
mod timezone;
use timezone::timezone_step;
mod account;
use account::account_step;
mod fingerprint;
use fingerprint::fingerprint_step;
mod security;
use security::security_step;
mod finish;
use finish::finish_step;
