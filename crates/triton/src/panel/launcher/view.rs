//! Launcher layout: search field, scope chips, results and key hints.

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::launcher as m;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Element, ImageStyle, NodeKey, Rgba, Theme, ViewContext, box_, col, icon, image, row, text,
};
use triton_kit::{
    Chip, ChipKind, KeycapStyle, ListFill, SearchField, SearchMode, chip, empty_state, hint_bar,
    keycap, list_group, list_row, list_row_text, panel, search_field,
};

use super::results::{self, Entry, EntryIcon, Mode, Target};
use super::{LauncherMsg, Scope, State, search_key};
use crate::keys::KeyPress;
use crate::panel::{Card, Placement};
use crate::pictures::PictureKey;
use crate::shell::ShellMessage;
use crate::state::ShellState;

fn message(message: LauncherMsg) -> impl Fn() -> ShellMessage + 'static {
    move || ShellMessage::Launcher(message.clone())
}

/// Whether the first result gets the large card.
fn has_top_hit(view: &State) -> bool {
    !results::mode(&view.query.value, view.scope).1.is_empty()
}

fn rows_that_fit(view: &State) -> usize {
    let taken = if has_top_hit(view) {
        m::TOP_HIT + m::GAP
    } else {
        0.0
    };
    ((m::BODY - taken) / (SIZE.list_row_min + triton_design::metric::list::GROUP_GAP)) as usize
}

/// The entries on screen, with their result index: the top hit, then the
/// window of the list that holds the selection.
pub(super) fn visible<'a>(
    view: &State,
    entries: &'a [Entry],
) -> impl Iterator<Item = (usize, &'a Entry)> {
    let head = usize::from(has_top_hit(view));
    let fit = rows_that_fit(view);
    // The list follows the selection, which stays on its last row going down.
    let first = head + view.selected.saturating_sub(head + fit - 1);
    entries
        .iter()
        .enumerate()
        .take(head)
        .chain(entries.iter().enumerate().skip(first).take(fit))
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let theme = &state.theme;
    let (mode, _) = results::mode(&view.query.value, view.scope);
    // A prefix overrides the scope, so the chips give their room to results.
    let prefixed = view.query.value.trim_start().starts_with(['>', '=']);
    let width = if prefixed { m::WIDTH_NARROW } else { m::WIDTH };
    let entries = results::results(&view.query.value, view.scope, state);
    let element = panel(Material::Thick, RADII.xl, theme)
        .id(NodeKey::named("launcher-panel"))
        .w(width)
        .p(triton_engine::Edges::all(m::PAD))
        .gap(m::GAP * 2.0)
        .child(header(view, mode, state, ctx))
        .child(
            // A fixed height, so the field never moves while typing.
            col()
                .h(m::SCOPES + m::BODY)
                .gap(m::GAP * 2.0)
                .child_opt((!prefixed).then(|| scopes(view, theme)))
                .child(body(view, &entries, width - 2.0 * m::PAD, state)),
        )
        .child(footer(theme));
    Card {
        element,
        placement: Placement::Center,
        // Every key is the launcher's, `Esc` included.
        on_key: Box::new(|press: &KeyPress| {
            Some(ShellMessage::Launcher(LauncherMsg::Key(press.clone())))
        }),
    }
}

fn header(
    view: &State,
    mode: Mode,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (search_mode, placeholder) = match mode {
        Mode::Search => (SearchMode::Search, "Search apps and windows"),
        Mode::Command => (SearchMode::Command, "Run a command"),
        Mode::Math => (SearchMode::Math, "Calculate"),
    };
    search_field(
        &view.query,
        SearchField {
            key: search_key(),
            placeholder: placeholder.to_owned(),
            mode: search_mode,
            keycap_hint: None,
            on_clear: Some(Box::new(message(LauncherMsg::Clear))),
            on_event: None,
        },
        &state.theme,
        ctx.interaction,
        ctx.text,
    )
}

fn scopes(view: &State, theme: &Theme) -> Element<ShellMessage> {
    row().gap(m::GAP * 2.0).children(Scope::ALL.map(|scope| {
        chip(
            theme,
            Chip {
                key: NodeKey::named(&format!("launcher-scope-{}", scope.label())),
                label: scope.label().to_owned(),
                kind: ChipKind::Filter,
                selected: view.scope == scope,
                on_click: Some(Box::new(message(LauncherMsg::Scope(scope)))),
                ..Chip::default()
            },
        )
    }))
}

fn body(view: &State, entries: &[Entry], width: f32, state: &ShellState) -> Element<ShellMessage> {
    let body = col().flex_1().w(width).gap(m::GAP).clip();
    if entries.is_empty() {
        let (title, hint) = match results::mode(&view.query.value, view.scope).0 {
            Mode::Math => ("Type an expression", "Such as 3 * (4 + 1)"),
            _ => ("No results", "Try another word, or > to run a command"),
        };
        return body.child(empty_state(
            Some(Icon::Search),
            title,
            Some(hint),
            &state.theme,
        ));
    }
    let selected = view.selected.min(entries.len() - 1);
    let top = has_top_hit(view);
    let mut shown = visible(view, entries).peekable();
    let mut body = body;
    if top && let Some((index, entry)) = shown.next() {
        body = body.child(top_hit(index, entry, index == selected, width, state));
    }
    if shown.peek().is_some() {
        let rows = shown.map(|(index, entry)| result_row(index, entry, index == selected, state));
        body = body.child(list_group(ListFill::Veil, &state.theme, rows));
    }
    body
}

/// The icon of an entry at `size`, with a lettered stand-in for apps without
/// one.
fn entry_icon(entry: &Entry, size: f32, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let tile = || {
        box_()
            .size(size, size)
            .flex_shrink(0.0)
            .items_center()
            .justify_center()
            .rounded(size * 0.3)
            .bg(theme.veil_hi())
    };
    let glyph = |g| {
        tile().child(icon(
            g,
            IconStyle::Outlined,
            size * 0.6,
            theme.scheme.on_surface_variant,
        ))
    };
    match &entry.icon {
        EntryIcon::Glyph(g) => glyph(*g),
        EntryIcon::App(name) => {
            let loaded = name
                .as_ref()
                .and_then(|n| state.pictures.get(&PictureKey::Icon(n.clone())));
            if let Some(id) = loaded {
                return image(id, ImageStyle::default())
                    .size(size, size)
                    .flex_shrink(0.0);
            }
            match entry.title.chars().find(|c| c.is_alphanumeric()) {
                Some(letter) => tile().child(text(
                    letter.to_uppercase().to_string(),
                    TypeStyle::LABEL_L,
                    Rgba::from_color(theme.scheme.on_surface),
                )),
                None => glyph(Icon::Apps),
            }
        }
    }
}

fn row_key(index: usize) -> NodeKey {
    NodeKey::named(&format!("launcher-result-{index}"))
}

fn top_hit(
    index: usize,
    entry: &Entry,
    selected: bool,
    width: f32,
    state: &ShellState,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let title_style = if matches!(entry.target, Target::Math(_)) {
        TypeStyle::HEADLINE_M
    } else {
        TypeStyle::TITLE_M
    };
    let (title_color, sub_color) = if selected {
        let on = Rgba::from_color(theme.scheme.on_secondary_container);
        (on, on.with_alpha(0.8))
    } else {
        (
            Rgba::from_color(theme.scheme.on_surface),
            Rgba::from_color(theme.scheme.on_surface_variant),
        )
    };
    let texts = col()
        .flex_1()
        .min_w(0.0)
        .clip()
        .child(text(entry.title.clone(), title_style, title_color))
        .child(text(entry.subtitle.clone(), TypeStyle::BODY_S, sub_color));
    let mut card = list_row(
        row_key(index),
        ListFill::Veil,
        selected,
        theme,
        Some(Box::new(message(LauncherMsg::Activate(index)))),
        [entry_icon(entry, m::TOP_ICON, state), texts],
    )
    .w(width)
    .h(m::TOP_HIT)
    .flex_shrink(0.0)
    .rounded(RADII.md);
    if selected {
        card = card.child(keycap("↵", KeycapStyle::Flat, theme));
    }
    card
}

fn result_row(
    index: usize,
    entry: &Entry,
    selected: bool,
    state: &ShellState,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    list_row(
        row_key(index),
        ListFill::Veil,
        selected,
        theme,
        Some(Box::new(message(LauncherMsg::Activate(index)))),
        [
            entry_icon(entry, m::ICON, state),
            row().flex_1().min_w(0.0).clip().child(list_row_text(
                &entry.title,
                Some(&entry.subtitle),
                selected,
                theme,
            )),
        ],
    )
}

fn footer(theme: &Theme) -> Element<ShellMessage> {
    hint_bar(
        [
            ("↑↓", "Select"),
            ("↵", "Open"),
            ("Tab", "Scope"),
            ("Esc", "Close"),
        ],
        theme,
    )
}
