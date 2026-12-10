//! Launcher layout, after `Launcher.dc.html`: a search header with filters,
//! the top hit beside a sectioned list, and key hints.

use crate::metric::{self, launcher as m, picker};
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::shape::RADII;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{
    Edges, Element, ImageStyle, NodeKey, Rgba, ViewContext, box_, col, icon, image, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, CapPart, Chip, ChipKind, DividerStyle, KeyHint, KeycapStyle,
    Orientation, PickerRow, ScrollAreaOptions, ScrollExtent, SearchHeader, SegmentedItem,
    SegmentedStyle, button, chip, divider, keycap, panel, picker_disc, picker_row, row_inks,
    scroll_area, search_header,
};
use triton_kit::{SectionStyle, section_header};

use super::results::{self, Mode, Row, RowIcon};
use super::{LauncherMsg, Scope, State, search_key};
use crate::keys::KeyPress;
use crate::pictures::PictureKey;
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::surfaces::panel::{Card, Placement};

fn send(message: LauncherMsg) -> ClickHandler<ShellMessage> {
    ClickHandler::new(move || ShellMessage::Launcher(message.clone()))
}

/// The best match is shown large only when there is something to match.
fn has_top_hit(view: &State, rows: &[Row]) -> bool {
    results::mode(&view.query.value) == Mode::Apps
        && !view.query.value.trim().is_empty()
        && !rows.is_empty()
}

/// A list item, with the section header it opens: what the keyboard brings
/// into view.
fn item_key(at: usize) -> NodeKey {
    NodeKey::named(&format!("launcher-item-{at}"))
}

/// The item to keep on screen: the selection, or the head of the list while the
/// top hit has it.
pub(super) fn reveal(view: &State, rows: &[Row]) -> NodeKey {
    let head = usize::from(has_top_hit(view, rows));
    item_key(view.selected.max(head))
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let theme = &state.theme;
    let mode = results::mode(&view.query.value);
    let width = if mode == Mode::Apps {
        m::WIDTH
    } else {
        m::WIDTH_NARROW
    };
    let rows = results::rows(&view.query.value, view.scope, state);
    let line = || divider(Orientation::Horizontal, DividerStyle::OnGlass, theme).flex_shrink(0.0);
    let body = match mode {
        Mode::Calc => calc(view, state, ctx),
        Mode::Apps | Mode::Commands => list_body(view, &rows, state, ctx),
    };
    let element = panel(Material::Thick, RADII.xl, theme)
        .id(NodeKey::named("launcher-panel"))
        .w(width)
        .clip()
        .child(header(view, mode, state, ctx))
        .child(line())
        .child(body);
    Card {
        element,
        hints: hints(view, mode, &rows),
        placement: Placement::Upper(m::TOP),
        backdrop: ShellMessage::DismissPanel,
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
    let theme = &state.theme;
    let tag = |label: &str, kind, selected, on_click| {
        chip(
            theme,
            Chip {
                key: NodeKey::named(&format!("launcher-scope-{label}")),
                label: label.to_owned(),
                kind,
                selected,
                on_click,
                ..Chip::default()
            },
        )
    };
    let filters: Vec<Element<ShellMessage>> = match mode {
        Mode::Apps => {
            let selected = Scope::ALL.iter().position(|&s| s == view.scope);
            let items = Scope::ALL
                .into_iter()
                .map(|scope| SegmentedItem {
                    icon: None,
                    label: Some(scope.label().to_owned()),
                    on_click: Some(send(LauncherMsg::Scope(scope))),
                })
                .collect();
            vec![
                box_()
                    .w(216.0)
                    .flex_shrink(0.0)
                    .child(triton_kit::segmented_animated(
                        NodeKey::named("launcher-scope"),
                        SegmentedStyle::Veil,
                        selected,
                        theme,
                        ctx.anim,
                        items,
                    )),
            ]
        }
        Mode::Commands => vec![tag("Commands", ChipKind::StatusWarm, true, None)],
        Mode::Calc => Vec::new(),
    };
    search_header(
        theme,
        ctx.interaction,
        ctx.text,
        &view.query,
        SearchHeader {
            key: search_key(),
            placeholder: "Search apps, > commands, = math".to_owned(),
            glyph: match mode {
                Mode::Apps => Icon::Search,
                Mode::Calc => Icon::Calculate,
                Mode::Commands => Icon::ChevronRight,
            },
            warm: mode == Mode::Commands,
            height: m::HEADER,
        },
        filters,
    )
}

fn calc(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let result = results::calc_result(&view.query.value);
    let answer = result
        .as_ref()
        .map_or_else(|| "…".to_owned(), |value| format!("= {value}"));
    let texts = col()
        .flex_1()
        .min_w(0.0)
        .child(
            text(
                results::term(&view.query.value).to_owned(),
                TypeStyle::BODY_M,
                Rgba::from_color(theme.scheme.on_surface_variant),
            )
            .truncate(),
        )
        .child(
            text(
                answer,
                TypeStyle::DISPLAY,
                Rgba::from_color(theme.scheme.on_surface),
            )
            .truncate(),
        );
    let copy = state.system.clipboard.is_some().then(|| {
        button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("launcher-copy"),
                label: "Copy".to_owned(),
                lead_icon: Some(Icon::ContentCopy),
                trail_icon: None,
                tone: ButtonTone::Filled,
                size: ButtonSize::L,
                disabled: result.is_none(),
                on_click: Some(send(LauncherMsg::Copy)),
            },
        )
    });
    row()
        .h(m::TOP_DISC + 2.0 * m::PAD)
        .px(m::PAD)
        .gap(m::PAD)
        .items_center()
        .child(texts)
        .child_opt(copy)
}

fn list_body(
    view: &State,
    rows: &[Row],
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    // The height holds still while typing.
    let body = row().h(m::BODY).w_full().flex_shrink(0.0);
    if rows.is_empty() {
        return body.child(triton_kit::empty_state(
            Some(Icon::Search),
            "Nothing found",
            None,
            theme,
        ));
    }
    let selected = view.selected.min(rows.len() - 1);
    let choosing = |at| view.action.filter(|_| at == selected);
    let head = usize::from(has_top_hit(view, rows));
    let hit = rows.iter().enumerate().take(head).next();
    let hit = hit.map(|(at, result)| {
        col()
            .p(Edges::new(m::PAD, 0.0, m::PAD, m::PAD))
            .child(top_hit(
                result,
                at,
                at == selected,
                choosing(at),
                state,
                ctx,
            ))
    });
    let mut list: Vec<Element<ShellMessage>> = Vec::new();
    let mut section = None;
    for (at, result) in rows.iter().enumerate().skip(head) {
        let opens = section.replace(result.section) != Some(result.section);
        let header =
            opens.then(|| section_header(result.section.title(), SectionStyle::List, theme));
        let line = result_row(result, at, at == selected, choosing(at), state, ctx);
        let item = col().id(item_key(at)).w_full().flex_shrink(0.0);
        list.push(item.child_opt(header).child(line));
    }
    let results = scroll_area(
        NodeKey::named("launcher-list"),
        ScrollExtent::Fill,
        ScrollAreaOptions {
            bleed: m::PAD,
            ..ScrollAreaOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        list,
    );
    body.child_opt(hit).child(
        col()
            .flex_1()
            .min_w(0.0)
            .h(m::BODY)
            .p(Edges::new(m::ACTIONS_GAP, m::PAD, m::ACTIONS_GAP, m::PAD))
            .child(results),
    )
}

/// A result's icon in a disc of `size`, with its glyph until one loads.
fn result_icon(result: &Row, size: f32, ink: Rgba, state: &ShellState) -> Element<ShellMessage> {
    let inner = size * 0.5;
    let content = match &result.icon {
        RowIcon::Glyph(glyph) => icon(*glyph, IconStyle::Outlined, inner, ink),
        RowIcon::App(name) => name
            .as_ref()
            .and_then(|n| state.pictures.get(&PictureKey::Icon(n.clone())))
            .map_or_else(
                || icon(Icon::Apps, IconStyle::Outlined, inner, ink),
                |id| image(id, ImageStyle::default()).size(inner, inner),
            ),
    };
    picker_disc(size, content, &state.theme)
}

fn action_button(
    row_index: usize,
    action: usize,
    label: &str,
    tone: ButtonTone,
    size: ButtonSize,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(&format!("launcher-action-{row_index}-{action}")),
            label: label.to_owned(),
            lead_icon: None,
            tone,
            size,
            trail_icon: None,
            disabled: false,
            on_click: Some(send(LauncherMsg::Run {
                row: row_index,
                action,
            })),
        },
    )
}

/// Every action of a row, the chosen one filled.
fn choices(
    result: &Row,
    at: usize,
    chosen: usize,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Vec<Element<ShellMessage>> {
    result
        .actions
        .iter()
        .enumerate()
        .map(|(index, action)| {
            let tone = if index == chosen {
                ButtonTone::Filled
            } else {
                ButtonTone::Veil
            };
            action_button(at, index, &action.label, tone, ButtonSize::S, state, ctx)
        })
        .collect()
}

fn top_hit(
    result: &Row,
    at: usize,
    selected: bool,
    chosen: Option<usize>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let ink = Rgba::from_color(theme.scheme.on_primary_container);
    let mut card = col()
        .id(NodeKey::named(&format!("launcher-result-{at}")))
        .w(m::TOP_HIT)
        .h(m::BODY - 2.0 * m::PAD)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .rounded(RADII.lg)
        .clip()
        .bg(Rgba::from_color(theme.scheme.primary_container))
        .on_click(send(LauncherMsg::Run { row: at, action: 0 }))
        .child(text("TOP HIT", TypeStyle::LABEL_S, ink))
        .child(result_icon(result, m::TOP_DISC, ink, state))
        .child(text(result.title.clone(), TypeStyle::HEADLINE_M, ink));
    if selected {
        card = card.border(
            metric::selection::RING,
            Rgba::from_color(theme.scheme.primary),
        );
    }
    if let Some(chosen) = chosen {
        return card.child(
            col()
                .gap(m::ACTIONS_GAP)
                .items_start()
                .children(choices(result, at, chosen, state, ctx)),
        );
    }
    let open = result.actions.first().map(|action| {
        action_button(
            at,
            0,
            &action.label,
            ButtonTone::Filled,
            ButtonSize::M,
            state,
            ctx,
        )
    });
    let quick = result.quick.and_then(|index| {
        let label = &result.actions.get(index)?.label;
        Some(action_button(
            at,
            index,
            label,
            ButtonTone::Veil,
            ButtonSize::M,
            state,
            ctx,
        ))
    });
    card.child(text(result.subtitle.clone(), TypeStyle::BODY_M, ink))
        .child(box_().flex_1())
        .child(
            row()
                .gap(m::ACTIONS_GAP)
                .flex_shrink(0.0)
                .clip()
                .child_opt(open)
                .child_opt(quick),
        )
}

fn result_row(
    result: &Row,
    at: usize,
    selected: bool,
    chosen: Option<usize>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let (ink, sub) = row_inks(selected, theme);
    let below = match chosen {
        Some(chosen) => Some(
            row()
                .gap(m::ACTIONS_GAP)
                .children(choices(result, at, chosen, state, ctx)),
        ),
        None => (!result.subtitle.is_empty())
            .then(|| text(result.subtitle.clone(), TypeStyle::BODY_S, sub).truncate()),
    };
    picker_row(
        theme,
        PickerRow {
            key: NodeKey::named(&format!("launcher-result-{at}")),
            leading: result_icon(result, picker::DISC, ink, state),
            title: result.title.clone(),
            below,
            selected,
            trailing: (selected && chosen.is_none())
                .then(|| keycap("Enter", KeycapStyle::Flat, theme)),
            on_click: Some(send(LauncherMsg::Run { row: at, action: 0 })),
        },
    )
}

fn hints(view: &State, mode: Mode, rows: &[Row]) -> Vec<KeyHint> {
    let calc = mode == Mode::Calc;
    let actions = rows
        .get(view.selected.min(rows.len().saturating_sub(1)))
        .map_or(0, |r| r.actions.len());
    let mut hints = Vec::new();
    if !calc {
        let arrows = [
            CapPart::Glyph(Icon::ArrowUpward),
            CapPart::Glyph(Icon::ArrowDownward),
        ];
        hints.push(KeyHint::new(&arrows, "Move"));
    }
    let enter = if calc { "Copy" } else { "Open" };
    hints.push(KeyHint::new(&[CapPart::Glyph(Icon::KeyboardReturn)], enter));
    if actions > 1 {
        hints.push(KeyHint::new(
            &[CapPart::Glyph(Icon::KeyboardTab)],
            "Actions",
        ));
    }
    hints.push(KeyHint::new(&[CapPart::Word("Esc")], "Close"));
    hints
}
