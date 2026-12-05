//! The login screen, laid out as the lock screen is: the date and the stacked
//! clock down the left over the dimmed wallpaper, who is signing in over the
//! password pill at the middle, the session to start top right, the others
//! who can sign in bottom right, and the power button bottom left.

use triton_engine::ui::ClickHandler;

use crate::metric::greeter as g;
use crate::metric::lock as m;
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::SIZE;
use triton_design::typography::{TypeStyle, Weight};
use triton_engine::{Element, FontSpec, NodeKey, ViewContext, box_, col, icon, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, CapsHint, Menu, MenuEntry, MenuItem, PasswordField,
    PasswordStatus, PasswordStyle, TextInput, TextInputState, button, menu, password_field,
    text_input, wave_avatar,
};

use super::{GreeterApp, GreeterMsg, Person, field_key, name_key};
use crate::keys::KeyPress;
use crate::session::face::{self, INK, at, rgba};
use crate::session::signin;

type Part = Element<GreeterMsg>;

pub(super) fn screen(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);

    let clock = face::enter_clock(ctx, "greeter-enter");
    let reveal = face::reveal_veil(ctx, "greeter-veil");

    let mut root = box_()
        .id(NodeKey::named("greeter"))
        .size(width, height)
        .bg(rgba(s.surface))
        .on_surface_key(|event| KeyPress::from_event(event).map(GreeterMsg::Key));
    if app.session_menu || app.power_open {
        root = root.on_click(|| GreeterMsg::CloseMenus);
    }
    root = app.backdrop.dimmed(root, m::DIM, width, height);
    root = face::veil(root, reveal, width, height);
    root = face::time(root, &app.clock, ctx.now, s, height, clock);

    // The pill sits at the very middle; the face stands to its left and the
    // name over it.
    let (x, y) = face::pill_at(width, height);
    let initials = app
        .people
        .get(app.selected)
        .map_or_else(|| "?".to_owned(), Person::initials);
    let avatar = face::arrive(
        wave_avatar(initials, m::FACE, &app.theme),
        clock,
        (0.12, 0.82),
        24.0,
        0.92,
    );
    let who = face::arrive(
        col()
            .size(m::PILL, g::WHO)
            .justify_end()
            .child(who(app, ctx)),
        clock,
        (0.12, 0.82),
        20.0,
        0.96,
    );
    let field = face::arrive(pill(app, ctx), clock, (0.15, 0.85), 24.0, 0.94);
    let (says, tone, weight) = words(app);
    let line = face::arrive(
        face::line(says, tone, weight, ctx.interaction.caps_lock(), &app.theme),
        clock,
        (0.2, 0.9),
        14.0,
        1.0,
    );

    root = root
        .child(at(avatar, x - m::FACE_GAP - m::FACE, y))
        .child(at(who, x, y - g::WHO_GAP - g::WHO))
        .child(at(field, x, y))
        .child(face::under_pill(line, width, y))
        .child(face::arrive(
            others(app, width, height, ctx),
            clock,
            (0.25, 1.0),
            12.0,
            0.96,
        ))
        .child(face::arrive(
            sessions(app, width),
            clock,
            (0.25, 1.0),
            -10.0,
            1.0,
        ));
    face::power(
        root,
        &app.theme,
        face::Power {
            key: "greeter-power",
            open: app.power_open,
            toggle: GreeterMsg::PowerMenu,
            choices: vec![
                (Icon::RestartAlt, "Restart", GreeterMsg::Restart),
                (Icon::PowerSettingsNew, "Shut down", GreeterMsg::ShutDown),
            ],
        },
        height,
        clock,
    )
}

/// The chosen person's name, or the field for someone else's.
fn who(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Part {
    if let Some(person) = app.people.get(app.selected) {
        return text(
            person.shown_name().to_owned(),
            FontSpec::ui(g::NAME).weight(Weight::Medium),
            INK,
        )
        .max_w(m::PILL)
        .truncate();
    }
    let input = text_input(
        &app.theme,
        ctx.interaction,
        ctx.text,
        &app.name,
        TextInput {
            key: name_key(),
            placeholder: "User name".to_owned(),
            lead_icon: Some(Icon::Person),
            on_event: Some(Box::new(|event| {
                KeyPress::from_event(event).map(GreeterMsg::NameKey)
            })),
            ..TextInput::default()
        },
    );
    row().w(m::PILL).child(input)
}

/// The password in the lock screen's Glass pill.
fn pill(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Part {
    let status = if app.error.is_some() {
        PasswordStatus::Wrong
    } else {
        PasswordStatus::Idle
    };
    let lead = if app.error.is_some() && !app.busy {
        Icon::Error
    } else {
        Icon::Lock
    };
    // While greetd answers, what was sent stays, dimmed.
    let sent;
    let state = if app.busy {
        sent = TextInputState::new("•".repeat(app.sent));
        &sent
    } else {
        &app.input
    };
    let field = password_field(
        &app.theme,
        ctx.interaction,
        ctx.anim,
        ctx.text,
        state,
        PasswordField {
            key: field_key(),
            style: PasswordStyle::Pill { width: m::PILL },
            status,
            busy: app.busy,
            lead_icon: Some(lead),
            caps_lock: CapsHint::Hidden,
            placeholder: "Password".to_owned(),
            revealed: app.revealed,
            on_toggle_reveal: Some(ClickHandler::new(|| GreeterMsg::Reveal)),
            on_submit: Some(ClickHandler::new(|| GreeterMsg::Submit)),
            on_event: Some(Box::new(|event| {
                KeyPress::from_event(event).map(GreeterMsg::Key)
            })),
            ..PasswordField::default()
        },
    );
    signin::shaken(field, app.failures, ctx)
}

/// What the line under the pill says, and in which tone and weight.
fn words(app: &GreeterApp) -> (String, triton_engine::Rgba, Weight) {
    if app.busy {
        let says = app.says.clone();
        return (
            says.unwrap_or_else(|| "Signing in…".to_owned()),
            INK,
            Weight::Normal,
        );
    }
    if let Some(error) = &app.error {
        return (
            error.clone(),
            rgba(app.theme.scheme.error),
            Weight::Semibold,
        );
    }
    let hint = if app.is_other() && app.name.value.is_empty() {
        "Type your user name"
    } else {
        "Type your password"
    };
    (hint.to_owned(), INK, Weight::Normal)
}

/// Bottom right: the others who can sign in, and someone not listed.
fn others(app: &GreeterApp, width: f32, height: f32, ctx: &mut ViewContext<'_>) -> Part {
    let people: Vec<Part> = (0..=app.people.len())
        .filter(|index| *index != app.selected)
        .map(|index| person(app, index, ctx))
        .collect();
    at(
        row()
            .size(width - m::EDGE, m::POWER)
            .items_center()
            .justify_end()
            .gap(g::GAP)
            .children(people),
        0.0,
        height - m::EDGE - m::POWER,
    )
}

fn person(app: &GreeterApp, index: usize, ctx: &mut ViewContext<'_>) -> Part {
    let (glyph, name) = match app.people.get(index) {
        Some(person) => (Icon::Person, person.shown_name().to_owned()),
        None => (Icon::Add, "Other user".to_owned()),
    };
    button(
        &app.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(&format!("greeter-person-{index}")),
            label: name,
            lead_icon: Some(glyph),
            tone: ButtonTone::Veil,
            size: ButtonSize::M,
            on_click: Some(ClickHandler::new(move || GreeterMsg::Pick(index))),
            ..Button::default()
        },
    )
}

/// Top right, where the lock shows what the machine is doing: the session
/// to start, which opens the list of them under it.
fn sessions(app: &GreeterApp, width: f32) -> Part {
    let name = app
        .session()
        .map_or("No sessions", |session| session.name.as_str());
    let arrow = if app.session_menu {
        Icon::ExpandLess
    } else {
        Icon::ExpandMore
    };
    let glyph = |which| icon(which, IconStyle::Outlined, SIZE.icon_s, INK);
    let picker = row()
        .id(NodeKey::named("greeter-session"))
        .h(m::STATUS_HEIGHT)
        .px(g::CHOICE_PAD)
        .gap(m::STATUS_ITEM_GAP)
        .items_center()
        .rounded(m::STATUS_HEIGHT / 2.0)
        .smoothing(0.0)
        .hover_bg(app.theme.veil_hi())
        .child(glyph(Icon::Monitor))
        .child(text(name.to_owned(), TypeStyle::LABEL_L, INK))
        .child(glyph(arrow))
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(|| GreeterMsg::SessionMenu);
    let mut corner = col()
        .w(width - m::EDGE)
        .items_end()
        .gap(g::GAP)
        .child(picker);
    if app.session_menu {
        let entries = app
            .sessions
            .iter()
            .enumerate()
            .map(|(index, session)| {
                MenuEntry::Item(MenuItem {
                    key: NodeKey::named(&format!("greeter-session-{index}")),
                    icon: (index == app.session).then_some(Icon::Check),
                    label: session.name.clone(),
                    on_click: Some(ClickHandler::new(move || GreeterMsg::Session(index))),
                    ..MenuItem::default()
                })
            })
            .collect();
        corner = corner.child(menu(
            &app.theme,
            Menu {
                key: NodeKey::named("greeter-session-menu"),
                width: g::MENU,
                entries,
                open_submenu: None,
            },
        ));
    }
    at(corner, 0.0, m::STATUS_TOP)
}
