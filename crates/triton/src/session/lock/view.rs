//! The lock screen: a stacked clock over the wallpaper, the password in one
//! pill at the middle of the screen, what the machine is doing along the top
//! right and the power button bottom left.

use triton_engine::ui::ClickHandler;

use crate::metric::bar::{CRITICAL_BATTERY, LOW_BATTERY};
use crate::metric::lock as m;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::shape::SIZE;
use triton_design::typography::{TypeStyle, Weight};
use triton_engine::{Element, NodeKey, Rgba, ViewContext, box_, icon, row, text};
use triton_kit::MaterialExt;
use triton_kit::{
    CapsHint, PasswordField, PasswordStatus, PasswordStyle, TextInputState, password_field,
    wave_avatar,
};
use triton_services::{LinkState, MediaAction, SessionAction};

use super::{LockApp, LockMsg, field_key};
use crate::keyboard::Rules;
use crate::keys::KeyPress;
use crate::session::face::{self, HAIRLINE, INK, at, rgba};
use crate::session::signin;
use crate::surfaces::bar::{battery_icon, volume_icon};
use crate::surfaces::panel::quick_settings::signal_icon;

type Part = Element<LockMsg>;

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

pub(super) fn screen(app: &LockApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);

    let ui = face::ui_presence(ctx, "lock-ui", !app.unlocked);

    let mut root = box_()
        .id(NodeKey::named("lock"))
        .size(width, height)
        // Opaque whatever happens: nothing behind may show.
        .bg(rgba(s.surface))
        .on_surface_key(|event| KeyPress::from_event(event).map(LockMsg::Key));
    if app.power_open {
        root = root.on_click(|| LockMsg::ClosePower);
    }
    let backdrop_scale = if app.unlocked && !ctx.anim.reduce_motion() {
        1.0 + 0.025 * (1.0 - ui)
    } else {
        1.0
    };
    root = app
        .backdrop
        .dimmed_scaled(root, m::DIM, width, height, backdrop_scale);
    root = face::time(root, &app.clock, ctx.now, s, height, ui);

    // The pill sits at the very middle; the face stands to its left.
    let (x, y) = face::pill_at(width, height);
    let depth_scale = if ctx.anim.reduce_motion() { 1.0 } else { 0.96 };
    let avatar = face::arrive_depth(
        wave_avatar(app.user.initials(), m::FACE, &app.theme),
        ui,
        (0.08, 0.82),
        12.0,
        depth_scale,
    );
    let field = face::arrive_depth(pill(app, ctx), ui, (0.10, 0.84), 12.0, depth_scale);
    let (says, tone, weight) = words(app);
    let line = face::arrive(
        face::line(says, tone, weight, ctx.interaction.caps_lock(), &app.theme),
        ui,
        (0.12, 0.90),
        8.0,
    );
    // Delay the status row slightly so D-Bus readings that land during startup
    // settle together in one calm fade instead of popping in one by one.
    let status_bar = face::arrive(
        row()
            .size(width - m::EDGE, m::STATUS_HEIGHT)
            .items_center()
            .justify_end()
            .child(status(app)),
        ui,
        (0.20, 1.0),
        6.0,
    );

    root = root
        .child(at(status_bar, 0.0, m::STATUS_TOP))
        .child(at(avatar, x - m::FACE_GAP - m::FACE, y))
        .child(at(field, x, y))
        .child(face::under_pill(line, width, y));
    if let Some(notes) = waiting(app) {
        let notes = face::arrive(notes, ui, (0.18, 1.0), 8.0);
        root = root.child(at(
            row().w(width).justify_center().child(notes),
            0.0,
            y + m::PILL_HEIGHT + m::NOTES,
        ));
    }
    let choices = CHOICES
        .into_iter()
        .map(|(action, which, label)| (which, label, LockMsg::Power(action)))
        .collect();
    face::power(
        root,
        &app.theme,
        face::Power {
            key: "lock-power",
            open: app.power_open,
            toggle: LockMsg::PowerMenu,
            choices,
        },
        height,
        ui,
    )
}
