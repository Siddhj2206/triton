//! The Appearance page.

use crate::pictures::PictureKey;
use crate::prefs::{ACCENTS, Accent, seed_color};
use crate::schedule::Schedule;
use crate::settings::blocks::{Elements, Setting, choice, group, picker, send, time_of_day};
use crate::settings::{OpenList, SettingsMsg, State, ThemeList};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_design::color::{Color, Variant, luminance};
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::settings as m;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{
    Edges, Element, ImageStyle, NodeKey, Rgba, ViewContext, box_, col, icon, image, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, SegmentedItem, SegmentedStyle, StateLayerExt, button, segmented,
};

pub(super) fn body(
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
                on_click: Some(ClickHandler::new(send(SettingsMsg::Variant(variant)))),
            })
            .collect(),
    );
    vec![
        col()
            .gap(m::HEADING_GAP)
            .child(hero(width, state, ctx))
            .child(mode),
        schedule(state, width, ctx),
        accents(state),
        themes(settings, state, ctx),
    ]
}

fn schedule(state: &ShellState, width: f32, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let held = state.prefs.theme_schedule;
    let (from, to) = match held {
        Schedule::Times { from, to } => (from, to),
        _ => (7 * 60, 19 * 60),
    };
    // In night light's order: the schedules, then none.
    let options = [
        (Schedule::Sun, "Sunset to sunrise"),
        (Schedule::Times { from, to }, "Set times"),
        (Schedule::Off, "Manual"),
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
    let (cursor, _) = &state.cursor;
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
    let list = |which, title, options, ctx: &mut ViewContext<'_>| {
        let toggle = SettingsMsg::Toggle(OpenList::Theme(which));
        picker(
            title,
            settings.list == Some(OpenList::Theme(which)),
            toggle,
            options,
            state,
            ctx,
        )
    };
    let rows = [
        list(ThemeList::Cursors, "Cursor theme", cursors.collect(), ctx),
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
            on_click: Some(ClickHandler::new(send(SettingsMsg::ChooseWallpaper))),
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
    let current = state.prefs.accent;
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
            .state_layers(Rgba::TRANSPARENT, Rgba::from_color(theme.scheme.on_surface))
            .press_scale(triton_design::motion::PRESS_SCALE)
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
