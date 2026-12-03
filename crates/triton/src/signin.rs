//! The login screen's face: the date and time over the blurred wallpaper, and
//! the card that takes the password. The lock screen shares its shake.

use std::time::{Duration, Instant};

use triton_design::material::Material;
use triton_design::metric::lock as m;
use triton_design::motion::Easing;
use triton_design::shape::RADII;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, FontSpec, Keyframes, NodeKey, Rgba, SubtreeTransform, ViewContext, col, text,
};
use triton_kit::Theme;
use triton_kit::{PASSWORD_SHAKE_AMPLITUDE, panel, wave_avatar};

use crate::clock::Clock;

/// The date over a large time, and whatever else belongs under them.
pub(crate) fn heading<M>(clock: &Clock, now: Instant, theme: &Theme, height: f32) -> Element<M> {
    let ink = Rgba::from_color(theme.scheme.on_surface);
    let size = (height * m::CLOCK_SHARE).min(m::CLOCK).round();
    col()
        .items_center()
        .child(text(
            clock.format_long_date(now),
            TypeStyle::HEADLINE_M,
            ink,
        ))
        .child(text(
            clock.format_time(now),
            FontSpec::display(size).weight(600),
            ink,
        ))
}

/// The avatar, the name (or a field for it), one line of news and the password.
pub(crate) fn card<M: 'static>(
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

pub(crate) fn name<M>(name: &str, theme: &Theme) -> Element<M> {
    text(
        name.to_owned(),
        TypeStyle::HEADLINE_M,
        Rgba::from_color(theme.scheme.on_surface),
    )
}

/// The heading at the top and the card at the bottom.
pub(crate) fn column<M>(width: f32, height: f32, top: Element<M>, card: Element<M>) -> Element<M> {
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

/// How far a password field is moved sideways now: one shake for each of
/// the `failures`, none under reduced motion.
pub(crate) fn shake(key: &str, failures: u64, ctx: &mut ViewContext<'_>) -> f32 {
    if failures == 0 {
        return 0.0;
    }
    let a = PASSWORD_SHAKE_AMPLITUDE;
    let ms = triton_design::metric::shake::MS as u64;
    let frames = Keyframes::new(Duration::from_millis(ms), 0.0_f32)
        .at(0.2, -a, Easing::OUT_STRONG)
        .at(0.45, a, Easing::OUT_STRONG)
        .at(0.7, -a * 0.5, Easing::OUT_STRONG)
        .at(1.0, 0.0, Easing::OUT_STRONG);
    ctx.anim
        .keyframes_with_trigger(NodeKey::named(key), &frames, failures)
}

/// Shake `field` once for each of the `failures`.
pub(crate) fn shaken<M>(field: Element<M>, failures: u32, ctx: &mut ViewContext<'_>) -> Element<M> {
    let x = shake("signin-shake", failures.into(), ctx);
    field.transform(SubtreeTransform {
        translate_x: x,
        ..SubtreeTransform::IDENTITY
    })
}
