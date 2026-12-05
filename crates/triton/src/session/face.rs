//! What the lock and login screens look like alike: the date and the stacked
//! clock down the left over the dimmed wallpaper, the password in a pill at
//! the middle, and the power button bottom left.

use std::sync::OnceLock;
use std::time::Instant;

use crate::metric::lock as m;
use triton_design::color::{Color, Scheme};
use triton_design::fonts::CLOCK_DIGITS;
use triton_design::icon::{Icon, IconStyle};
use triton_design::motion::{Easing, Motion};
use triton_design::swatch;
use triton_design::typography::{TypeStyle, Weight};
use triton_engine::ui::ClickHandler;
use triton_engine::{
    Element, FontSpec, NodeKey, Path, Rgba, SubtreeTransform, ViewContext, box_, icon, path, row,
    text,
};
use triton_kit::{Menu, MenuEntry, MenuItem, Theme, caps_lock_chip, menu};

use crate::clock::Clock;
use crate::presence;
use crate::surfaces::panel::power;

/// Linear arrival clock (`0.0..=1.0`) matching the power menu's choreography.
pub(crate) fn enter_clock(ctx: &mut ViewContext<'_>, key: &'static str) -> f32 {
    presence::surface_with(ctx, key, true, power::PARTS_IN, Motion::EXIT.into()).clamp(0.0, 1.0)
}

/// Smooth reveal progress (`0.0..=1.0`) fading out the initial dark scrim veil
/// so the handoff from the shell's pre-lock veil never hard-cuts.
pub(crate) fn reveal_veil(ctx: &mut ViewContext<'_>, key: &'static str) -> f32 {
    presence::surface_with(ctx, key, true, power::DIM_IN, Motion::EXIT.into()).clamp(0.0, 1.0)
}

/// Overlay that eases out the initial dark scrim from `power::scrim()` down to
/// `0.0` as `reveal` progresses `0.0..=1.0`.
pub(crate) fn veil<M>(root: Element<M>, reveal: f32, width: f32, height: f32) -> Element<M> {
    let alpha = power::scrim().a * (1.0 - reveal).clamp(0.0, 1.0);
    if alpha <= 0.001 {
        return root;
    }
    root.child(at(
        box_()
            .size(width, height)
            .bg(power::scrim().with_alpha(alpha)),
        0.0,
        0.0,
    ))
}

/// One part's entrance: from `offset` px and `scale`, over its own slice
/// (`from..to`) of the arrival `clock`, matching the power menu.
pub(crate) fn arrive<M>(
    part: Element<M>,
    clock: f32,
    (from, to): (f32, f32),
    offset: f32,
    scale: f32,
) -> Element<M> {
    let t = ((clock - from) / (to - from)).clamp(0.0, 1.0);
    let eased = Easing::OUT_STRONG.eval(t);
    if eased >= 1.0 {
        return part;
    }
    part.transform(
        SubtreeTransform::scaling(scale + (1.0 - scale) * eased)
            .translated(0.0, offset * (1.0 - eased))
            .with_opacity(eased),
    )
}

/// The ink over the picture.
pub(crate) const INK: Rgba = Rgba::from_color(swatch::LOCK_INK);
pub(crate) const HAIRLINE: Rgba = Rgba::from_color(swatch::LOCK_HAIRLINE);

pub(crate) fn rgba(color: Color) -> Rgba {
    Rgba::from_color(color)
}

/// `el` with its top left corner at `x`, `y`.
pub(crate) fn at<M>(el: Element<M>, x: f32, y: f32) -> Element<M> {
    el.absolute().inset_xy(x, y)
}

/// The ten digits as outlines, each with its advance, in font units.
struct Digits {
    em: f32,
    height: f32,
    glyphs: Vec<(f32, Path)>,
}

fn digits() -> &'static Digits {
    static DIGITS: OnceLock<Digits> = OnceLock::new();
    DIGITS.get_or_init(|| {
        let mut digits = Digits {
            em: 1.0,
            height: 0.0,
            glyphs: Vec::new(),
        };
        for line in CLOCK_DIGITS.lines().filter(|line| !line.starts_with('#')) {
            let mut words = line.splitn(3, ' ');
            let (Some(first), Some(second)) = (words.next(), words.next()) else {
                continue;
            };
            let number = |word: &str| word.parse().unwrap_or(0.0);
            match (first, words.next()) {
                ("em", _) => digits.em = number(second),
                ("height", _) => digits.height = number(second),
                (_, Some(outline)) => digits.glyphs.push((number(second), Path::svg(outline))),
                _ => {}
            }
        }
        digits
    })
}

/// Hours over minutes, in a checkerboard of two tones. Each digit cuts a gap
/// out of the ones before it, so the overlaps stay readable.
fn clock<M>(clock: &Clock, now: Instant, s: &Scheme) -> Element<M> {
    let font = digits();
    let scale = m::DIGIT / font.em;
    let top = (m::FACE_HEIGHT - (m::DIGIT_ROW + font.height * scale)) / 2.0;
    let placed: Vec<Path> = clock
        .digits(now)
        .iter()
        .enumerate()
        .filter_map(|(place, &digit)| {
            let (advance, outline) = font.glyphs.get(usize::from(digit))?;
            let centre = if place % 2 == 0 {
                m::DIGIT_COLUMN
            } else {
                m::FACE_WIDTH - m::DIGIT_COLUMN
            };
            let row = if place < 2 { 0.0 } else { m::DIGIT_ROW };
            Some(
                outline
                    .scaled(scale, scale)
                    .translated(centre - advance * scale / 2.0, top + row),
            )
        })
        .collect();
    let mut face = box_().size(m::FACE_WIDTH, m::FACE_HEIGHT);
    for (place, outline) in placed.iter().enumerate() {
        let tone = if matches!(place, 0 | 3) {
            s.primary_container
        } else {
            s.primary
        };
        let mut glyph = path(outline.clone())
            .view_box(m::FACE_WIDTH, m::FACE_HEIGHT)
            .size(m::FACE_WIDTH, m::FACE_HEIGHT)
            .fill(rgba(tone));
        let later = placed
            .iter()
            .skip(place + 1)
            .fold(Path::new(), Path::append);
        if !later.is_empty() {
            glyph = glyph.cut(later, m::DIGIT_CUT);
        }
        face = face.child(at(glyph, 0.0, 0.0));
    }
    face
}

/// The date at the top left and the clock down the left of a screen
/// `height` tall.
pub(crate) fn time<M: 'static>(
    root: Element<M>,
    time: &Clock,
    now: Instant,
    s: &Scheme,
    height: f32,
    enter: f32,
) -> Element<M> {
    let date = text(
        time.format_short_date(now),
        FontSpec::ui(m::DATE).weight(Weight::Medium),
        INK,
    );
    let date = arrive(date, enter, (0.05, 0.7), -16.0, 1.0);
    let face = arrive(clock(time, now, s), enter, (0.08, 0.75), -20.0, 0.96);
    root.child(at(date, m::SIDE, m::DATE_TOP)).child(at(
        face,
        m::SIDE,
        ((height - m::FACE_HEIGHT) / 2.0).round(),
    ))
}

/// Where the pill's top left corner goes on a screen `width` by `height`.
pub(crate) fn pill_at(width: f32, height: f32) -> (f32, f32) {
    (
        ((width - m::PILL) / 2.0).round(),
        ((height - m::PILL_HEIGHT) / 2.0).round(),
    )
}

/// The line under the pill: `says`, in `tone` and `weight`, or the Caps Lock
/// warning while it is on.
pub(crate) fn line<M: 'static>(
    says: String,
    tone: Rgba,
    weight: Weight,
    caps_lock: bool,
    theme: &Theme,
) -> Element<M> {
    let line = row()
        .size(m::LINE_WIDTH, m::LINE_HEIGHT)
        .items_center()
        .justify_center();
    if caps_lock {
        return line.child(caps_lock_chip(NodeKey::named("signin-caps"), theme));
    }
    line.child(
        text(says, FontSpec::from(TypeStyle::BODY_S).weight(weight), tone)
            .max_w(m::LINE_WIDTH)
            .truncate(),
    )
}

/// `line` centred under the pill whose top left corner is `x`, `y`.
pub(crate) fn under_pill<M>(line: Element<M>, width: f32, y: f32) -> Element<M> {
    at(
        line,
        ((width - m::LINE_WIDTH) / 2.0).round(),
        y + m::PILL_HEIGHT + m::LINE,
    )
}

/// The round power button, squarer while its menu is `open`.
pub(crate) fn power_button<M: Clone + 'static>(
    theme: &Theme,
    key: &str,
    open: bool,
    msg: M,
) -> Element<M> {
    let s = &theme.scheme;
    let (fill, ink, radius) = if open {
        (s.primary, s.on_primary, m::POWER_OPEN)
    } else {
        (
            s.secondary_container,
            s.on_secondary_container,
            m::POWER / 2.0,
        )
    };
    box_()
        .id(NodeKey::named(key))
        .size(m::POWER, m::POWER)
        .items_center()
        .justify_center()
        .rounded(radius)
        .smoothing(0.0)
        .bg(rgba(fill))
        .child(icon(
            Icon::PowerSettingsNew,
            IconStyle::Outlined,
            20.0,
            rgba(ink),
        ))
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(move || msg.clone())
}

/// Configuration for the bottom-left power button and its popup menu.
pub(crate) struct Power<'a, M> {
    pub key: &'a str,
    pub open: bool,
    pub toggle: M,
    pub choices: Vec<(Icon, &'a str, M)>,
}

/// The power button bottom left of a screen `height` tall, with `choices`
/// standing on it while `open`.
pub(crate) fn power<M: Clone + 'static>(
    root: Element<M>,
    theme: &Theme,
    menu_cfg: Power<'_, M>,
    height: f32,
    enter: f32,
) -> Element<M> {
    let Power {
        key,
        open,
        toggle,
        choices,
    } = menu_cfg;
    let top = height - m::EDGE - m::POWER;
    let button = arrive(
        power_button(theme, key, open, toggle),
        enter,
        (0.22, 0.94),
        12.0,
        0.94,
    );
    let root = root.child(at(button, m::EDGE, top));
    if !open {
        return root;
    }
    let entries = choices
        .into_iter()
        .map(|(which, label, msg)| {
            MenuEntry::Item(MenuItem {
                key: NodeKey::named(label),
                icon: Some(which),
                label: label.to_owned(),
                on_click: Some(ClickHandler::new(move || msg.clone())),
                ..MenuItem::default()
            })
        })
        .collect();
    let list = menu(
        theme,
        Menu {
            key: NodeKey::named(&format!("{key}-menu")),
            width: m::MENU,
            entries,
            open_submenu: None,
        },
    );
    // Standing on the button, however tall it is.
    root.child(at(
        triton_engine::col()
            .h(top - m::MENU_GAP)
            .justify_end()
            .child(list),
        m::EDGE,
        0.0,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_ten_digits_have_an_outline() {
        let digits = digits();
        assert_eq!(digits.glyphs.len(), 10);
        assert!(
            digits
                .glyphs
                .iter()
                .all(|(advance, outline)| { *advance > 0.0 && !outline.is_empty() })
        );
        assert!(digits.height > 0.0 && digits.em > digits.height);
    }
}
