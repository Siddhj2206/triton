//! The login screen: the lock screen's heading and card, and in the corners who
//! else can sign in, the session to start, and the way to turn the machine off.

use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::greeter as m;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{Element, NodeKey, Rgba, ViewContext, box_, col, icon, row, text};
use triton_kit::{
    ButtonSize, ButtonTone, IconButton, Menu, MenuEntry, MenuItem, PasswordField, TextInput,
    icon_button, menu, password_field, text_input,
};

use super::{GreeterApp, GreeterMsg, Person, field_key, name_key};
use crate::keys::KeyPress;
use crate::signin;

pub(super) fn screen(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
    let s = &app.theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);

    let mut root = box_()
        .id(NodeKey::named("greeter"))
        .size(width, height)
        .bg(Rgba::from_color(s.surface))
        .on_surface_key(|event| KeyPress::from_event(event).map(GreeterMsg::Key));
    root = app.backdrop.under(root, s, width, height);

    let top = signin::heading(&app.clock, ctx.now, &app.theme, height);
    let initials = app
        .people
        .get(app.selected)
        .map_or_else(|| "?".to_owned(), Person::initials);
    let who = who(app, ctx);
    let field = field(app, ctx);
    let wrong = app.error.is_some();
    let card = signin::card(&app.theme, initials, who, news(app), wrong, field);
    root.child(signin::column(width, height, top, card))
        .child(choices(app, height))
        .child(power(app, width, height, ctx))
}

/// The chosen person's name, or the field for someone else's.
fn who(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
    if let Some(person) = app.people.get(app.selected) {
        return signin::name(&person.name, &app.theme);
    }
    let input = text_input(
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
        &app.theme,
        ctx.interaction,
        ctx.text,
    );
    row().w(m::FIELD).child(input)
}

fn field(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
    let input = password_field(
        &app.input,
        PasswordField {
            key: field_key(),
            placeholder: "Password".to_owned(),
            revealed: app.revealed,
            error: None,
            caps_lock_override: None,
            on_toggle_reveal: Some(Box::new(|| GreeterMsg::Reveal)),
            on_submit: Some(Box::new(|| GreeterMsg::Submit)),
            on_event: Some(Box::new(|event| {
                KeyPress::from_event(event).map(GreeterMsg::Key)
            })),
            ..PasswordField::default()
        },
        &app.theme,
        ctx.interaction,
        ctx.anim,
        ctx.text,
    );
    signin::shaken(input, app.failures, ctx)
}

/// What happened, or what is being asked for.
fn news(app: &GreeterApp) -> String {
    if let Some(error) = &app.error {
        return error.clone();
    }
    if app.busy {
        return app.says.clone().unwrap_or_else(|| "Signing in…".to_owned());
    }
    "Sign in".to_owned()
}

/// Bottom left: the other people, someone not listed, and the session.
fn choices(app: &GreeterApp, height: f32) -> Element<GreeterMsg> {
    let others = (0..=app.people.len())
        .filter(|index| *index != app.selected)
        .map(|index| person(app, index));
    col()
        .id(NodeKey::named("greeter-choices"))
        .absolute()
        .inset_xy(m::SIDE, 0.0)
        .size(m::MENU, height - m::SIDE)
        .justify_end()
        .items_start()
        .gap(m::GAP)
        .children(others)
        .child(session_picker(app))
}

fn person(app: &GreeterApp, index: usize) -> Element<GreeterMsg> {
    let s = &app.theme.scheme;
    let ink = Rgba::from_color(s.on_surface);
    let (glyph, name) = match app.people.get(index) {
        Some(person) => (Icon::Person, person.name.clone()),
        None => (Icon::Add, "Other user".to_owned()),
    };
    row()
        .id(NodeKey::named(&format!("greeter-person-{index}")))
        .h(SIZE.control_m)
        .px(m::GAP)
        .gap(m::GAP * 0.5)
        .items_center()
        .rounded(SIZE.control_m * 0.5)
        .bg(app.theme.veil())
        .hover_bg(app.theme.veil_hi())
        .on_click(move || GreeterMsg::Pick(index))
        .child(icon(glyph, IconStyle::Outlined, SIZE.icon_s, ink))
        .child(text(name, TypeStyle::LABEL_L, ink))
}

fn session_picker(app: &GreeterApp) -> Element<GreeterMsg> {
    let name = app
        .session()
        .map_or("No sessions", |session| session.name.as_str());
    let s = &app.theme.scheme;
    let ink = Rgba::from_color(s.on_surface);
    let soft = Rgba::from_color(s.on_surface_variant);
    let arrow = if app.session_menu {
        Icon::ExpandLess
    } else {
        Icon::ExpandMore
    };
    let button = row()
        .id(NodeKey::named("greeter-session"))
        .h(SIZE.control_m)
        .px(m::GAP)
        .gap(m::GAP * 0.5)
        .items_center()
        .rounded(SIZE.control_m * 0.5)
        .bg(app.theme.veil())
        .hover_bg(app.theme.veil_hi())
        .on_click(|| GreeterMsg::SessionMenu)
        .child(icon(Icon::Monitor, IconStyle::Outlined, SIZE.icon_s, soft))
        .child(text(name.to_owned(), TypeStyle::LABEL_L, ink))
        .child(icon(arrow, IconStyle::Outlined, SIZE.icon_s, soft));
    let mut anchor = col().items_start().gap(m::GAP);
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
                    on_click: Some(Box::new(move || GreeterMsg::Session(index))),
                    ..MenuItem::default()
                })
            })
            .collect();
        let list = menu(
            &app.theme,
            Menu {
                key: NodeKey::named("greeter-session-menu"),
                width: m::MENU,
                entries,
                open_submenu: None,
            },
        );
        anchor = anchor.child(list);
    }
    anchor.child(button)
}

fn power(
    app: &GreeterApp,
    width: f32,
    height: f32,
    ctx: &mut ViewContext<'_>,
) -> Element<GreeterMsg> {
    let mut button = |key: &str, glyph, msg: GreeterMsg| {
        icon_button(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named(key),
                icon: glyph,
                toggled: false,
                tone: ButtonTone::Veil,
                size: ButtonSize::M,
                disabled: false,
                on_click: Some(Box::new(move || msg.clone())),
            },
        )
    };
    let restart = button("greeter-restart", Icon::RestartAlt, GreeterMsg::Restart);
    let off = button(
        "greeter-shut-down",
        Icon::PowerSettingsNew,
        GreeterMsg::ShutDown,
    );
    row()
        .absolute()
        .inset_xy(
            width - m::SIDE - 2.0 * SIZE.control_m - m::GAP,
            height - m::SIDE - SIZE.control_m,
        )
        .gap(m::GAP)
        .child(restart)
        .child(off)
}
