//! The login screen: who is signing in, their password, the session to start,
//! and the way to turn the machine off.

use std::time::Duration;

use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::greeter as m;
use triton_design::motion::Easing;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Element, Keyframes, NodeKey, Rgba, Spring, SubtreeTransform, ViewContext, box_, col, icon, row,
    text,
};
use triton_kit::{
    ButtonSize, ButtonTone, IconButton, Menu, MenuEntry, MenuItem, PASSWORD_SHAKE_AMPLITUDE,
    PasswordField, TextInput, icon_button, menu, password_field, text_input, wave_avatar,
    wavy_ring,
};

use super::{GreeterApp, GreeterMsg, field_key, name_key};
use crate::keys::KeyPress;

pub(super) fn screen(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
    let s = &app.theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);

    let mut root = box_()
        .id(NodeKey::named("greeter"))
        .size(width, height)
        .bg(Rgba::from_color(s.surface))
        .on_surface_key(|event| KeyPress::from_event(event).map(GreeterMsg::Key));
    root = app.backdrop.under(root, s, width, height);

    let centre = col()
        .id(NodeKey::named("greeter-centre"))
        .absolute()
        .inset_xy(0.0, 0.0)
        .size(width, height)
        .items_center()
        .justify_center()
        .gap(m::CENTRE_GAP)
        .child(people(app, width, ctx))
        .child(who(app, ctx))
        .child(field(app, ctx))
        .child(note(app))
        .child(session_picker(app));

    root.child(brand(app))
        .child(time(app, width, ctx))
        .child(centre)
        .child(power(app, width, height, ctx))
}

fn brand(app: &GreeterApp) -> Element<GreeterMsg> {
    let s = &app.theme.scheme;
    row()
        .absolute()
        .inset_xy(m::SIDE, m::SIDE)
        .gap(m::GAP)
        .items_center()
        .child(
            box_()
                .size(m::BRAND, m::BRAND)
                .wave()
                .bg(Rgba::from_color(s.primary)),
        )
        .child(text(
            "triton",
            TypeStyle::HEADLINE_M,
            Rgba::from_color(s.on_surface),
        ))
}

fn time(app: &GreeterApp, width: f32, ctx: &ViewContext<'_>) -> Element<GreeterMsg> {
    let ink = Rgba::from_color(app.theme.scheme.on_surface);
    // A box over the whole top lets the lines end at the inset from the right.
    col()
        .id(NodeKey::named("greeter-time"))
        .absolute()
        .inset_xy(0.0, m::SIDE)
        .w(width)
        .px(m::SIDE)
        .items_end()
        .child(text(
            app.clock.format_time(ctx.now),
            TypeStyle::DISPLAY,
            ink,
        ))
        .child(text(
            app.clock.format_long_date(ctx.now),
            TypeStyle::TITLE_M,
            ink,
        ))
}

/// The chosen person stays in the middle; the others slide past.
fn people(app: &GreeterApp, width: f32, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
    let mut strip = box_()
        .id(NodeKey::named("greeter-people"))
        .size(width, m::RING)
        .flex_shrink(0.0)
        .clip();
    let first = m::RING * 0.5 + m::SPACING + m::OTHER * 0.5;
    for index in 0..=app.people.len() {
        let chosen = index == app.selected;
        let steps = index.abs_diff(app.selected) as f32;
        let away = if chosen {
            0.0
        } else {
            first + (steps - 1.0) * (m::OTHER + m::SPACING)
        };
        let centre = width * 0.5 + if index < app.selected { -away } else { away };
        let size = if chosen { m::RING } else { m::OTHER };
        let x = ctx.anim.spring_px(
            NodeKey::named(&format!("greeter-slide-{index}")),
            centre,
            Spring::SPATIAL,
        );
        strip = strip.child(
            person(app, index, size, ctx)
                .absolute()
                .inset_xy((x - size * 0.5).round(), (m::RING - size) * 0.5),
        );
    }
    strip
}

fn person(
    app: &GreeterApp,
    index: usize,
    size: f32,
    ctx: &mut ViewContext<'_>,
) -> Element<GreeterMsg> {
    let chosen = index == app.selected;
    let diameter = if chosen { m::SELECTED } else { m::OTHER };
    let mut spot = box_()
        .id(NodeKey::named(&format!("greeter-person-{index}")))
        .size(size, size)
        .items_center()
        .justify_center()
        .rounded(size * 0.5)
        .on_click(move || GreeterMsg::Pick(index));
    if chosen {
        spot = spot.child(
            wavy_ring(m::RING, m::RING_STROKE, 1.0, &app.theme, ctx.anim)
                .absolute()
                .inset_xy(0.0, 0.0),
        );
    }
    let s = &app.theme.scheme;
    let avatar = match app.people.get(index) {
        Some(person) => wave_avatar(person.initials(), diameter, &app.theme),
        None => box_()
            .size(diameter, diameter)
            .wave()
            .bg(app.theme.veil_hi())
            .items_center()
            .justify_center()
            .child(icon(
                Icon::Add,
                IconStyle::Outlined,
                SIZE.icon_l,
                Rgba::from_color(s.on_surface),
            )),
    };
    spot = spot.child(avatar);
    if !chosen {
        // Everyone else is named under their avatar.
        let name = app
            .people
            .get(index)
            .map_or("Other…", |person| &person.name);
        spot = spot.child(
            col()
                .absolute()
                .inset_xy(
                    -m::SPACING * 0.5,
                    f32::midpoint(size, diameter) + m::GAP * 0.5,
                )
                .w(size + m::SPACING)
                .items_center()
                .child(text(
                    name,
                    TypeStyle::LABEL_L,
                    Rgba::from_color(s.on_surface_variant),
                )),
        );
    }
    spot
}

/// The chosen person's name, or the field for someone else's.
fn who(app: &GreeterApp, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
    if let Some(person) = app.people.get(app.selected) {
        return row().child(text(
            person.name.clone(),
            TypeStyle::DISPLAY,
            Rgba::from_color(app.theme.scheme.on_surface),
        ));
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
    let a = PASSWORD_SHAKE_AMPLITUDE;
    let frames = Keyframes::new(Duration::from_millis(300), 0.0_f32)
        .at(0.2, -a, Easing::Linear)
        .at(0.45, a, Easing::Linear)
        .at(0.7, -a * 0.5, Easing::Linear)
        .at(1.0, 0.0, Easing::Linear);
    let shake = if app.failures > 0 {
        ctx.anim.keyframes_with_trigger(
            NodeKey::named("greeter-shake"),
            &frames,
            app.failures.into(),
        )
    } else {
        0.0
    };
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
        },
        &app.theme,
        ctx.interaction,
        ctx.anim,
        ctx.text,
    );
    col().w(m::FIELD).child(input).transform(SubtreeTransform {
        translate_x: shake,
        ..SubtreeTransform::IDENTITY
    })
}

/// What happened, in a line that keeps its place when there is nothing to say.
fn note(app: &GreeterApp) -> Element<GreeterMsg> {
    let s = &app.theme.scheme;
    let (words, ink) = if let Some(error) = &app.error {
        (error.as_str(), s.error)
    } else if app.busy {
        let words = app.says.as_deref().unwrap_or("Signing in…");
        (words, s.on_surface_variant)
    } else {
        ("", s.on_surface_variant)
    };
    row()
        .id(NodeKey::named("greeter-note"))
        .h(m::NOTE)
        .items_center()
        .child(text(words, TypeStyle::BODY_S, Rgba::from_color(ink)))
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
    let mut anchor = col().w(m::MENU).items_center().child(button);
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
        // Hung below the chip without moving anything above it.
        anchor = anchor.child(list.absolute().inset_xy(0.0, SIZE.control_m));
    }
    anchor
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
