//! The window's frame: the sidebar, and the page or search results beside it.

use super::{Page, SettingsMsg, State, page, search, search_key};
use crate::keys::KeyPress;
use crate::metric;
use crate::metric::settings as m;
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::SIZE;
use triton_engine::ui::ClickHandler;
use triton_engine::{Edges, Element, InputEvent, Key, NodeKey, ViewContext, col, icon, row};
use triton_kit::{
    ButtonSize, ButtonTone, IconButton, NavItem, ScrollAreaOptions, ScrollExtent, SearchField,
    SectionStyle, WindowSidebar, empty_state, icon_button, list_group, list_row, list_row_text,
    nav_item, page_heading, scroll_area, search_field, section_header, window_sidebar,
};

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
        .bg(theme.scheme.surface)
        .on_surface_key(move |event: &InputEvent| {
            let press = KeyPress::from_event(event)?;
            Some(ShellMessage::Settings(SettingsMsg::Key(press, narrow)))
        });
    let browsing = narrow && settings.browsing;
    if !narrow || browsing {
        let side = if narrow { width } else { m::SIDEBAR };
        root = root.child(sidebar(settings, narrow, side, state, ctx));
    }
    if !browsing {
        let pane = if narrow { width } else { width - m::SIDEBAR };
        root = root.child(pane_view(settings, narrow, pane, height, state, ctx));
    }
    if let Some(overlay) = page::modal(settings, state, width, height, ctx) {
        root = root.child(overlay);
    }
    root
}

fn sidebar(
    settings: &State,
    narrow: bool,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let field = search_field(
        theme,
        ctx.interaction,
        &settings.query,
        SearchField {
            key: search_key(),
            placeholder: "Search settings".to_owned(),
            keycap_hint: None,
            on_clear: None,
            on_event: None,
        },
    );

    let mut items = Vec::new();
    let mut group = "";
    for page in Page::ALL {
        if page.group() != group {
            let first = group.is_empty();
            group = page.group();
            // In line with the items' glyphs; the heading's own line spaces
            // it from the group above.
            items.push(
                row()
                    .p(Edges::new(
                        if first { 0.0 } else { metric::section::PAD },
                        m::ROW_PAD - metric::section::PAD,
                        0.0,
                        m::ROW_PAD - metric::section::PAD,
                    ))
                    .child(section_header(group, SectionStyle::List, theme)),
            );
        }
        let selected = !narrow && !settings.searching() && settings.page == page;
        items.push(nav_item(
            theme,
            NavItem {
                key: nav_key(page),
                icon: page.icon(),
                label: page.title().to_owned(),
                selected,
                on_click: Some(ClickHandler::new(move || {
                    ShellMessage::Settings(SettingsMsg::Show(page))
                })),
                ..NavItem::default()
            },
        ));
    }
    window_sidebar(
        theme,
        ctx.interaction,
        ctx.anim,
        WindowSidebar {
            key: NodeKey::named("settings-nav"),
            width,
            head: Some(field),
            items,
            ..WindowSidebar::default()
        },
    )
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
            ctx.widgets(),
            IconButton {
                key: NodeKey::named("settings-back"),
                icon: Icon::ArrowBack,
                toggled: false,
                tone: ButtonTone::Veil,
                size: ButtonSize::M,
                disabled: false,
                on_click: Some(ClickHandler::new(|| {
                    ShellMessage::Settings(SettingsMsg::Browse)
                })),
            },
        )));
    }

    let key = if settings.searching() {
        column = column.child(results(settings, state));
        "settings-results".to_owned()
    } else {
        let page = settings.page;
        let heading = page::subpage_header(settings, state, ctx).unwrap_or_else(|| {
            page_heading(page.title(), None, theme).p(Edges::new(0.0, m::ROW_PAD, 2.0, m::ROW_PAD))
        });
        column = column
            .child(heading)
            .children(page::body(settings, state, width, ctx));
        format!(
            "settings-page-{}{}",
            page.name(),
            page::scroll_suffix(settings)
        )
    };

    // Each page keeps its own place.
    scroll_area(
        triton_kit::ScrollArea {
            key: NodeKey::named(&key),
            extent: ScrollExtent::Fixed(height),
            options: ScrollAreaOptions {
                padding: Edges::all(m::PAD),
                ..ScrollAreaOptions::default()
            },
        },
        theme,
        ctx.widgets(),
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
            Some("Try a different search"),
            theme,
        );
    }
    let rows = found.into_iter().map(|hit| {
        let page = hit.page;
        list_row(
            triton_kit::ListRow {
                key: Some(NodeKey::named(&format!("settings-hit-{}", hit.title))),
                selected: false,
                on_click: Some(ClickHandler::new(move || {
                    ShellMessage::Settings(SettingsMsg::Show(page))
                })),
                below: None,
            },
            theme,
            [
                icon(
                    page.icon(),
                    IconStyle::Outlined,
                    SIZE.icon_m,
                    theme.scheme.on_surface_variant,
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
