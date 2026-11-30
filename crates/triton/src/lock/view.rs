//! The lock screen: the date and time over the blurred wallpaper, and the card
//! that takes the password.

use triton_design::typography::TypeStyle;
use triton_engine::{Element, NodeKey, Rgba, ViewContext, box_, text};
use triton_kit::{PasswordField, password_field};

use super::{LockApp, LockMsg, field_key};
use crate::keys::KeyPress;
use crate::signin;

fn field(app: &LockApp, ctx: &mut ViewContext<'_>) -> Element<LockMsg> {
    let field = password_field(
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
    );
    signin::shaken(field, app.failures, ctx)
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

pub(super) fn screen(app: &LockApp, ctx: &mut ViewContext<'_>) -> Element<LockMsg> {
    let s = &app.theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);

    let mut root = box_()
        .id(NodeKey::named("lock"))
        .size(width, height)
        // Opaque whatever happens: nothing behind may show.
        .bg(Rgba::from_color(s.surface))
        .on_surface_key(|event| KeyPress::from_event(event).map(LockMsg::Key));
    root = app.backdrop.under(root, s, width, height);

    let mut top = signin::heading(&app.clock, ctx.now, &app.theme, height);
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
            Rgba::from_color(s.on_surface),
        ));
    }
    let news = caption(app, ctx);
    let field = field(app, ctx);
    let card = signin::card(
        &app.theme,
        app.user.initials(),
        signin::name(&app.user.name, &app.theme),
        news,
        app.error.is_some(),
        field,
    );
    root.child(signin::column(width, height, top, card))
}
