//! The window's frame: the sidebar, and the page or search results beside it.

use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::settings as m;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, InputEvent, Key, NodeKey, Rgba, ViewContext, col, icon, row, text,
};
use triton_kit::{
    ButtonSize, ButtonTone, IconButton, ScrollAreaOptions, SearchField, SearchMode, empty_state,
    icon_button, list_group, list_row, list_row_text, scroll_area, search_field,
};

use super::{Page, SettingsMsg, State, pages, search, search_key};
use crate::keys::KeyPress;
use crate::shell::ShellMessage;
use crate::state::ShellState;

pub(crate) fn nav_key(page: Page) -> NodeKey {
    NodeKey::named(&format!("settings-nav-{}", page.name()))
}

pub(crate) fn view(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
    let narrow = width < m::NARROW;
    let theme = &state.theme;

    let mut root = row()
        .id(NodeKey::named("settings"))
        .w_full()
        .h_full()
        .bg(Rgba::from_color(theme.scheme.surface))
        .on_surface_key(move |event: &InputEvent| {
            let press = KeyPress::from_event(event)?;
            Some(ShellMessage::Settings(SettingsMsg::Key(press, narrow)))
        });
    let browsing = narrow && settings.browsing;
    if !narrow || browsing {
        let side = if narrow { width } else { m::SIDEBAR };
        root = root.child(sidebar(settings, narrow, side, height, state, ctx));
    }
    if !browsing {
        let pane = if narrow { width } else { width - m::SIDEBAR };
        root = root.child(pane_view(settings, narrow, pane, height, state, ctx));
    }
    root
}

fn sidebar(
    settings: &State,
    narrow: bool,
    width: f32,
    height: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let field = search_field(
        &settings.query,
        SearchField {
            key: search_key(),
            placeholder: "Search settings".to_owned(),
            mode: SearchMode::Search,
            keycap_hint: None,
            on_clear: None,
            on_event: None,
        },
        theme,
        ctx.interaction,
        ctx.text,
    );

    let mut items = Vec::new();
    let mut group = "";
    for page in Page::ALL {
        if page.group() != group {
            let first = group.is_empty();
            group = page.group();
            items.push(
                row()
                    .p(Edges::new(
                        if first { 0.0 } else { m::PAD_SIDE },
                        m::ROW_PAD,
                        m::HEADING_GAP,
                        m::ROW_PAD,
                    ))
                    .child(text(
                        group,
                        TypeStyle::LABEL_S,
                        theme.scheme.on_surface_variant,
                    )),
            );
        }
        let selected = !narrow && !settings.searching() && settings.page == page;
        items.push(nav_item(page, selected, state));
    }
    let nav = scroll_area(
        NodeKey::named("settings-nav"),
        height - 3.0 * m::PAD_SIDE - SIZE.search_field,
        ScrollAreaOptions {
            bleed: m::PAD_SIDE,
            ..ScrollAreaOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        items,
    );

    col()
        .w(width)
        .h_full()
        .flex_shrink(0.0)
        .p(Edges::all(m::PAD_SIDE))
        .gap(m::PAD_SIDE)
        .bg(Rgba::from_color(theme.scheme.surface_container_low))
        .child(field.flex_shrink(0.0))
        .child(nav)
}

fn nav_item(page: Page, selected: bool, state: &ShellState) -> Element<ShellMessage> {
    let scheme = &state.theme.scheme;
    let (fill, ink) = if selected {
        (
            Rgba::from_color(scheme.secondary_container),
            Rgba::from_color(scheme.on_secondary_container),
        )
    } else {
        (
            Rgba::from_color(scheme.surface_container_low),
            Rgba::from_color(scheme.on_surface),
        )
    };
    let style = if selected {
        IconStyle::Filled
    } else {
        IconStyle::Outlined
    };
    row()
        .id(nav_key(page))
        .h(m::NAV_HEIGHT)
        .flex_shrink(0.0)
        .px(m::ROW_PAD)
        .gap(m::ROW_GAP)
        .items_center()
        .rounded(m::NAV_HEIGHT * 0.5)
        .bg(fill)
        .hover_bg(fill.over(ink, STATE_LAYER.hover))
        .press_bg(fill.over(ink, STATE_LAYER.press))
        .on_click(move || ShellMessage::Settings(SettingsMsg::Show(page)))
        .child(icon(page.icon(), style, SIZE.icon_m, ink))
        .child(text(page.title(), TypeStyle::LABEL_L, ink))
}

fn pane_view(
    settings: &State,
    narrow: bool,
    pane: f32,
    height: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let width = (pane - 2.0 * m::PAD).min(m::CONTENT);
    let mut column = col().w(width).flex_shrink(0.0).gap(m::GAP);
    if narrow {
        column = column.child(row().child(icon_button(
            theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named("settings-back"),
                icon: Icon::ArrowBack,
                toggled: false,
                tone: ButtonTone::Veil,
                size: ButtonSize::M,
                disabled: false,
                on_click: Some(Box::new(|| ShellMessage::Settings(SettingsMsg::Browse))),
            },
        )));
    }

    let key = if settings.searching() {
        column = column.child(results(settings, state));
        "settings-results".to_owned()
    } else {
        let page = settings.page;
        let mut heading = col().child(text(
            page.title(),
            TypeStyle::HEADLINE_M,
            theme.scheme.on_surface,
        ));
        if !page.subtitle().is_empty() {
            heading = heading.child(text(
                page.subtitle(),
                TypeStyle::BODY_M,
                theme.scheme.on_surface_variant,
            ));
        }
        column = column
            .child(heading)
            .children(pages::body(settings, state, width, ctx));
        format!("settings-page-{}", page.name())
    };

    // Each page keeps its own place.
    scroll_area(
        NodeKey::named(&key),
        height,
        ScrollAreaOptions {
            padding: Edges::all(m::PAD),
            ..ScrollAreaOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        [row()
            .w_full()
            .flex_shrink(0.0)
            .justify_center()
            .child(column)],
    )
    .flex_1()
    .min_w(0.0)
}

fn results(settings: &State, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let found = search(&settings.query.value);
    if found.is_empty() {
        return empty_state(
            Some(Icon::Search),
            "No settings found",
            Some("Try another word"),
            theme,
        );
    }
    let rows = found.into_iter().map(|hit| {
        let page = hit.page;
        list_row(
            NodeKey::named(&format!("settings-hit-{}", hit.title)),
            triton_kit::ListFill::Container,
            false,
            theme,
            Some(Box::new(move || {
                ShellMessage::Settings(SettingsMsg::Show(page))
            })),
            [
                icon(
                    page.icon(),
                    IconStyle::Outlined,
                    SIZE.icon_m,
                    Rgba::from_color(theme.scheme.on_surface_variant),
                ),
                list_row_text(hit.title, Some(page.title()), false, theme),
            ],
        )
    });
    list_group(triton_kit::ListFill::Container, theme, rows)
}

/// Whether `press` closes the window.
pub(crate) fn closes(press: &KeyPress) -> bool {
    press.ctrl && matches!(press.key, Key::Char('w' | 'W' | 'q' | 'Q'))
}
