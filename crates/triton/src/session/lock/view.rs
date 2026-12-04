//! The lock screen: a stacked clock over the wallpaper, the password in one
//! pill at the middle of the screen, what the machine is doing along the top
//! right and the power button bottom left.

use std::sync::OnceLock;
use triton_engine::ui::ClickHandler;

use triton_design::fonts::CLOCK_DIGITS;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::bar::{CRITICAL_BATTERY, LOW_BATTERY};
use triton_design::metric::lock as m;
use triton_design::shape::SIZE;
use triton_design::swatch;
use triton_design::typography::{TypeStyle, Weight};
use triton_engine::{
    Element, FontSpec, NodeKey, Path, Rgba, ViewContext, box_, col, icon, path, row, text,
};
use triton_kit::MaterialExt;
use triton_kit::{
    CapsHint, Menu, MenuEntry, MenuItem, PasswordField, PasswordStatus, PasswordStyle,
    TextInputState, caps_lock_chip, menu, password_field, wave_avatar,
};
use triton_services::{LinkState, MediaAction, SessionAction};

use super::{LockApp, LockMsg, field_key};
use crate::keyboard::Rules;
use crate::keys::KeyPress;
use crate::session::signin;
use crate::surfaces::bar::{battery_icon, volume_icon};
use crate::surfaces::panel::quick_settings::signal_icon;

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
fn words(app: &LockApp) -> (String, Rgba, Weight) {
    let s = &app.theme.scheme;
    if app.busy {
        let says = app.says.clone();
        return (
            says.unwrap_or_else(|| "Checking…".to_owned()),
            INK,
            Weight::Normal,
        );
    }
    if app.missed {
        let next = if app.waiting_finger {
            "Try again"
        } else {
            "Use your password"
        };
        return (
            format!("Not recognised. {next}"),
            rgba(s.tertiary),
            Weight::Semibold,
        );
    }
    if let Some(error) = &app.error {
        let next = match (&app.says, app.refused_last) {
            // PAM says how long to wait after too many wrong ones.
            (Some(says), true) if app.failures >= 3 => format!("{error}. {says}"),
            (_, true) => format!("{error}. Try again"),
            _ => error.clone(),
        };
        return (next, rgba(s.error), Weight::Semibold);
    }
    let hint = if app.has_reader() {
        "Type your password or touch the sensor"
    } else {
        "Type your password"
    };
    (hint.to_owned(), INK, Weight::Normal)
}

fn under(app: &LockApp, ctx: &ViewContext<'_>) -> Part {
    let line = row()
        .size(m::LINE_WIDTH, m::LINE_HEIGHT)
        .items_center()
        .justify_center();
    if ctx.interaction.caps_lock() {
        return line.child(caps_lock_chip(NodeKey::named("lock-caps"), &app.theme));
    }
    let (says, tone, weight) = words(app);
    line.child(
        text(says, FontSpec::from(TypeStyle::BODY_S).weight(weight), tone)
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
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(move || msg.clone())
}

/// The password in one Glass pill: what reads the finger or locks, the
/// dots, the eye and submit, which turns while PAM answers.
fn pill(app: &LockApp, ctx: &mut ViewContext<'_>) -> Part {
    let status = if app.missed {
        PasswordStatus::Unrecognised
    } else if app.error.is_some() {
        PasswordStatus::Wrong
    } else {
        PasswordStatus::Idle
    };
    let lead = if app.error.is_some() && !app.missed && !app.busy {
        Icon::Error
    } else if app.has_reader() {
        Icon::Fingerprint
    } else {
        Icon::Lock
    };
    // While PAM answers, what was sent stays, dimmed.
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
            on_toggle_reveal: Some(ClickHandler::new(|| LockMsg::Reveal)),
            on_submit: Some(ClickHandler::new(|| LockMsg::Submit)),
            on_event: Some(Box::new(|event| {
                KeyPress::from_event(event).map(LockMsg::Key)
            })),
            ..PasswordField::default()
        },
    );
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
        .px(m::NOTES_PAD)
        .gap(m::NOTES_GAP)
        .items_center()
        .material(Material::Glass, theme)
        .rounded(m::NOTES_HEIGHT / 2.0)
        .smoothing(0.0);
    for (name, count) in app.notes.iter().take(3) {
        let mut one = row()
            .gap(m::NOTE_GAP)
            .items_center()
            .child(icon(
                Icon::Notifications,
                IconStyle::Filled,
                SIZE.icon_m,
                rgba(s.on_surface_variant),
            ))
            .child(
                text(name.clone(), TypeStyle::LABEL_M, rgba(s.on_surface))
                    .max_w(m::NOTE_MAX)
                    .truncate(),
            );
        if few {
            one = one.child(
                row()
                    .h(m::COUNT)
                    .min_w(m::COUNT)
                    .px(m::COUNT_PAD)
                    .items_center()
                    .justify_center()
                    .rounded(m::COUNT / 2.0)
                    .smoothing(0.0)
                    .bg(theme.veil_hi())
                    .child(text(
                        count.to_string(),
                        TypeStyle::CAPTION,
                        rgba(s.on_surface),
                    )),
            );
        }
        pill = pill.child(one);
    }
    if !few {
        pill = pill.child(text(
            format!("+{}", app.notes.len() - 3),
            TypeStyle::LABEL_M,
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
        icon(which, IconStyle::Filled, SIZE.icon_m, dark),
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
                text(title, TypeStyle::LABEL_L, INK)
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
            .gap(m::STATUS_ITEM_GAP)
            .items_center()
            .child(glyph(which, tone))
            .child(text(
                format!("{}%", battery.percent),
                TypeStyle::LABEL_L,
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
        line = line.child(text(Rules::system().short(name), TypeStyle::LABEL_L, INK));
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
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(|| LockMsg::PowerMenu)
}

fn power_menu(app: &LockApp) -> Part {
    let entries = CHOICES
        .into_iter()
        .map(|(action, which, label)| {
            MenuEntry::Item(MenuItem {
                key: NodeKey::named(label),
                icon: Some(which),
                label: label.to_owned(),
                on_click: Some(ClickHandler::new(move || LockMsg::Power(action))),
                ..MenuItem::default()
            })
        })
        .collect();
    menu(
        &app.theme,
        Menu {
            key: NodeKey::named("lock-power-menu"),
            width: m::MENU,
            entries,
            open_submenu: None,
        },
    )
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
        FontSpec::ui(m::DATE).weight(Weight::Medium),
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
        // Standing on the button, however tall it is.
        root = root.child(at(
            col()
                .h(button_top - m::MENU_GAP)
                .justify_end()
                .child(power_menu(app)),
            m::EDGE,
            0.0,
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
