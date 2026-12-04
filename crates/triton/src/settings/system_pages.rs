//! The Users, Date & Time and Region pages.

use std::path::PathBuf;

use triton_design::icon::Icon;
use triton_design::metric::settings as m;
use triton_design::typography::TypeStyle;
use triton_engine::{Element, ImageStyle, InputEvent, NodeKey, ViewContext, box_, col, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, ListFill, PasswordField, SearchField, SearchMode, button,
    list_group, list_row, list_row_text, password_field, search_field, switch, wave_avatar,
    wave_avatar_image,
};
use triton_services::Command;

use super::pages::{Elements, Setting, choice, group, placeholder, send};
use super::system_draft::{Field, SystemMsg};
use super::{OpenList, SettingsMsg, State};
use crate::keys::KeyPress;
use crate::locale::Measure;
use crate::pictures::PictureKey;
use crate::shell::ShellMessage;
use crate::state::ShellState;

type Message = Element<ShellMessage>;

/// A long list shows this many matches.
const MATCHES: usize = 6;
const AVATAR: f32 = 64.0;
const FACE: f32 = 40.0;

/// The finger names fprintd knows, as the page says them.
pub const FINGERS: [(&str, &str); 4] = [
    ("right-index-finger", "Right index"),
    ("left-index-finger", "Left index"),
    ("right-thumb", "Right thumb"),
    ("left-thumb", "Left thumb"),
];

fn system(msg: SystemMsg) -> SettingsMsg {
    SettingsMsg::System(msg)
}

fn service(command: Command) -> SettingsMsg {
    SettingsMsg::Service(command)
}

fn typed(field: Field, event: &InputEvent) -> Option<ShellMessage> {
    let press = KeyPress::from_event(event)?;
    Some(ShellMessage::Settings(system(SystemMsg::Typed(
        field, press,
    ))))
}

fn small(
    key: &str,
    label: &str,
    tone: ButtonTone,
    on: SettingsMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(key),
            label: label.to_owned(),
            tone,
            size: ButtonSize::S,
            on_click: Some(Box::new(send(on))),
            ..Button::default()
        },
    )
}

fn flip(
    key: &str,
    on: bool,
    to: SettingsMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    switch(
        NodeKey::named(key),
        on,
        false,
        &state.theme,
        ctx.interaction,
        ctx.anim,
        send(to),
    )
}

fn line(
    field: Field,
    value: &triton_kit::TextInputState,
    hint: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    search_field(
        value,
        SearchField {
            key: NodeKey::named(&format!("settings-{field:?}")),
            placeholder: hint.to_owned(),
            mode: SearchMode::Command,
            keycap_hint: None,
            on_clear: None,
            on_event: Some(Box::new(move |event: &InputEvent| typed(field, event))),
        },
        &state.theme,
        ctx.interaction,
        ctx.text,
    )
}

fn note(words: &str, bad: bool, state: &ShellState) -> Message {
    let scheme = &state.theme.scheme;
    let ink = if bad {
        scheme.error
    } else {
        scheme.on_surface_variant
    };
    text(words.to_owned(), TypeStyle::BODY_S, ink)
}

// ── About ────────────────────────────────────────────────────────────────────

/// GNOME's About: the device name to edit, then what the machine is.
pub(super) fn about(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let mut pages = Elements::new();
    let host = state.system.host.as_ref();
    if let Some(host) = host {
        let draft = &settings.system;
        let value = draft
            .device
            .clone()
            .unwrap_or_else(|| triton_kit::TextInputState::new(host.name.clone()));
        let mut name =
            col()
                .gap(m::HEADING_GAP)
                .child(line(Field::Device, &value, "Device name", state, ctx));
        if draft
            .device
            .as_ref()
            .is_some_and(|n| n.value.trim() != host.name)
        {
            name = name.child(small(
                "settings-rename-device",
                "Rename",
                ButtonTone::Filled,
                system(SystemMsg::RenameDevice),
                state,
                ctx,
            ));
        }
        let row = Setting::new("Device name")
            .subtitle(format!("Seen on the network as {}", host.hostname))
            .below(name)
            .build(state);
        pages.push(group("", [row], state));
    }
    let mut facts: Vec<(&str, String)> = Vec::new();
    if let Some(host) = host {
        let known = [
            ("Hardware model", &host.model),
            ("Operating system", &host.system),
            ("Firmware version", &host.firmware),
            ("Kernel version", &host.kernel),
        ];
        for (name, value) in known {
            if let Some(value) = value {
                facts.push((name, value.clone()));
            }
        }
    }
    facts.extend([
        ("Triton", env!("CARGO_PKG_VERSION").to_owned()),
        ("Compositor", "niri".to_owned()),
        ("Settings file", "~/.config/triton/config.kdl".to_owned()),
    ]);
    let rows = facts
        .into_iter()
        .map(|(name, value)| Setting::new(name).subtitle(value).build(state));
    pages.push(group("System", rows, state));
    pages
}

// ── Users ────────────────────────────────────────────────────────────────────

fn picture(path: Option<&PathBuf>, size: f32, initials: &str, state: &ShellState) -> Message {
    let loaded = path.and_then(|p| state.pictures.get(&PictureKey::File(p.clone())));
    match loaded {
        Some(id) => wave_avatar_image(id, ImageStyle::default(), size),
        None => wave_avatar(initials.to_owned(), size, &state.theme),
    }
}

fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

pub(super) fn users(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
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
    for chunk in state.faces.chunks(8) {
        let mut faces_row = row().gap(m::HEADING_GAP);
        for face in chunk {
            let path = face.display().to_string();
            faces_row = faces_row.child(
                box_()
                    .id(NodeKey::named(&format!("settings-face-{path}")))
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
                value,
                PasswordField {
                    key: NodeKey::named(&format!("settings-{field:?}")),
                    placeholder: hint.to_owned(),
                    revealed: form.revealed,
                    error: None,
                    caps_lock_override: None,
                    on_toggle_reveal: Some(Box::new(send(system(SystemMsg::Reveal)))),
                    on_submit: Some(Box::new(send(system(SystemMsg::ChangePassword)))),
                    on_event: Some(Box::new(move |event| typed(field, event))),
                    ..PasswordField::default()
                },
                &state.theme,
                ctx.interaction,
                ctx.anim,
                ctx.text,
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

// ── Date & Time, Region ──────────────────────────────────────────────────────

/// A row holding one of a long list, which opens to be searched.
#[allow(clippy::too_many_arguments)]
fn searched<'a>(
    field: Field,
    title: &str,
    held: String,
    all: impl Iterator<Item = (&'a str, String)>,
    with: impl Fn(&str) -> SettingsMsg,
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let open = settings.list == Some(OpenList::System(field));
    let label = if open { "Cancel" } else { "Change" };
    let mut setting = Setting::new(title).subtitle(held).control(small(
        &format!("settings-list-{field:?}"),
        label,
        ButtonTone::Tonal,
        system(SystemMsg::List(field)),
        state,
        ctx,
    ));
    if open {
        let filter = &settings.system.filter;
        let wanted = filter.value.to_lowercase().replace(' ', "_");
        let spoken = filter.value.to_lowercase();
        let theme = &state.theme;
        let rows: Elements = all
            .filter(|(code, name)| {
                code.to_lowercase().contains(&wanted) || name.to_lowercase().contains(&spoken)
            })
            .take(MATCHES)
            .map(|(code, name)| {
                list_row(
                    NodeKey::named(&format!("settings-found-{code}")),
                    ListFill::Raised,
                    false,
                    theme,
                    Some(Box::new(send(with(code)))),
                    [list_row_text(&name, None, false, theme)],
                )
            })
            .collect();
        let below = col()
            .gap(m::HEADING_GAP)
            .child(line(field, filter, "Search", state, ctx))
            .child(list_group(ListFill::Raised, theme, rows));
        setting = setting.below(below);
    }
    setting.build(state)
}

pub(super) fn date_time(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let mut page = Elements::new();
    if let Some(time) = &state.system.time {
        let auto = state.prefs.auto_zone;
        let mut rows = Vec::new();
        if time.can_ntp {
            rows.push(
                Setting::new("Set time automatically")
                    .subtitle("From the network")
                    .control(flip(
                        "settings-ntp",
                        time.ntp,
                        service(Command::SetNtp(!time.ntp)),
                        state,
                        ctx,
                    ))
                    .build(state),
            );
        }
        rows.push(
            Setting::new("Set time zone automatically")
                .subtitle("From your location")
                .control(flip(
                    "settings-auto-zone",
                    auto,
                    SettingsMsg::AutoZone(!auto),
                    state,
                    ctx,
                ))
                .build(state),
        );
        let held = time.zone.replace('_', " ");
        if auto {
            rows.push(Setting::new("Time zone").subtitle(held).build(state));
        } else {
            let all = state
                .zones
                .iter()
                .map(|zone| (zone.as_str(), zone.replace('_', " ")));
            rows.push(searched(
                Field::Zone,
                "Time zone",
                held,
                all,
                |zone| service(Command::SetTimezone(zone.to_owned())),
                settings,
                state,
                ctx,
            ));
        }
        page.push(group("", rows, state));
    }
    let twelve = state.prefs.twelve_hour;
    let options = [(false, "24-hour"), (true, "AM / PM")].map(|(value, label)| {
        (
            label.to_owned(),
            value == twelve,
            SettingsMsg::TwelveHour(value),
        )
    });
    let format = Setting::new("Time format")
        .below(choice("settings-time-format", options, state))
        .build(state);
    page.push(group("", [format], state));
    page
}

pub(super) fn region(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let locales = &state.locales;
    if locales.all.is_empty() {
        return placeholder(Icon::Language, "No languages to choose from", state);
    }
    let all = || {
        locales
            .all
            .iter()
            .map(|(code, name)| (code.as_str(), name.clone()))
    };
    let rows = [
        searched(
            Field::Language,
            "Language",
            locales.name(&locales.language),
            all(),
            |code| SettingsMsg::Locale(code.to_owned(), locales.formats.clone()),
            settings,
            state,
            ctx,
        ),
        searched(
            Field::Formats,
            "Formats",
            locales.name(&locales.formats),
            all(),
            |code| SettingsMsg::Locale(locales.language.clone(), code.to_owned()),
            settings,
            state,
            ctx,
        ),
    ];
    let units = [
        ("Follow formats", Measure::Formats),
        ("Metric", Measure::Metric),
        ("Imperial", Measure::Imperial),
    ]
    .map(|(label, measure)| {
        (
            label.to_owned(),
            locales.measure == measure,
            SettingsMsg::Measure(measure),
        )
    });
    let units = Setting::new("Units")
        .subtitle("Temperature, distance and other measurements")
        .below(choice("settings-units", units, state))
        .build(state);
    let mut page = vec![group("", rows, state), group("", [units], state)];
    page.push(note(
        "Changes apply the next time you sign in.",
        false,
        state,
    ));
    page
}
