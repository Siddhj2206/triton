//! The lock screen: a stacked clock over the wallpaper, the password in one
//! pill at the middle of the screen, what the machine is doing along the top
//! right and the power button bottom left.

use std::f32::consts::TAU;
use std::sync::OnceLock;

use triton_design::fonts::CLOCK_DIGITS;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::metric::bar::{CRITICAL_BATTERY, LOW_BATTERY};
use triton_design::metric::lock as m;
use triton_design::shape::SIZE;
use triton_design::swatch;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, FontSpec, NodeKey, Path, Rgba, SubtreeTransform, ViewContext, box_, col, icon,
    path, row, text,
};
use triton_kit::MaterialExt;
use triton_kit::{wave_avatar, wavy_ring};
use triton_services::{LinkState, MediaAction, SessionAction};

use super::{LockApp, LockMsg, field_key};
use crate::bar::{battery_icon, volume_icon};
use crate::keyboard::Rules;
use crate::keys::KeyPress;
use crate::panel::quick_settings::signal_icon;
use crate::signin;

/// The three tones of ink over the picture.
const INK: Rgba = Rgba::from_color(swatch::LOCK_INK);
const HAIRLINE: Rgba = Rgba::from_color(swatch::LOCK_HAIRLINE);

type Part = Element<LockMsg>;

fn rgba(color: triton_design::color::Color) -> Rgba {
    Rgba::from_color(color)
}

/// `el` with its top left corner at `x`, `y`.
fn at(el: Part, x: f32, y: f32) -> Part {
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
fn clock(app: &LockApp, ctx: &ViewContext<'_>) -> Part {
    let font = digits();
    let scale = m::DIGIT / font.em;
    let top = (m::FACE_HEIGHT - (m::DIGIT_ROW + font.height * scale)) / 2.0;
    let placed: Vec<Path> = app
        .clock
        .digits(ctx.now)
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
    let s = &app.theme.scheme;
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

/// What the line under the pill says, and in which tone and weight.
fn words(app: &LockApp) -> (String, Rgba, u16) {
    let s = &app.theme.scheme;
    if app.busy {
        let says = app.says.clone();
        return (says.unwrap_or_else(|| "Checking…".to_owned()), INK, 400);
    }
    if app.missed {
        let next = if app.waiting_finger {
            "Try again"
        } else {
            "Use your password"
        };
        return (format!("Not recognised. {next}"), rgba(s.tertiary), 600);
    }
    if let Some(error) = &app.error {
        let next = match (&app.says, app.refused_last) {
            // PAM says how long to wait after too many wrong ones.
            (Some(says), true) if app.failures >= 3 => format!("{error}. {says}"),
            (_, true) => format!("{error}. Try again"),
            _ => error.clone(),
        };
        return (next, rgba(s.error), 600);
    }
    let hint = if app.has_reader() {
        "Type your password or touch the sensor"
    } else {
        "Type your password"
    };
    (hint.to_owned(), INK, 400)
}

fn under(app: &LockApp, ctx: &ViewContext<'_>) -> Part {
    let line = row()
        .size(m::LINE_WIDTH, m::LINE_HEIGHT)
        .items_center()
        .justify_center();
    if ctx.interaction.caps_lock() {
        let s = &app.theme.scheme;
        let ink = rgba(s.on_tertiary_container);
        return line.child(
            row()
                .h(m::LINE_HEIGHT)
                .px(8.0)
                .gap(4.0)
                .items_center()
                .rounded(m::LINE_HEIGHT / 2.0)
                .smoothing(0.0)
                .bg(rgba(s.tertiary_container))
                .child(icon(Icon::KeyboardCapslock, IconStyle::Outlined, 14.0, ink))
                .child(text(
                    "Caps Lock is on".to_owned(),
                    FontSpec::ui(12.0).weight(600),
                    ink,
                )),
        );
    }
    let (says, tone, weight) = words(app);
    line.child(
        text(says, FontSpec::ui(12.0).weight(weight), tone)
            .max_w(m::LINE_WIDTH)
            .truncate(),
    )
}

/// A round thing to click, `size` across, holding `glyph`.
fn round(key: &str, size: f32, glyph: Part, msg: LockMsg, hover: Rgba) -> Part {
    box_()
        .id(NodeKey::named(key))
        .size(size, size)
        .items_center()
        .justify_center()
        .rounded(size / 2.0)
        .smoothing(0.0)
        .hover_bg(hover)
        .child(glyph)
        .on_click(move || msg.clone())
}

/// The dots, or the text itself once asked for, with the caret.
fn typed(app: &LockApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let strip = row().flex_1().h(m::LINE_HEIGHT).items_center().clip();
    let caret = || box_().size(2.0, 18.0).bg(rgba(s.primary));
    let dot = || {
        box_()
            .size(m::DOT, m::DOT)
            .rounded(m::DOT / 2.0)
            .smoothing(0.0)
            .bg(rgba(s.on_surface))
    };
    if app.busy {
        let dots = row()
            .gap(m::DOT_GAP)
            .items_center()
            .children((0..app.sent).map(|_| dot()))
            .opacity(0.6);
        return strip.child(dots);
    }
    let value = &app.input.value;
    if value.is_empty() {
        return strip.child(text(
            "Password".to_owned(),
            FontSpec::ui(14.0),
            rgba(s.on_surface_variant),
        ));
    }
    let cursor = app.input.cursor.min(value.len());
    if app.revealed {
        let font = FontSpec::ui(16.0);
        let x = ctx.text.measure_caret_x(value, cursor, &font);
        return strip
            .child(text(value.clone(), font, rgba(s.on_surface)))
            .caret(x + 1.0, 18.0, rgba(s.primary));
    }
    let before = value.get(..cursor).map_or(0, |head| head.chars().count());
    let after = value.chars().count() - before;
    strip.child(
        row()
            .gap(m::DOT_GAP)
            .items_center()
            .children((0..before).map(|_| dot()))
            .child(caret())
            .children((0..after).map(|_| dot())),
    )
}

fn pill(app: &LockApp, ctx: &mut ViewContext<'_>) -> Part {
    let theme = &app.theme;
    let s = &theme.scheme;
    let soft = rgba(s.on_surface_variant);
    let has_text = !app.input.value.is_empty();

    let (glyph, style, tone) = if app.missed {
        (Icon::Fingerprint, IconStyle::Filled, rgba(s.tertiary))
    } else if app.error.is_some() && !app.busy {
        (Icon::Error, IconStyle::Outlined, rgba(s.error))
    } else {
        let glyph = if app.has_reader() {
            Icon::Fingerprint
        } else {
            Icon::Lock
        };
        let tone = if has_text && !app.busy {
            rgba(s.primary)
        } else {
            soft
        };
        (glyph, IconStyle::Outlined, tone)
    };
    let ring = if app.missed {
        Some(s.tertiary)
    } else if app.busy {
        None
    } else if app.error.is_some() {
        Some(s.error)
    } else {
        has_text.then_some(s.primary)
    };

    let strip = typed(app, ctx);
    let eye = (has_text && !app.busy).then(|| {
        let glyph = if app.revealed {
            Icon::VisibilityOff
        } else {
            Icon::Visibility
        };
        let glyph = icon(glyph, IconStyle::Outlined, 18.0, soft);
        round("lock-eye", m::EYE, glyph, LockMsg::Reveal, theme.veil_hi())
    });
    let submit = if app.busy {
        let turn = ctx.anim.elapsed_secs() * TAU * 0.8;
        ctx.anim.request_continuous_frame();
        box_()
            .size(m::SUBMIT, m::SUBMIT)
            .items_center()
            .justify_center()
            .child(
                wavy_ring(24.0, 3.0, 0.7, theme, ctx.anim)
                    .transform(SubtreeTransform::rotation(turn % TAU)),
            )
    } else {
        let (fill, ink) = if has_text {
            (rgba(s.primary), rgba(s.on_primary))
        } else {
            (theme.veil(), rgba(s.on_surface).with_alpha(0.38))
        };
        let glyph = icon(Icon::ArrowForward, IconStyle::Outlined, 20.0, ink);
        let button = round("lock-submit", m::SUBMIT, glyph, LockMsg::Submit, fill);
        button.bg(fill)
    };

    // A child, because the glass keeps its own highlight where a border goes.
    let ring = ring.map(|tone| {
        box_()
            .absolute()
            .inset_xy(0.0, 0.0)
            .size(m::PILL, m::PILL_HEIGHT)
            .rounded(m::PILL_HEIGHT / 2.0)
            .smoothing(0.0)
            .border(2.0, rgba(tone))
    });
    let field = row()
        .id(field_key())
        .size(m::PILL, m::PILL_HEIGHT)
        .p(Edges::new(0.0, 4.0, 0.0, 14.0))
        .gap(10.0)
        .items_center()
        .material(Material::Glass, theme)
        .rounded(m::PILL_HEIGHT / 2.0)
        .smoothing(0.0)
        .shadow(ShadowToken::FLOATING)
        .focusable()
        .on_key(|event| KeyPress::from_event(event).map(LockMsg::Key))
        .child_opt(ring)
        .child(icon(glyph, style, 20.0, tone))
        .child(strip)
        .child_opt(eye)
        .child(submit);
    signin::shaken(field, app.failures, ctx)
}

/// Which applications have something waiting; never what it says.
fn waiting(app: &LockApp) -> Option<Part> {
    if app.notes.is_empty() {
        return None;
    }
    let theme = &app.theme;
    let s = &theme.scheme;
    let few = app.notes.len() <= 3;
    let mut pill = row()
        .h(m::NOTES_HEIGHT)
        .px(12.0)
        .gap(16.0)
        .items_center()
        .material(Material::Glass, theme)
        .rounded(m::NOTES_HEIGHT / 2.0)
        .smoothing(0.0);
    for (name, count) in app.notes.iter().take(3) {
        let mut one = row()
            .gap(6.0)
            .items_center()
            .child(icon(
                Icon::Notifications,
                IconStyle::Filled,
                16.0,
                rgba(s.on_surface_variant),
            ))
            .child(
                text(
                    name.clone(),
                    FontSpec::ui(13.0).weight(500),
                    rgba(s.on_surface),
                )
                .max_w(160.0)
                .truncate(),
            );
        if few {
            one = one.child(
                row()
                    .h(m::COUNT)
                    .min_w(m::COUNT)
                    .px(5.0)
                    .items_center()
                    .justify_center()
                    .rounded(m::COUNT / 2.0)
                    .smoothing(0.0)
                    .bg(theme.veil_hi())
                    .child(text(
                        count.to_string(),
                        FontSpec::ui(11.0).weight(600),
                        rgba(s.on_surface),
                    )),
            );
        }
        pill = pill.child(one);
    }
    if !few {
        pill = pill.child(text(
            format!("+{}", app.notes.len() - 3),
            FontSpec::ui(13.0).weight(500),
            rgba(s.on_surface_variant),
        ));
    }
    Some(pill)
}

fn glyph<M>(which: Icon, tone: Rgba) -> Element<M> {
    icon(which, IconStyle::Outlined, SIZE.icon_s, tone)
}

fn player(app: &LockApp) -> Option<Part> {
    let player = app.players.current(&app.system.media)?;
    let title = if player.artist.is_empty() {
        player.title.clone()
    } else {
        format!("{} · {}", player.title, player.artist)
    };
    let hover = app.theme.veil_hi();
    let button = |key: &str, which: Icon, action: MediaAction| {
        round(
            key,
            m::STATUS_BUTTON,
            glyph(which, INK),
            LockMsg::Media(player.id.clone(), action),
            hover,
        )
    };
    let which = if player.playing {
        Icon::Pause
    } else {
        Icon::PlayArrow
    };
    let dark = rgba(app.theme.scheme.surface);
    let middle = round(
        "lock-play",
        m::STATUS_BUTTON,
        icon(which, IconStyle::Filled, 16.0, dark),
        LockMsg::Media(player.id.clone(), MediaAction::PlayPause),
        INK,
    )
    .bg(INK);
    Some(
        row()
            .gap(m::STATUS_GAP / 2.0)
            .items_center()
            .child(glyph(Icon::MusicNote, INK))
            .child(
                text(title, FontSpec::ui(13.0).weight(600), INK)
                    .max_w(m::STATUS_TITLE)
                    .truncate(),
            )
            .child_opt(
                player
                    .can_previous
                    .then(|| button("lock-previous", Icon::SkipPrevious, MediaAction::Previous)),
            )
            .child(middle)
            .child_opt(
                player
                    .can_next
                    .then(|| button("lock-next", Icon::SkipNext, MediaAction::Next)),
            ),
    )
}

/// What the machine is connected to and how loud it is.
fn devices(app: &LockApp) -> Vec<Part> {
    let mut found = Vec::new();
    let network = &app.system.network;
    if network.available {
        let link = if network.wired_connected {
            Icon::Lan
        } else {
            network
                .access_points
                .iter()
                .find(|ap| ap.state == LinkState::Connected)
                .map_or(Icon::WifiOff, |ap| signal_icon(ap.strength))
        };
        found.push(glyph(link, INK));
    }
    let bluetooth = &app.system.bluetooth;
    if bluetooth.present && bluetooth.powered {
        let which = if bluetooth.connected().next().is_some() {
            Icon::BluetoothConnected
        } else {
            Icon::Bluetooth
        };
        found.push(glyph(which, INK));
    }
    let audio = &app.system.audio;
    if audio.available {
        found.push(glyph(volume_icon(audio.volume, audio.muted), INK));
    }
    found
}

fn battery(app: &LockApp) -> Option<Part> {
    let battery = app.system.power.battery.as_ref()?;
    let s = &app.theme.scheme;
    let (which, tone) = if battery.charging {
        (Icon::BatteryChargingFull, INK)
    } else if f32::from(battery.percent) <= CRITICAL_BATTERY {
        (Icon::BatteryAlert, rgba(s.error))
    } else if f32::from(battery.percent) <= LOW_BATTERY {
        (battery_icon(battery.percent), rgba(s.tertiary))
    } else {
        (battery_icon(battery.percent), INK)
    };
    Some(
        row()
            .gap(6.0)
            .items_center()
            .child(glyph(which, tone))
            .child(text(
                format!("{}%", battery.percent),
                FontSpec::ui(13.0).weight(600),
                tone,
            )),
    )
}

/// Player, devices and battery, split by hairlines, with nothing behind them.
fn status(app: &LockApp) -> Part {
    let groups: [Vec<Part>; 3] = [
        player(app).into_iter().collect(),
        devices(app),
        battery(app).into_iter().collect(),
    ];

    let mut line = row().gap(m::STATUS_GAP).items_center();
    // Which layout the password is typed in, where there is a choice.
    if app.layouts.len() > 1
        && let Some(name) = app.layouts.get(app.layout)
    {
        line = line.child(text(
            Rules::system().short(name),
            FontSpec::ui(13.0).weight(600),
            INK,
        ));
    }
    for (n, group) in groups.into_iter().filter(|g| !g.is_empty()).enumerate() {
        if n > 0 {
            line = line.child(box_().size(1.0, SIZE.icon_s).bg(HAIRLINE));
        }
        line = line.children(group);
    }
    line
}

const CHOICES: [(SessionAction, Icon, &str); 3] = [
    (SessionAction::Suspend, Icon::Bedtime, "Sleep"),
    (SessionAction::Restart, Icon::RestartAlt, "Restart"),
    (SessionAction::PowerOff, Icon::PowerSettingsNew, "Shut down"),
];

fn power_button(app: &LockApp) -> Part {
    let s = &app.theme.scheme;
    let (fill, ink, radius) = if app.power_open {
        (s.primary, s.on_primary, m::POWER_OPEN)
    } else {
        (
            s.secondary_container,
            s.on_secondary_container,
            m::POWER / 2.0,
        )
    };
    box_()
        .id(NodeKey::named("lock-power"))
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
        .on_click(|| LockMsg::PowerMenu)
}

fn power_menu(app: &LockApp) -> Part {
    let theme = &app.theme;
    let ink = rgba(theme.scheme.on_surface);
    let mut menu = col()
        .id(NodeKey::named("lock-power-menu"))
        .w(m::MENU)
        .p(Edges::all(m::MENU_PAD))
        .material(Material::Glass, theme)
        .rounded(20.0)
        .shadow(ShadowToken::FLOATING);
    for (action, which, label) in CHOICES {
        menu = menu.child(
            row()
                .id(NodeKey::named(label))
                .w_full()
                .h(m::MENU_ROW)
                .px(12.0)
                .gap(12.0)
                .items_center()
                .rounded(12.0)
                .hover_bg(theme.veil_hi())
                .child(glyph(which, ink))
                .child(text(label.to_owned(), TypeStyle::LABEL_L, ink))
                .on_click(move || LockMsg::Power(action)),
        );
    }
    menu
}

pub(super) fn screen(app: &LockApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);

    let mut root = box_()
        .id(NodeKey::named("lock"))
        .size(width, height)
        // Opaque whatever happens: nothing behind may show.
        .bg(rgba(s.surface))
        .on_surface_key(|event| KeyPress::from_event(event).map(LockMsg::Key));
    if app.power_open {
        root = root.on_click(|| LockMsg::ClosePower);
    }
    root = app.backdrop.dimmed(root, m::DIM, width, height);

    // The pill sits at the very middle; the face stands to its left.
    let x = ((width - m::PILL) / 2.0).round();
    let y = ((height - m::PILL_HEIGHT) / 2.0).round();
    let face = wave_avatar(app.user.initials(), m::FACE, &app.theme);
    let date = text(
        app.clock.format_short_date(ctx.now),
        FontSpec::ui(20.0).weight(500),
        INK,
    );
    let field = pill(app, ctx);
    let line = under(app, ctx);

    root = root
        .child(at(date, m::SIDE, m::DATE_TOP))
        .child(at(
            clock(app, ctx),
            m::SIDE,
            ((height - m::FACE_HEIGHT) / 2.0).round(),
        ))
        .child(at(
            row()
                .size(width - m::EDGE, m::STATUS_HEIGHT)
                .items_center()
                .justify_end()
                .child(status(app)),
            0.0,
            m::STATUS_TOP,
        ))
        .child(at(face, x - m::FACE_GAP - m::FACE, y))
        .child(at(field, x, y))
        .child(at(
            line,
            ((width - m::LINE_WIDTH) / 2.0).round(),
            y + m::PILL_HEIGHT + m::LINE,
        ));
    if let Some(notes) = waiting(app) {
        root = root.child(at(
            row().w(width).justify_center().child(notes),
            0.0,
            y + m::PILL_HEIGHT + m::NOTES,
        ));
    }
    let button_top = height - m::EDGE - m::POWER;
    root = root.child(at(power_button(app), m::EDGE, button_top));
    if app.power_open {
        let tall = m::MENU_ROW * CHOICES.len() as f32 + m::MENU_PAD * 2.0;
        root = root.child(at(
            power_menu(app),
            m::EDGE,
            button_top - m::MENU_GAP - tall,
        ));
    }
    root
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
