//! The login screen: the date and time over the blurred wallpaper, the card
//! that takes the password, and in the corners who else can sign in, the
//! session to start, and the way to turn the machine off.

use std::time::Instant;
use triton_engine::ui::ClickHandler;

use triton_design::icon::Icon;
use triton_design::material::Material;
use triton_design::metric::greeter as m;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{Edges, Element, FontSpec, NodeKey, Rgba, ViewContext, box_, col, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, IconButton, Menu, MenuEntry, MenuItem, PasswordField,
    TextInput, Theme, button, icon_button, menu, panel, password_field, text_input, wave_avatar,
};

use super::{GreeterApp, GreeterMsg, Person, field_key, name_key};
use crate::clock::Clock;
use crate::keys::KeyPress;
use crate::session::signin;

/// The date over a large time.
fn heading<M>(clock: &Clock, now: Instant, theme: &Theme, height: f32) -> Element<M> {
    let ink = Rgba::from_color(theme.scheme.on_surface);
    let size = (height * m::CLOCK_SHARE).min(m::CLOCK).round();
    col()
        .items_center()
        .child(text(
            clock.format_long_date(now),
            TypeStyle::HEADLINE_M,
            ink,
        ))
        // Even figures: the centred time holds still as the minutes turn.
        .child(text(
            clock.format_time(now),
            FontSpec::display(size).tabular(),
            ink,
        ))
}

/// The avatar, the name (or a field for it), one line of news and the password.
fn card<M: 'static>(
    theme: &Theme,
    initials: String,
    name: Element<M>,
    news: String,
    wrong: bool,
    field: Element<M>,
) -> Element<M> {
    let s = &theme.scheme;
    let tone = if wrong { s.error } else { s.on_surface_variant };
    let words = col().items_center().child(name).child(text(
        news,
        TypeStyle::BODY_S,
        Rgba::from_color(tone),
    ));
    panel(Material::Glass, RADII.xl, theme)
        .id(NodeKey::named("signin-card"))
        .w(m::CARD)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .items_center()
        .child(wave_avatar(initials, m::AVATAR, theme))
        .child(words)
        .child(field)
}

fn name<M>(name: &str, theme: &Theme) -> Element<M> {
    text(
        name.to_owned(),
        TypeStyle::HEADLINE_M,
        Rgba::from_color(theme.scheme.on_surface),
    )
}

/// The heading at the top and the card at the bottom.
fn column<M>(width: f32, height: f32, top: Element<M>, card: Element<M>) -> Element<M> {
    col()
        .id(NodeKey::named("signin-column"))
        .absolute()
        .inset_xy(0.0, 0.0)
        .size(width, height)
        .items_center()
        .justify_between()
        .p(Edges::new(m::TOP, 0.0, m::BOTTOM, 0.0))
        .child(top)
        .child(card)
}

pub(super) fn screen(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
    let s = &app.theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);

    let mut root = box_()
        .id(NodeKey::named("greeter"))
        .size(width, height)
        .bg(Rgba::from_color(s.surface))
        .on_surface_key(|event| KeyPress::from_event(event).map(GreeterMsg::Key));
    root = app.backdrop.under(root, s, width, height);

    let top = heading(&app.clock, ctx.now, &app.theme, height);
    let initials = app
        .people
        .get(app.selected)
        .map_or_else(|| "?".to_owned(), Person::initials);
    let who = who(app, ctx);
    let field = field(app, ctx);
    let wrong = app.error.is_some();
    let card = card(&app.theme, initials, who, news(app), wrong, field);
    root.child(column(width, height, top, card))
        .child(choices(app, height, ctx))
        .child(power(app, width, height, ctx))
}

/// The chosen person's name, or the field for someone else's.
fn who(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
    if let Some(person) = app.people.get(app.selected) {
        return name(person.shown_name(), &app.theme);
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
    row().w(m::FIELD).child(input)
}

fn field(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
    let input = password_field(
        &app.theme,
        ctx.interaction,
        ctx.anim,
        ctx.text,
        &app.input,
        PasswordField {
            key: field_key(),
            placeholder: "Password".to_owned(),
            revealed: app.revealed,
            error: None,
            caps_lock_override: None,
            on_toggle_reveal: Some(ClickHandler::new(|| GreeterMsg::Reveal)),
            on_submit: Some(ClickHandler::new(|| GreeterMsg::Submit)),
            on_event: Some(Box::new(|event| {
                KeyPress::from_event(event).map(GreeterMsg::Key)
            })),
            ..PasswordField::default()
        },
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
fn choices(app: &GreeterApp, height: f32, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
    let others: Vec<_> = (0..=app.people.len())
        .filter(|index| *index != app.selected)
        .map(|index| person(app, index, ctx))
        .collect();
    col()
        .id(NodeKey::named("greeter-choices"))
        .absolute()
        .inset_xy(m::SIDE, 0.0)
        .size(m::MENU, height - m::SIDE)
        .justify_end()
        .items_start()
        .gap(m::GAP)
        .children(others)
        .child(session_picker(app, ctx))
}

fn person(app: &GreeterApp, index: usize, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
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

fn session_picker(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
    let name = app
        .session()
        .map_or("No sessions", |session| session.name.as_str());
    let arrow = if app.session_menu {
        Icon::ExpandLess
    } else {
        Icon::ExpandMore
    };
    let button = button(
        &app.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("greeter-session"),
            label: name.to_owned(),
            lead_icon: Some(Icon::Monitor),
            trail_icon: Some(arrow),
            tone: ButtonTone::Veil,
            size: ButtonSize::M,
            on_click: Some(ClickHandler::new(|| GreeterMsg::SessionMenu)),
            ..Button::default()
        },
    );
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
                    on_click: Some(ClickHandler::new(move || GreeterMsg::Session(index))),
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
                on_click: Some(ClickHandler::new(move || msg.clone())),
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
