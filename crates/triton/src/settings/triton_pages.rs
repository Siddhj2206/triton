//! The Appearance, Bar and Notifications pages.

use std::time::Duration;

use triton_design::color::{Color, STATE_LAYER, Variant, luminance};
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::settings as m;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, ImageStyle, NodeKey, Rgba, ViewContext, box_, col, icon, image, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, SegmentedItem, SegmentedStyle, button, segmented, switch,
};

use super::pages::{Elements, Setting, choice, group, picker, send, time_of_day, toggle};
use super::{SettingsMsg, State, ThemeList};
use crate::notice_apps::NoticeApp;
use crate::pictures::PictureKey;
use crate::prefs::{ACCENTS, Accent, REVEAL_DELAYS, seed_color};
use crate::schedule::Schedule;
use crate::shell::{Privacy, ShellMessage};
use crate::state::{BarMode, ShellState};
use crate::themes::CURSOR_SIZES;
use triton_services::Urgency;

pub(super) fn appearance(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let theme = &state.theme;
    let dark = theme.variant == Variant::Dark;
    let modes = [
        (Variant::Dark, Icon::DarkMode, "Dark"),
        (Variant::Light, Icon::LightMode, "Light"),
    ];
    let mode = segmented(
        NodeKey::named("settings-mode"),
        SegmentedStyle::Large,
        Some(usize::from(!dark)),
        theme,
        modes
            .into_iter()
            .map(|(variant, glyph, label)| SegmentedItem {
                icon: Some(glyph),
                label: Some(label.to_owned()),
                on_click: Some(Box::new(send(SettingsMsg::Variant(variant)))),
            })
            .collect(),
    );
    let motion = toggle(
        "settings-motion",
        state.reduce_motion,
        send(SettingsMsg::ReduceMotion(!state.reduce_motion)),
        state,
        ctx,
    );
    vec![
        col()
            .gap(m::HEADING_GAP)
            .child(hero(width, state, ctx))
            .child(mode),
        schedule(state, width, ctx),
        accents(state),
        themes(settings, state, ctx),
        group(
            "Motion",
            [Setting::new("Reduce motion")
                .glyph(Icon::Animation)
                .subtitle("Use fades instead of motion")
                .control(motion)
                .build(state)],
            state,
        ),
    ]
}

fn schedule(state: &ShellState, width: f32, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let held = state.theme_schedule;
    let (from, to) = match held {
        Schedule::Times { from, to } => (from, to),
        _ => (7 * 60, 19 * 60),
    };
    let options = [
        (Schedule::Off, "Manual"),
        (Schedule::Sun, "Sunset to sunrise"),
        (Schedule::Times { from, to }, "Set times"),
    ]
    .map(|(wanted, label)| {
        let msg = SettingsMsg::Schedule(wanted);
        (label.to_owned(), wanted == held, msg)
    });
    let mut rows = vec![
        Setting::new("Schedule")
            .below(choice("settings-schedule", options, state))
            .build(state),
    ];
    if matches!(held, Schedule::Times { .. }) {
        rows.push(time_of_day(
            "settings-light-at",
            "Light mode starts",
            from,
            move |from| SettingsMsg::Schedule(Schedule::Times { from, to }),
            width,
            state,
            ctx,
        ));
        rows.push(time_of_day(
            "settings-dark-at",
            "Dark mode starts",
            to,
            move |to| SettingsMsg::Schedule(Schedule::Times { from, to }),
            width,
            state,
            ctx,
        ));
    }
    group("Dark mode", rows, state)
}

/// The cursor and icon themes.
fn themes(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (cursor, size) = &state.cursor;
    // What is in use is shown even if it is not among those found.
    let unlisted = (!state.themes.cursors.contains(cursor)).then_some(cursor);
    let cursors = unlisted
        .into_iter()
        .chain(&state.themes.cursors)
        .map(|name| {
            let msg = SettingsMsg::CursorTheme(name.clone());
            (name.clone(), name == cursor, msg)
        });
    let icons = state.themes.icons.iter().map(|name| {
        let msg = SettingsMsg::IconTheme(name.clone());
        (name.clone(), Some(name) == state.icon_theme.as_ref(), msg)
    });
    let sizes = CURSOR_SIZES.map(|s| (s.to_string(), s == *size, SettingsMsg::CursorSize(s)));
    let list = |which, title, options, ctx: &mut ViewContext<'_>| {
        let toggle = SettingsMsg::OpenList(which);
        picker(
            title,
            settings.list == Some(which),
            toggle,
            options,
            state,
            ctx,
        )
    };
    let rows = [
        list(ThemeList::Cursors, "Cursor theme", cursors.collect(), ctx),
        Setting::new("Cursor size")
            .below(choice("settings-cursor-size", sizes, state))
            .build(state),
        list(ThemeList::Icons, "Icon theme", icons.collect(), ctx),
    ];
    group("Cursor and icons", rows, state)
}

/// The wallpaper, and the way to another.
fn hero(width: f32, state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let picture = hero_key(state).and_then(|key| state.pictures.get(&key));
    let back = match picture {
        Some(id) => image(id, ImageStyle::default()),
        None => box_().bg(Rgba::from_color(theme.scheme.surface_container_high)),
    };
    let change = button(
        theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("settings-wallpaper"),
            label: "Change wallpaper".to_owned(),
            lead_icon: Some(Icon::Wallpaper),
            tone: ButtonTone::Tonal,
            size: ButtonSize::S,
            on_click: Some(Box::new(send(SettingsMsg::ChooseWallpaper))),
            ..Button::default()
        },
    );
    box_()
        .w(width)
        .h(m::HERO)
        .child(back.w(width).h(m::HERO).rounded(m::HERO_RADIUS))
        .child(
            row()
                .absolute()
                .inset_all(0.0)
                .justify_end()
                .items_end()
                .p(Edges::all(m::ROW_PAD))
                .child(change),
        )
}

/// The picture the Appearance page shows, if there is a file to show.
pub(crate) fn hero_key(state: &ShellState) -> Option<PictureKey> {
    let output = state.target_output_name().unwrap_or_default();
    state
        .wallpaper
        .path_for(output)
        .map(|path| PictureKey::Hero(path.clone()))
}

fn accents(state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let current = state.accent;
    let swatch = |accent: Accent, label: &str, color: Color, glyph: Option<Icon>| {
        let (fill, bright) = (Rgba::from_color(color), luminance(color) > 0.4);
        let selected = accent == current;
        let mark = if selected { Some(Icon::Check) } else { glyph };
        let ink = Rgba::from_color(if bright {
            triton_design::swatch::INK_ON_BRIGHT
        } else {
            triton_design::swatch::INK_ON_DARK
        });
        col()
            .id(NodeKey::named(&format!("settings-accent-{label}")))
            .flex_1()
            .py(m::HEADING_GAP)
            .gap(m::HEADING_GAP)
            .items_center()
            .rounded(m::NAV_HEIGHT * 0.5)
            .hover_bg(Rgba::from_color(theme.scheme.on_surface).with_alpha(STATE_LAYER.hover))
            .on_click(send(SettingsMsg::Accent(accent)))
            .child(
                box_()
                    .size(m::SWATCH, m::SWATCH)
                    .wave()
                    .bg(fill)
                    .items_center()
                    .justify_center()
                    .child_opt(mark.map(|g| icon(g, IconStyle::Filled, SIZE.icon_m, ink))),
            )
            .child(text(
                label.to_owned(),
                if selected {
                    TypeStyle::LABEL_L
                } else {
                    TypeStyle::BODY_S
                },
                theme.scheme.on_surface,
            ))
    };
    let mut line = row().w_full().child(swatch(
        Accent::Wallpaper,
        "Wallpaper",
        theme.scheme.primary_container,
        Some(Icon::Wallpaper),
    ));
    for (name, rgb) in ACCENTS {
        line = line.child(swatch(Accent::Seed(rgb), name, seed_color(rgb), None));
    }
    let card = col().p(Edges::all(m::ROW_PAD)).child(line);
    group("Accent", [card], state)
}

pub(super) fn bar(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let choices = [
        (
            BarMode::Autohide,
            "Auto-hide",
            "Show when the pointer reaches the top edge",
        ),
        (BarMode::Pinned, "Pinned", "Always visible"),
        (BarMode::Hidden, "Hidden", "Show with Super+B"),
    ];
    let cards = row().gap(m::ROW_GAP).children(
        choices
            .into_iter()
            .map(|(mode, title, caption)| bar_choice(mode, title, caption, state)),
    );
    let mut page = vec![group(
        "Bar",
        [col().p(Edges::all(m::ROW_PAD)).child(cards)],
        state,
    )];
    if state.bar_mode == BarMode::Autohide {
        page.push(group("", [reveal_delay(state)], state));
    }
    let hints = toggle(
        "settings-key-hints",
        state.key_hints,
        send(SettingsMsg::KeyHints(!state.key_hints)),
        state,
        ctx,
    );
    let hints = Setting::new("Show key hints")
        .subtitle("What the keys do, under the launcher, switcher and the like")
        .control(hints)
        .build(state);
    page.push(group("", [hints], state));
    page.push(bar_items(state, ctx));
    page.push(readings(state, ctx));
    page.push(qs_tiles(state, ctx));
    page.push(super::weather_page::section(&settings.weather, state, ctx));
    page.push(super::calendar_links::links(&settings.calendar, state, ctx));
    page
}

/// What the bar holds and where: each item in a corner, the centre or off,
/// and its place among its neighbours.
fn bar_items(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    use crate::bar_layout::{BarItem, Section};
    let layout = &state.bar_layout;
    let placed = Section::ALL.into_iter().flat_map(|section| {
        layout
            .section(section)
            .into_iter()
            .enumerate()
            .map(move |(at, item)| (item, Some(section), at))
    });
    let off = BarItem::ALL
        .into_iter()
        .filter(|item| layout.section_of(*item).is_none())
        .map(|item| (item, None, 0));
    let rows: Vec<(BarItem, Option<Section>, usize)> = placed.chain(off).collect();
    let items = rows.into_iter().map(|(item, section, at)| {
        let mut places: Vec<(String, bool, SettingsMsg)> = Section::ALL
            .into_iter()
            .map(|s| {
                let to = SettingsMsg::BarPlace(item, Some(s));
                (s.title().to_owned(), section == Some(s), to)
            })
            .collect();
        places.push((
            "Off".to_owned(),
            section.is_none(),
            SettingsMsg::BarPlace(item, None),
        ));
        let [a, b, c, d]: [(String, bool, SettingsMsg); 4] = places
            .try_into()
            .unwrap_or_else(|_| unreachable!("four places"));
        let picker = choice(
            &format!("settings-bar-item-{}", item.name()),
            [a, b, c, d],
            state,
        );
        let raise = (section.is_some() && at > 0).then(|| {
            triton_kit::icon_button(
                &state.theme,
                ctx.interaction,
                ctx.anim,
                triton_kit::IconButton {
                    key: NodeKey::named(&format!("settings-bar-raise-{}", item.name())),
                    icon: Icon::ExpandLess,
                    toggled: false,
                    tone: ButtonTone::Text,
                    size: ButtonSize::S,
                    disabled: false,
                    on_click: Some(Box::new(send(SettingsMsg::BarRaise(item)))),
                },
            )
        });
        let control = row()
            .gap(m::HEADING_GAP)
            .items_center()
            .child_opt(raise)
            .child(picker);
        Setting::new(item.title()).control(control).build(state)
    });
    group("Items", items, state)
}

/// Which tiles Quick Settings shows, in order, then the ones it does not.
fn qs_tiles(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    use crate::panel::quick_settings::TileId;
    let tiles = &state.qs_tiles;
    let shown = tiles.shown();
    let hidden = TileId::ALL.into_iter().filter(|t| !tiles.is_shown(*t));
    let rows: Vec<(usize, TileId, bool)> = shown
        .iter()
        .copied()
        .enumerate()
        .map(|(at, t)| (at, t, true))
        .chain(hidden.map(|t| (0, t, false)))
        .collect();
    let items = rows.into_iter().map(|(at, tile, on)| {
        let raise = (on && at > 0).then(|| {
            triton_kit::icon_button(
                &state.theme,
                ctx.interaction,
                ctx.anim,
                triton_kit::IconButton {
                    key: NodeKey::named(&format!("settings-qs-raise-{}", tile.name())),
                    icon: Icon::ExpandLess,
                    toggled: false,
                    tone: ButtonTone::Text,
                    size: ButtonSize::S,
                    disabled: false,
                    on_click: Some(Box::new(send(SettingsMsg::QsTileRaise(tile)))),
                },
            )
        });
        let flip = toggle(
            &format!("settings-qs-tile-{}", tile.name()),
            on,
            send(SettingsMsg::QsTile(tile, !on)),
            state,
            ctx,
        );
        let control = row()
            .gap(m::HEADING_GAP)
            .items_center()
            .child_opt(raise)
            .child(flip);
        Setting::new(tile.title()).control(control).build(state)
    });
    group("Quick Settings tiles", items, state)
}

/// Which of the machine's readings the bar shows, each its own pill.
fn readings(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let shown = state.bar_stats;
    type Flip = fn(&mut crate::state::BarStats) -> &mut bool;
    let rows: [(&'static str, &str, &str, bool, Flip); 6] = [
        (
            "settings-bar-stat-cpu",
            "Processor",
            "How busy it is",
            shown.cpu,
            |s| &mut s.cpu,
        ),
        (
            "settings-bar-stat-cpu-temp",
            "Processor temperature",
            "Beside how busy it is",
            shown.cpu_temp,
            |s| &mut s.cpu_temp,
        ),
        (
            "settings-bar-stat-memory",
            "Memory",
            "How much is in use",
            shown.memory,
            |s| &mut s.memory,
        ),
        (
            "settings-bar-stat-gpu",
            "Graphics",
            "How busy it is, and how warm",
            shown.gpu,
            |s| &mut s.gpu,
        ),
        (
            "settings-bar-stat-network",
            "Network",
            "Download and upload speed",
            shown.network,
            |s| &mut s.network,
        ),
        (
            "settings-bar-stat-disk",
            "Disk space",
            "How full the system drive is",
            shown.disk,
            |s| &mut s.disk,
        ),
    ];
    let items = rows.into_iter().map(|(key, title, caption, on, flip)| {
        let mut next = shown;
        *flip(&mut next) = !on;
        let control = toggle(key, on, send(SettingsMsg::BarStats(next)), state, ctx);
        Setting::new(title)
            .subtitle(caption)
            .control(control)
            .build(state)
    });
    group("System readings", items, state)
}

/// A choice that is easier to see than to name.
fn bar_choice(
    mode: BarMode,
    title: &str,
    caption: &str,
    state: &ShellState,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let selected = state.bar_mode == mode;
    let (fill, ink) = if selected {
        (scheme.secondary_container, scheme.on_secondary_container)
    } else {
        (scheme.surface_container_high, scheme.on_surface)
    };
    let (fill, ink) = (Rgba::from_color(fill), Rgba::from_color(ink));
    let primary = Rgba::from_color(scheme.primary);
    let mut screen = col()
        .h(m::OPTION_PREVIEW)
        .rounded(m::PREVIEW_RADIUS)
        .bg(Rgba::from_color(scheme.surface_container_lowest));
    screen = match mode {
        BarMode::Pinned => screen.child(box_().w_full().h(m::STRIP).bg(primary)),
        BarMode::Autohide => screen.p(Edges::all(m::HEADING_GAP)).items_center().child(
            box_()
                .w(m::ISLAND)
                .h(m::STRIP)
                .rounded(m::STRIP * 0.5)
                .bg(primary),
        ),
        BarMode::Hidden => screen,
    };
    let name = row()
        .gap(m::HEADING_GAP)
        .items_center()
        .child_opt(selected.then(|| icon(Icon::CheckCircle, IconStyle::Filled, SIZE.icon_s, ink)))
        .child(text(title.to_owned(), TypeStyle::LABEL_L, ink));
    col()
        .id(NodeKey::named(&format!("settings-bar-{title}")))
        .flex_1()
        .min_w(0.0)
        .p(Edges::all(m::ROW_PAD))
        .gap(m::HEADING_GAP)
        .rounded(m::PREVIEW_RADIUS + m::ROW_PAD * 0.5)
        .bg(fill)
        .hover_bg(fill.over(ink, STATE_LAYER.hover))
        .press_bg(fill.over(ink, STATE_LAYER.press))
        .on_click(send(SettingsMsg::BarMode(mode)))
        .child(screen)
        .child(name)
        .child(
            text(
                caption.to_owned(),
                TypeStyle::BODY_S,
                scheme.on_surface_variant,
            )
            .text_wrap(),
        )
}

fn reveal_delay(state: &ShellState) -> Element<ShellMessage> {
    let held = u64::try_from(state.reveal_delay.as_millis()).unwrap_or(u64::MAX);
    let options = REVEAL_DELAYS.map(|ms| {
        let label = if ms == 0 {
            "None".to_owned()
        } else {
            format!("{ms} ms")
        };
        let msg = SettingsMsg::RevealDelay(Duration::from_millis(ms));
        (label, ms == held, msg)
    });
    Setting::new("Reveal delay")
        .subtitle("Delay before the bar appears")
        .below(choice("settings-delay", options, state))
        .build(state)
}

pub(super) fn notifications(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let dnd = state.inbox.dnd;
    let silence = toggle(
        "settings-dnd",
        dnd,
        send(SettingsMsg::DoNotDisturb(!dnd)),
        state,
        ctx,
    );
    let quiet = Setting::new("Do not disturb")
        .glyph(Icon::NotificationsOff)
        .subtitle("Only show urgent notifications")
        .control(silence)
        .build(state);
    let lock = state.lock_notifications;
    let on_lock = toggle(
        "settings-lock-notifications",
        lock,
        send(SettingsMsg::Privacy(Privacy::LockNotifications(!lock))),
        state,
        ctx,
    );
    let on_lock = Setting::new("Lock screen notifications")
        .glyph(Icon::Lock)
        .subtitle("Show which apps have notifications")
        .control(on_lock)
        .build(state);
    let mut page = vec![group("", [quiet, on_lock], state)];

    // Applications appear here once they have sent something.
    for app in &state.notice_apps.apps {
        let mut line = |what: &str, subtitle: Option<&str>, on: bool, msg| {
            let control = switch(
                NodeKey::named(&format!("settings-notice-{what}-{}", app.name)),
                on,
                false,
                &state.theme,
                ctx.interaction,
                ctx.anim,
                send(msg),
            );
            let row = Setting::new(what).control(control);
            match subtitle {
                Some(s) => row.subtitle(s),
                None => row,
            }
            .build(state)
        };
        let with = |change: fn(&mut NoticeApp)| {
            let mut next = app.clone();
            change(&mut next);
            SettingsMsg::NoticeApp(next)
        };
        let mut rows = vec![line(
            "Notifications",
            None,
            app.enabled,
            with(|a| a.enabled = !a.enabled),
        )];
        if app.enabled {
            rows.push(line(
                "Banners",
                None,
                app.banners,
                with(|a| a.banners = !a.banners),
            ));
            rows.push(line(
                "Keep in the list",
                Some("Off, each goes once its banner has"),
                app.history,
                with(|a| a.history = !a.history),
            ));
            let urgencies = [
                ("As sent", None),
                ("Low", Some(Urgency::Low)),
                ("Normal", Some(Urgency::Normal)),
                ("Urgent", Some(Urgency::Critical)),
            ]
            .map(|(label, urgency)| {
                let mut next = app.clone();
                next.urgency = urgency;
                let msg = SettingsMsg::NoticeApp(next);
                (label.to_owned(), app.urgency == urgency, msg)
            });
            rows.push(
                Setting::new("Urgency")
                    .subtitle("Urgent ones come through do not disturb and stay up")
                    .below(choice(
                        &format!("settings-notice-urgency-{}", app.name),
                        urgencies,
                        state,
                    ))
                    .build(state),
            );
        }
        page.push(group(&app.name, rows, state));
    }
    page
}
