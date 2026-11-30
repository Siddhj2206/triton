//! The lock screen: the date and time over the blurred wallpaper, and the card
//! that takes the password.

use std::time::Duration;

use triton_design::material::Material;
use triton_design::metric::lock as m;
use triton_design::motion::Easing;
use triton_design::shape::RADII;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, FontSpec, Keyframes, NodeKey, Rgba, SubtreeTransform, ViewContext, box_, col,
    text,
};
use triton_kit::{PASSWORD_SHAKE_AMPLITUDE, PasswordField, panel, password_field, wave_avatar};

use super::{LockApp, LockMsg, field_key};
use crate::keys::KeyPress;

fn field(app: &LockApp, ctx: &mut ViewContext<'_>) -> Element<LockMsg> {
    let a = PASSWORD_SHAKE_AMPLITUDE;
    let frames = Keyframes::new(Duration::from_millis(300), 0.0_f32)
        .at(0.2, -a, Easing::Linear)
        .at(0.45, a, Easing::Linear)
        .at(0.7, -a * 0.5, Easing::Linear)
        .at(1.0, 0.0, Easing::Linear);
    let shake = if app.failures > 0 {
        ctx.anim
            .keyframes_with_trigger(NodeKey::named("lock-shake"), &frames, app.failures.into())
    } else {
        0.0
    };
    password_field(
        &app.input,
        PasswordField {
            key: field_key(),
            placeholder: if app.busy { "Checking…" } else { "Password" }.to_owned(),
            revealed: app.revealed,
            error: None,
            caps_lock_override: None,
            on_toggle_reveal: Some(Box::new(|| LockMsg::Reveal)),
            on_submit: Some(Box::new(|| LockMsg::Submit)),
            on_event: Some(Box::new(|event| {
                KeyPress::from_event(event).map(LockMsg::Key)
            })),
        },
        &app.theme,
        ctx.interaction,
        ctx.anim,
        ctx.text,
    )
    .transform(SubtreeTransform {
        translate_x: shake,
        ..SubtreeTransform::IDENTITY
    })
}

fn caption(app: &LockApp, ctx: &ViewContext<'_>) -> String {
    if let Some(error) = &app.error {
        return error.clone();
    }
    if app.busy {
        return app.says.clone().unwrap_or_else(|| "Checking…".to_owned());
    }
    if let Some(words) = &app.finger {
        return words.clone();
    }
    match ctx.now.saturating_duration_since(app.locked_at).as_secs() / 60 {
        0 => "Locked".to_owned(),
        1 => "Locked 1 minute ago".to_owned(),
        minutes => format!("Locked {minutes} minutes ago"),
    }
}

fn card(app: &LockApp, ctx: &mut ViewContext<'_>) -> Element<LockMsg> {
    let s = &app.theme.scheme;
    let note = if app.error.is_some() {
        s.error
    } else {
        s.on_surface_variant
    };
    let words = col()
        .items_center()
        .child(text(
            app.user.name.clone(),
            TypeStyle::HEADLINE_M,
            Rgba::from_color(s.on_surface),
        ))
        .child(text(
            caption(app, ctx),
            TypeStyle::BODY_S,
            Rgba::from_color(note),
        ));
    let field = field(app, ctx);
    panel(Material::Glass, RADII.xl, &app.theme)
        .id(NodeKey::named("lock-card"))
        .w(m::CARD)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .items_center()
        .child(wave_avatar(app.user.initials(), m::AVATAR, &app.theme))
        .child(words)
        .child(field)
}

pub(super) fn screen(app: &LockApp, ctx: &mut ViewContext<'_>) -> Element<LockMsg> {
    let s = &app.theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
    let ink = Rgba::from_color(s.on_surface);

    let mut root = box_()
        .id(NodeKey::named("lock"))
        .size(width, height)
        // Opaque whatever happens: nothing behind may show.
        .bg(Rgba::from_color(s.surface))
        .on_surface_key(|event| KeyPress::from_event(event).map(LockMsg::Key));
    root = app.backdrop.under(root, s, width, height);

    let clock_size = (height * m::CLOCK_SHARE).min(m::CLOCK).round();
    let top = col()
        .items_center()
        .child(text(
            app.clock.format_long_date(ctx.now),
            TypeStyle::HEADLINE_M,
            ink,
        ))
        .child(text(
            app.clock.format_time(ctx.now),
            FontSpec::display(clock_size).weight(600),
            ink,
        ));
    let mut top = top;
    // Which applications, and how many; never what they say.
    for (name, count) in app.notes.iter().take(4) {
        let what = if *count == 1 {
            "notification"
        } else {
            "notifications"
        };
        top = top.child(text(
            format!("{name} · {count} {what}"),
            TypeStyle::BODY_M,
            ink,
        ));
    }
    let card = card(app, ctx);
    root.child(
        col()
            .id(NodeKey::named("lock-column"))
            .absolute()
            .inset_xy(0.0, 0.0)
            .size(width, height)
            .items_center()
            .justify_between()
            .p(Edges::new(m::TOP, 0.0, m::BOTTOM, 0.0))
            .child(top)
            .child(card),
    )
}
