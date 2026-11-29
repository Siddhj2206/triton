//! Launcher layout, after `Launcher.dc.html`: a search header with filters,
//! the top hit beside a sectioned list, and key hints.

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::{launcher as m, picker};
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, ImageStyle, NodeKey, Rgba, Theme, ViewContext, box_, col, icon, image, row,
    text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, DividerStyle, KeycapStyle, Orientation,
    PickerRow, SearchHeader, button, chip, disc, divider, key_hint, keycap, panel, picker_inks,
    picker_row, search_header,
};

use super::results::{self, Mode, Row, RowIcon};
use super::{LauncherMsg, Scope, State, search_key};
use crate::keys::KeyPress;
use crate::panel::{Card, Placement};
use crate::pictures::PictureKey;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// Height of the list inside the body, with its breathing room taken off.
const LIST: f32 = m::BODY - 2.0 * m::ACTIONS_GAP;

fn send(message: LauncherMsg) -> Box<dyn Fn() -> ShellMessage> {
    Box::new(move || ShellMessage::Launcher(message.clone()))
}

/// The best match is shown large only when there is something to match.
fn has_top_hit(view: &State, rows: &[Row]) -> bool {
    results::mode(&view.query.value) == Mode::Apps
        && !view.query.value.trim().is_empty()
        && !rows.is_empty()
}

/// Whether list item `at` opens a section.
fn opens_section(rows: &[Row], at: usize, first: usize) -> bool {
    at == first || rows[at - 1].section != rows[at].section
}

fn item_height(rows: &[Row], at: usize, first: usize) -> f32 {
    let header = if opens_section(rows, at, first) {
        m::SECTION
    } else {
        0.0
    };
    header + picker::ROW
}

/// The results on screen, with their index: the top hit, then the part of the
/// list that holds the selection.
pub(super) fn visible<'a>(view: &State, rows: &'a [Row]) -> impl Iterator<Item = (usize, &'a Row)> {
    let head = usize::from(has_top_hit(view, rows));
    let selected = view.selected.min(rows.len().saturating_sub(1));
    // Scroll just far enough for the selection to fit whole.
    let mut first = head;
    while first < selected
        && (first..=selected)
            .map(|at| item_height(rows, at, head))
            .sum::<f32>()
            > LIST
    {
        first += 1;
    }
    let mut used = 0.0;
    let count = (first..rows.len())
        // A row cut off by the edge shows there is more.
        .take_while(|&at| {
            let fits = used < LIST;
            used += item_height(rows, at, head);
            fits
        })
        .count();
    rows.iter()
        .enumerate()
        .take(head)
        .chain(rows.iter().enumerate().skip(first).take(count))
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
    let element = panel(Material::Thick, RADII.lg, theme)
        .id(NodeKey::named("launcher-panel"))
        .w(width)
        .clip()
        .child(header(view, mode, state, ctx))
        .child(line())
        .child(body)
        .child(line())
        .child(footer(view, mode, &rows, theme));
    Card {
        element,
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
        Mode::Apps => Scope::ALL
            .map(|scope| {
                let pick = Some(send(LauncherMsg::Scope(scope)));
                tag(scope.label(), ChipKind::Tag, view.scope == scope, pick)
            })
            .into(),
        Mode::Commands => vec![tag("Commands", ChipKind::StatusWarm, true, None)],
        Mode::Calc => Vec::new(),
    };
    search_header(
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
        theme,
        ctx.interaction,
        ctx.text,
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
        return body.items_center().justify_center().child(text(
            "Nothing found",
            TypeStyle::BODY_M,
            Rgba::from_color(theme.scheme.on_surface_variant),
        ));
    }
    let selected = view.selected.min(rows.len() - 1);
    let choosing = |at| view.action.filter(|_| at == selected);
    let top = has_top_hit(view, rows);
    let mut shown = visible(view, rows);
    let hit = if top { shown.next() } else { None };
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
    for (at, result) in shown {
        if section.replace(result.section) != Some(result.section) {
            list.push(section_title(result.section.title(), theme));
        }
        list.push(result_row(
            result,
            at,
            at == selected,
            choosing(at),
            state,
            ctx,
        ));
    }
    body.child_opt(hit).child(
        col()
            .flex_1()
            .min_w(0.0)
            .h(m::BODY)
            .p(Edges::new(m::ACTIONS_GAP, m::PAD, m::ACTIONS_GAP, m::PAD))
            .child(col().h(LIST).w_full().clip().children(list)),
    )
}

fn section_title(title: &str, theme: &Theme) -> Element<ShellMessage> {
    row()
        .h(m::SECTION)
        .flex_shrink(0.0)
        .px(picker::PAD)
        .items_center()
        .child(text(
            title.to_owned(),
            TypeStyle::LABEL_S,
            Rgba::from_color(theme.scheme.on_surface_variant),
        ))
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
    disc(size, content, &state.theme)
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
        card = card.border(2.0, Rgba::from_color(theme.scheme.primary));
    }
    if let Some(chosen) = chosen {
        return card.child(
            col()
                .gap(m::ACTIONS_GAP)
                .items_start()
                .children(choices(result, at, chosen, state, ctx)),
        );
    }
    let open = action_button(
        at,
        0,
        &result.actions[0].label,
        ButtonTone::Filled,
        ButtonSize::M,
        state,
        ctx,
    );
    let quick = result.quick.map(|index| {
        let label = &result.actions[index].label;
        action_button(
            at,
            index,
            label,
            ButtonTone::Veil,
            ButtonSize::M,
            state,
            ctx,
        )
    });
    card.child(text(result.subtitle.clone(), TypeStyle::BODY_M, ink))
        .child(box_().flex_1())
        .child(
            row()
                .gap(m::ACTIONS_GAP)
                .flex_shrink(0.0)
                .clip()
                .child(open)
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
    let (ink, sub) = picker_inks(selected, theme);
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
        PickerRow {
            key: NodeKey::named(&format!("launcher-result-{at}")),
            leading: result_icon(result, picker::DISC, ink, state),
            title: result.title.clone(),
            below,
            selected,
            trailing: (selected && chosen.is_none())
                .then(|| keycap("Enter", KeycapStyle::Flat, theme)),
            on_click: send(LauncherMsg::Run { row: at, action: 0 }),
        },
        theme,
    )
}

fn footer(view: &State, mode: Mode, rows: &[Row], theme: &Theme) -> Element<ShellMessage> {
    let calc = mode == Mode::Calc;
    let actions = rows
        .get(view.selected.min(rows.len().saturating_sub(1)))
        .map_or(0, |r| r.actions.len());
    let enter = if calc { "copy" } else { "open" };
    row()
        .h(m::HINT)
        .flex_shrink(0.0)
        .px(m::PAD)
        .gap(m::PAD)
        .items_center()
        .child_opt((!calc).then(|| key_hint(&["↑", "↓"], "move", theme)))
        .child(key_hint(&["Enter"], enter, theme))
        .child_opt((actions > 1).then(|| key_hint(&["Tab"], "actions", theme)))
        .child(box_().flex_1().h(SIZE.icon_s))
        .child(key_hint(&["Esc"], "close", theme))
}
