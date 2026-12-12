//! The Users page.

use super::system::{Message, initials, line, note, service, system, typed};
use crate::metric::settings as m;
use crate::pictures::PictureKey;
use crate::settings::SystemField as Field;
use crate::settings::blocks::{Elements, Setting, group, placeholder, send};
use crate::settings::blocks::{flip, small};
use crate::settings::{State, SystemMsg};
use crate::state::ShellState;
use std::path::PathBuf;
use triton_design::icon::Icon;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{ImageStyle, NodeKey, ViewContext, box_, col, row, text};
use triton_kit::{ButtonTone, PasswordField, password_field, wave_avatar, wave_avatar_image};
use triton_services::Command;

const AVATAR: f32 = 64.0;

const FACE: f32 = 40.0;

/// The finger names fprintd knows, as the page says them.
pub const FINGERS: [(&str, &str); 4] = [
    ("right-index-finger", "Right index"),
    ("left-index-finger", "Left index"),
    ("right-thumb", "Right thumb"),
    ("left-thumb", "Left thumb"),
];

// ── Users ────────────────────────────────────────────────────────────────────

fn picture(path: Option<&PathBuf>, size: f32, initials: &str, state: &ShellState) -> Message {
    let loaded = path.and_then(|p| state.pictures.get(&PictureKey::File(p.clone())));
    match loaded {
        Some(id) => wave_avatar_image(id, ImageStyle::default(), size),
        None => wave_avatar(initials.to_owned(), size, &state.theme),
    }
}

pub(super) fn body(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let Some(account) = &state.system.account else {
        return placeholder(Icon::Person, "No account service", state);
    };
    let draft = &settings.system;
    let shown = if account.name.is_empty() {
        &account.user
    } else {
        &account.name
    };

    let head = col()
        .w_full()
        .items_center()
        .gap(m::HEADING_GAP)
        .child(picture(
            account.icon.as_ref(),
            AVATAR,
            &initials(shown),
            state,
        ))
        .child(text(
            account.user.clone(),
            TypeStyle::BODY_M,
            state.theme.scheme.on_surface_variant,
        ));

    let value = draft
        .name
        .clone()
        .unwrap_or_else(|| triton_kit::TextInputState::new(account.name.clone()));
    let mut name =
        col()
            .gap(m::HEADING_GAP)
            .child(line(Field::Name, &value, "Full name", state, ctx));
    if draft.name.as_ref().is_some_and(|n| n.value != account.name) {
        name = name.child(small(
            "settings-rename",
            "Save",
            ButtonTone::Filled,
            system(SystemMsg::Rename),
            state,
            ctx,
        ));
    }
    let name = Setting::new("Name").below(name).build(state);

    let mut faces = Elements::new();
    for chunk in state.catalog.faces.chunks(8) {
        let mut faces_row = row().gap(m::HEADING_GAP);
        for face in chunk {
            let path = face.display().to_string();
            faces_row = faces_row.child(
                box_()
                    .id(NodeKey::named(&format!("settings-face-{path}")))
                    .press_scale(triton_design::motion::PRESS_SCALE)
                    .on_click(send(service(Command::SetAvatar(path.clone()))))
                    .child(picture(Some(face), FACE, "", state)),
            );
        }
        faces.push(faces_row);
    }
    let mut photo = Setting::new("Picture").below(col().gap(m::HEADING_GAP).children(faces));
    if account.icon.is_some() {
        photo = photo.control(small(
            "settings-face-none",
            "Remove",
            ButtonTone::Tonal,
            service(Command::SetAvatar(String::new())),
            state,
            ctx,
        ));
    }

    vec![
        head,
        group("", [name, photo.build(state)], state),
        group("Sign-in", sign_in(settings, state, ctx), state),
    ]
}

fn sign_in(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let draft = &settings.system;
    let label = if draft.password.is_some() {
        "Cancel"
    } else {
        "Change"
    };
    let mut password = Setting::new("Password").control(small(
        "settings-password",
        label,
        ButtonTone::Tonal,
        system(SystemMsg::PasswordForm),
        state,
        ctx,
    ));
    if let Some(form) = &draft.password {
        let mut fields = col().gap(m::HEADING_GAP);
        for (field, value, hint) in [
            (Field::Old, &form.old, "Current password"),
            (Field::New, &form.new, "New password"),
            (Field::Again, &form.again, "Confirm new password"),
        ] {
            fields = fields.child(password_field(
                &state.theme,
                ctx.interaction,
                ctx.anim,
                ctx.text,
                value,
                PasswordField {
                    key: NodeKey::named(&format!("settings-{field:?}")),
                    placeholder: hint.to_owned(),
                    revealed: form.revealed,
                    error: None,
                    caps_lock_override: None,
                    on_toggle_reveal: Some(ClickHandler::new(send(system(SystemMsg::Reveal)))),
                    on_submit: Some(ClickHandler::new(send(system(SystemMsg::ChangePassword)))),
                    on_event: Some(Box::new(move |event| typed(field, event))),
                    ..PasswordField::default()
                },
            ));
        }
        if let Some(problem) = form.problem() {
            fields = fields.child(note(problem, true, state));
        }
        if draft.outcome == Some(false) {
            let why = "Could not change the password. Check the current one, and make the new one longer.";
            fields = fields.child(note(why, true, state));
        }
        if form.waiting {
            fields = fields.child(note("Changing…", false, state));
        } else if form.ready() {
            fields = fields.child(small(
                "settings-password-change",
                "Change password",
                ButtonTone::Filled,
                system(SystemMsg::ChangePassword),
                state,
                ctx,
            ));
        }
        password = password.below(fields);
    } else if draft.outcome == Some(true) {
        password = password.subtitle("Password changed");
    }
    let mut rows = vec![password.build(state)];
    // GNOME's Automatic Login, as greetd's initial session.
    if let Some(on) = state.system.account.as_ref().and_then(|a| a.auto_login) {
        let row = Setting::new("Automatic login")
            .subtitle("Sign in at startup without the password")
            .control(flip(
                "settings-auto-login",
                on,
                service(Command::SetAutoLogin(!on)),
                state,
                ctx,
            ));
        rows.push(row.build(state));
    }
    rows.extend(fingerprints(state, ctx));
    rows
}

fn fingerprints(state: &ShellState, ctx: &mut ViewContext<'_>) -> Option<Message> {
    let held = state.system.account.as_ref()?.fingerprints.as_ref()?;
    let count = match held.len() {
        0 => "None added".to_owned(),
        1 => "1 finger".to_owned(),
        n => format!("{n} fingers"),
    };
    let mut setting = Setting::new("Fingerprints")
        .glyph(Icon::Fingerprint)
        .subtitle(count);
    if let Some(enroll) = state.system.enroll.as_ref().filter(|e| !e.done) {
        let progress = if enroll.stages > 0 {
            format!("{} of {}", enroll.passed.min(enroll.stages), enroll.stages)
        } else {
            enroll.passed.to_string()
        };
        let hint = match enroll.status.as_str() {
            "enroll-swipe-too-short" => "Too short. Try again.",
            "enroll-finger-not-centered" => "Center your finger on the reader.",
            "enroll-remove-and-retry" => "Lift your finger and try again.",
            _ => "Touch the reader again and again.",
        };
        setting = setting
            .subtitle(format!("{hint} {progress}"))
            .control(small(
                "settings-enroll-stop",
                "Cancel",
                ButtonTone::Tonal,
                service(Command::StopEnroll),
                state,
                ctx,
            ));
        return Some(setting.build(state));
    }
    let failed = state
        .system
        .enroll
        .as_ref()
        .is_some_and(|e| e.status != "enroll-completed");
    let mut below = col().gap(m::HEADING_GAP);
    if failed {
        below = below.child(note("The finger was not added.", true, state));
    }
    let mut add = row().gap(m::HEADING_GAP);
    for (finger, label) in FINGERS {
        if !held.iter().any(|f| f == finger) {
            add = add.child(small(
                &format!("settings-enroll-{finger}"),
                label,
                ButtonTone::Tonal,
                service(Command::EnrollFinger(finger.to_owned())),
                state,
                ctx,
            ));
        }
    }
    below = below.child(note("Add a finger", false, state)).child(add);
    if !held.is_empty() {
        setting = setting.control(small(
            "settings-fingers-delete",
            "Delete all",
            ButtonTone::Tonal,
            service(Command::DeleteFingers),
            state,
            ctx,
        ));
    }
    Some(setting.below(below).build(state))
}
