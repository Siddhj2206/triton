//! Clipboard history layout, after `Clipboard.dc.html`: search, filters and the
//! list on the left, the selection in full on the right.

use std::time::SystemTime;

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::{self, clipboard as m, picker};
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, ImageStyle, NodeKey, Rgba, Theme, ViewContext, box_, col, icon, image, row,
    text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, DividerStyle, IconButton, Orientation,
    PickerRow, SearchField, SearchMode, button, chip, disc, divider, icon_button, key_hint, panel,
    picker_inks, picker_row, search_field, wavy_ring,
};
use triton_services::{ClipContent, ClipEntry, SECRET_TTL};

use super::entry::{self, Kind, kind};
use super::{ClipFilter, ClipMsg, State, matches, search_key, selection};
use crate::keys::KeyPress;
use crate::panel::{Card, Placement};
use crate::pictures::PictureKey;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// Characters of a text laid out in the preview.
const PREVIEW: usize = 1200;
/// Height under the header, above the hints.
const BODY: f32 = m::HEIGHT - m::FOOTER - 1.0;
/// Height of the list under the search field and chips.
const LIST: f32 = BODY - 2.0 * m::PAD - m::SEARCH - m::CHIPS - 2.0 * m::GAP;
const PREVIEW_WIDTH: f32 = m::WIDTH - m::LIST - 3.0 * m::PAD;

fn send(message: ClipMsg) -> Box<dyn Fn() -> ShellMessage> {
    Box::new(move || ShellMessage::Clipboard(message.clone()))
}

fn section(entry: &ClipEntry) -> &'static str {
    if entry.pinned { "PINNED" } else { "RECENT" }
}

fn item_height(found: &[&ClipEntry], at: usize, first: usize) -> f32 {
    let opens = at == first || section(found[at - 1]) != section(found[at]);
    picker::ROW + if opens { m::SECTION } else { 0.0 }
}

/// The part of the list that holds the selection whole.
fn visible(found: &[&ClipEntry], selected: usize) -> std::ops::Range<usize> {
    let mut first = 0;
    while first < selected
        && (first..=selected)
            .map(|at| item_height(found, at, first))
            .sum::<f32>()
            > LIST
    {
        first += 1;
    }
    let mut used = 0.0;
    let count = (first..found.len())
        // A row cut off by the edge shows there is more.
        .take_while(|&at| {
            let fits = used < LIST;
            used += item_height(found, at, first);
            fits
        })
        .count();
    first..first + count
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let theme = &state.theme;
    let found = matches(view, state);
    let selected = selection(view, &found);
    let current = found.get(selected).copied();
    let right = match current {
        _ if view.confirming => confirm(state, ctx),
        Some(entry) => preview(entry, state, ctx),
        None => empty(state),
    };
    let body = row()
        .h(BODY)
        .w_full()
        .flex_shrink(0.0)
        .p(Edges::all(m::PAD))
        .gap(m::PAD)
        .child(
            col()
                .w(m::LIST)
                .h_full()
                .flex_shrink(0.0)
                .gap(m::GAP)
                .child(search(view, state, ctx))
                .child(filters(view, theme))
                .child(list(&found, selected, state, ctx)),
        )
        .child(right);
    let element = panel(Material::Thick, RADII.lg, theme)
        .id(NodeKey::named("clipboard-panel"))
        .w(m::WIDTH)
        .h(m::HEIGHT)
        .clip()
        .child(body)
        .child(divider(Orientation::Horizontal, DividerStyle::OnGlass, theme).flex_shrink(0.0))
        .child(footer(view, theme));
    Card {
        element,
        placement: Placement::Center,
        backdrop: ShellMessage::DismissPanel,
        // Every key is the picker's, `Esc` included.
        on_key: Box::new(|press: &KeyPress| {
            Some(ShellMessage::Clipboard(ClipMsg::Key(press.clone())))
        }),
    }
}

/// The search field, and beside it the way to clear the history.
fn search(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let clear = icon_button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named("clipboard-clear"),
            icon: Icon::DeleteSweep,
            toggled: false,
            tone: ButtonTone::Veil,
            size: ButtonSize::M,
            disabled: state.system.clipboard.as_ref().is_none_or(Vec::is_empty),
            on_click: Some(send(ClipMsg::AskClear)),
        },
    );
    let field = search_field(
        &view.query,
        SearchField {
            key: search_key(),
            placeholder: "Search clipboard".to_owned(),
            mode: SearchMode::Search,
            keycap_hint: None,
            on_clear: None,
            on_event: None,
        },
        &state.theme,
        ctx.interaction,
        ctx.text,
    );
    row()
        .w_full()
        .flex_shrink(0.0)
        .gap(m::CHIP_GAP)
        .items_center()
        .child(box_().flex_1().min_w(0.0).child(field))
        .child(clear)
}

fn filters(view: &State, theme: &Theme) -> Element<ShellMessage> {
    let chips = ClipFilter::ALL.map(|filter| {
        chip(
            theme,
            Chip {
                key: NodeKey::named(&format!("clipboard-filter-{}", filter.label())),
                label: filter.label().to_owned(),
                kind: ChipKind::Tag,
                selected: view.filter == filter,
                on_click: Some(send(ClipMsg::Filter(filter))),
                ..Chip::default()
            },
        )
    });
    row()
        .h(m::CHIPS)
        .w_full()
        .flex_shrink(0.0)
        .gap(m::CHIP_GAP)
        .items_center()
        .children(chips)
}

fn list(
    found: &[&ClipEntry],
    selected: usize,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let shown = visible(found, selected);
    let first = shown.start;
    let mut items: Vec<Element<ShellMessage>> = Vec::new();
    for at in shown {
        if at == first || section(found[at - 1]) != section(found[at]) {
            items.push(
                row()
                    .h(m::SECTION)
                    .flex_shrink(0.0)
                    .px(picker::PAD)
                    .items_center()
                    .child(text(
                        section(found[at]),
                        TypeStyle::LABEL_S,
                        Rgba::from_color(theme.scheme.on_surface_variant),
                    )),
            );
        }
        items.push(entry_row(found[at], at, at == selected, state, ctx));
    }
    col().h(LIST).w_full().clip().children(items)
}

fn entry_row(
    clip: &ClipEntry,
    at: usize,
    selected: bool,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let now = SystemTime::now();
    let (ink, sub) = picker_inks(selected, theme);
    let kind = kind(clip);
    let leading = disc(
        picker::DISC,
        icon(
            entry::glyph(kind),
            IconStyle::Outlined,
            picker::DISC * 0.5,
            ink,
        ),
        theme,
    );
    let trailing = if kind == Kind::Secret {
        Some(countdown(clip, ink, state, ctx))
    } else {
        clip.pinned
            .then(|| icon(Icon::PushPin, IconStyle::Filled, SIZE.icon_s, ink))
    };
    picker_row(
        PickerRow {
            key: NodeKey::named(&format!("clipboard-entry-{}", clip.id)),
            leading,
            title: entry::title(clip),
            below: Some(text(entry::detail(clip, now), TypeStyle::BODY_S, sub).truncate()),
            selected,
            trailing,
            on_click: send(ClipMsg::Select(at)),
        },
        theme,
    )
}

/// The ring that drains while a secret lasts.
fn countdown(
    clip: &ClipEntry,
    ink: Rgba,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let left = entry::seconds_left(clip, SystemTime::now());
    let share = left as f32 / SECRET_TTL.as_secs_f32();
    box_()
        .size(m::RING, m::RING)
        .flex_shrink(0.0)
        .child(wavy_ring(
            m::RING,
            m::RING_STROKE,
            share,
            &state.theme,
            ctx.anim,
        ))
        .child(
            row()
                .absolute()
                .inset_all(0.0)
                .items_center()
                .justify_center()
                .child(text(left.to_string(), TypeStyle::BODY_S, ink)),
        )
}

/// The content itself, on a veil.
fn stage(clip: &ClipEntry, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let on = Rgba::from_color(theme.scheme.on_surface);
    let quiet = Rgba::from_color(theme.scheme.on_surface_variant);
    let stage = col()
        .w_full()
        .flex_1()
        .min_h(0.0)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .rounded(m::STAGE_RADIUS)
        .bg(theme.veil())
        .clip();
    let centred = |stage: Element<ShellMessage>| stage.items_center().justify_center();
    match &clip.content {
        _ if clip.sensitive => centred(stage)
            .child(icon(Icon::Key, IconStyle::Outlined, m::SWATCH * 0.5, quiet))
            .child(text("Hidden", TypeStyle::BODY_M, quiet)),
        ClipContent::Image { width, height, .. } => {
            let room = (PREVIEW_WIDTH - 2.0 * m::PAD, m::IMAGE_HEIGHT);
            let scale = (room.0 / *width as f32)
                .min(room.1 / *height as f32)
                .min(1.0);
            let picture = state.pictures.get(&PictureKey::Clip(clip.id)).map(|id| {
                image(id, ImageStyle::default())
                    .size(*width as f32 * scale, *height as f32 * scale)
                    .flex_shrink(0.0)
            });
            centred(stage).child_opt(picture)
        }
        ClipContent::Files(files) => stage.children(files.iter().take(12).map(|uri| {
            row()
                .flex_shrink(0.0)
                .gap(m::GAP)
                .items_center()
                .child(icon(Icon::Folder, IconStyle::Outlined, SIZE.icon_s, quiet))
                .child(text(entry::file_name(uri), TypeStyle::BODY_M, on))
        })),
        ClipContent::Text(value) => match entry::color(value) {
            Some(colour) => centred(stage)
                .child(
                    box_()
                        .size(m::SWATCH, m::SWATCH)
                        .flex_shrink(0.0)
                        .wave()
                        .bg(colour),
                )
                .child(text(value.trim().to_owned(), TypeStyle::LABEL_L, on)),
            // Copied text is shown as it is, never interpreted.
            None => stage.child(
                text(
                    value.chars().take(PREVIEW).collect::<String>(),
                    TypeStyle::BODY_M,
                    on,
                )
                .max_w(PREVIEW_WIDTH - 2.0 * m::PAD),
            ),
        },
        _ => stage,
    }
}

fn preview(
    clip: &ClipEntry,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let id = clip.id;
    let paste = button(
        theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("clipboard-paste"),
            label: "Paste".to_owned(),
            lead_icon: Some(Icon::ContentPaste),
            tone: ButtonTone::Filled,
            size: ButtonSize::M,
            disabled: false,
            on_click: Some(send(ClipMsg::Use { id, paste: true })),
        },
    );
    let mut tool = |key: &str, glyph, toggled, disabled, message| {
        icon_button(
            theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named(key),
                icon: glyph,
                toggled,
                tone: ButtonTone::Veil,
                size: ButtonSize::M,
                disabled,
                on_click: Some(send(message)),
            },
        )
    };
    let pin = tool(
        "clipboard-pin",
        Icon::PushPin,
        clip.pinned,
        clip.sensitive,
        ClipMsg::Pin(id, !clip.pinned),
    );
    let delete = tool(
        "clipboard-delete",
        Icon::Delete,
        false,
        false,
        ClipMsg::Delete(id),
    );
    let source = state.clip_sources.get(&id);
    let what = entry::detail(clip, SystemTime::now());
    let from = source.map_or(what.clone(), |app| format!("{what} · from {app}"));
    col()
        .w(PREVIEW_WIDTH)
        .h_full()
        .flex_shrink(0.0)
        .gap(m::GAP)
        .child(stage(clip, state))
        .child(
            col()
                .w_full()
                .flex_shrink(0.0)
                .px(picker::PAD)
                .child(
                    text(
                        entry::title(clip),
                        TypeStyle::LABEL_L,
                        Rgba::from_color(theme.scheme.on_surface),
                    )
                    .truncate(),
                )
                .child(
                    text(
                        from,
                        TypeStyle::BODY_S,
                        Rgba::from_color(theme.scheme.on_surface_variant),
                    )
                    .truncate(),
                ),
        )
        .child(
            row()
                .flex_shrink(0.0)
                .gap(m::CHIP_GAP)
                .items_center()
                .child(paste)
                .child(pin)
                .child(delete),
        )
}

/// A column in the preview's place, for what has nothing to preview.
fn message_column(title: &str, body: &str, theme: &Theme) -> Element<ShellMessage> {
    col()
        .w(PREVIEW_WIDTH)
        .h_full()
        .flex_shrink(0.0)
        .gap(m::GAP)
        .items_center()
        .justify_center()
        .child(
            box_()
                .size(m::SWATCH, m::SWATCH)
                .flex_shrink(0.0)
                .wave()
                .bg(theme.veil()),
        )
        .child(text(
            title.to_owned(),
            TypeStyle::HEADLINE_M,
            Rgba::from_color(theme.scheme.on_surface),
        ))
        .child(
            text(
                body.to_owned(),
                TypeStyle::BODY_M,
                Rgba::from_color(theme.scheme.on_surface_variant),
            )
            .max_w(PREVIEW_WIDTH - 2.0 * m::PAD),
        )
}

fn empty(state: &ShellState) -> Element<ShellMessage> {
    let (title, body) = match &state.system.clipboard {
        None => (
            "Unavailable",
            "This compositor does not share the clipboard.",
        ),
        Some(all) if all.is_empty() => (
            "Nothing copied yet",
            "Text and images you copy show up here.",
        ),
        Some(_) => ("No matches", "Try another search or filter."),
    };
    message_column(title, body, &state.theme)
}

fn confirm(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let mut choice = |key: &str, label: &str, tone, message| {
        button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named(key),
                label: label.to_owned(),
                lead_icon: None,
                tone,
                size: ButtonSize::M,
                disabled: false,
                on_click: Some(send(message)),
            },
        )
    };
    let cancel = choice(
        "clipboard-cancel",
        "Cancel",
        ButtonTone::Veil,
        ClipMsg::Cancel,
    );
    let clear = choice(
        "clipboard-confirm",
        "Clear history",
        ButtonTone::Filled,
        ClipMsg::Clear,
    );
    message_column("Clear history?", "Pinned items stay.", theme).child(
        row()
            .flex_shrink(0.0)
            .gap(m::CHIP_GAP)
            .child(cancel)
            .child(clear),
    )
}

fn footer(view: &State, theme: &Theme) -> Element<ShellMessage> {
    let hints = row()
        .h(m::FOOTER)
        .flex_shrink(0.0)
        .px(m::PAD)
        .gap(m::PAD)
        .items_center();
    let hints = if view.confirming {
        hints.child(key_hint(&["Enter"], "clear", theme))
    } else {
        hints
            .child(key_hint(&["↑", "↓"], "move", theme))
            .child(key_hint(&["Enter"], "paste", theme))
            .child(key_hint(&["Shift", "Enter"], "copy", theme))
            .child(key_hint(&["Ctrl", "P"], "pin", theme))
            .child(key_hint(&["Del"], "delete", theme))
    };
    hints
        .child(box_().flex_1().h(metric::picker::PAD))
        .child(key_hint(&["Esc"], "close", theme))
}
