//! The window switcher: Alt+Tab through the windows, most recently used first.
//! niri hands out no pictures of windows, so each card is its icon and title.

use serde::{Deserialize, Serialize};
use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric;
use triton_design::metric::switcher as m;
use triton_design::motion::Motion;
use triton_design::shape::SPACE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Element, ImageStyle, InputEvent, Key, NodeKey, Rgba, SubtreeTransform, SurfaceAnchor,
    SurfaceKeyboard, SurfaceLayer, SurfaceSize, SurfaceSpec, ViewContext, box_, col, icon, image,
    row, text,
};
use triton_kit::{Badge, CapPart, KeyHint, badge, hint_strip, panel, shadow_gutter};
use triton_services::apps;

use crate::keys::KeyPress;
use crate::presence;
use crate::preview::icon_key;
use crate::shell::ShellMessage;
use crate::state::{ShellState, WindowInfo};

/// Which way Alt+Tab goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum SwitcherStep {
    Next,
    Previous,
    /// Only the focused application's windows.
    SameApp,
}

/// The switcher, from the first Alt+Tab until it has left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switcher {
    pub output: String,
    /// Taken when it opens, so focus changes do not reorder the row.
    pub windows: Vec<u64>,
    pub index: usize,
    pub open: bool,
}

impl Switcher {
    pub fn selected(&self) -> Option<u64> {
        self.windows.get(self.index).copied()
    }

    /// Move the selection `by` places, round the ends.
    pub(crate) fn walk(&mut self, by: isize) {
        let len = self.windows.len().cast_signed();
        if len > 0 {
            self.index = (self.index.cast_signed() + by)
                .rem_euclid(len)
                .cast_unsigned();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitcherMsg {
    Key(KeyPress),
    /// A card was clicked.
    Pick(u64),
    /// A click beside the panel.
    Cancel,
}

pub(crate) fn surface_spec(output: &str) -> SurfaceSpec {
    SurfaceSpec {
        namespace: crate::state::SurfaceRole::Switcher.namespace().to_owned(),
        layer: SurfaceLayer::Overlay,
        anchor: SurfaceAnchor::TOP
            | SurfaceAnchor::BOTTOM
            | SurfaceAnchor::LEFT
            | SurfaceAnchor::RIGHT,
        margin: (0, 0, 0, 0),
        keyboard: SurfaceKeyboard::Exclusive,
        exclusive_zone: -1,
        sizing: SurfaceSize::Stretch,
        shaped_input: false,
        output: Some(output.to_owned()),
        ..SurfaceSpec::default().lingering()
    }
}

fn row_width(cards: usize) -> f32 {
    cards as f32 * (m::CARD + m::CARD_GAP) - m::CARD_GAP
}

/// How many cards fit across `output_width`, and the first of those shown, so
/// that the selection stays in the middle.
fn visible(len: usize, index: usize, output_width: f32) -> (usize, usize) {
    let widest = m::MAX_WIDTH.min(output_width - 2.0 * m::SIDE);
    let fits = ((widest - 2.0 * m::PAD + m::CARD_GAP) / (m::CARD + m::CARD_GAP)).floor() as usize;
    let count = fits.clamp(1, len.max(1)).min(len);
    let first = index
        .saturating_sub(count / 2)
        .min(len.saturating_sub(count));
    (first, count)
}

fn window(state: &ShellState, id: u64) -> Option<&WindowInfo> {
    state.windows.iter().find(|w| w.id == id)
}

fn app_name(state: &ShellState, window: &WindowInfo) -> Option<String> {
    let id = window.app_id.as_deref()?;
    Some(apps::find_by_app_id(&state.apps, id).map_or_else(|| id.to_owned(), |a| a.name.clone()))
}

/// The workspace's name, or its number on its output.
fn workspace_label(state: &ShellState, window: &WindowInfo) -> Option<String> {
    let workspace = state
        .workspaces
        .iter()
        .find(|w| Some(w.id) == window.workspace_id)?;
    Some(
        workspace
            .name
            .clone()
            .unwrap_or_else(|| format!("Workspace {}", workspace.idx)),
    )
}

pub(crate) fn view(
    switcher: &Switcher,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (width, height) = ctx.logical_size;
    let (width, height) = (width as f32, height as f32);
    let root = col()
        .size(width, height)
        .items_center()
        .justify_center()
        .on_click(|| ShellMessage::Switcher(SwitcherMsg::Cancel))
        .on_surface_key(|event: &InputEvent| {
            KeyPress::from_event(event).map(|p| ShellMessage::Switcher(SwitcherMsg::Key(p)))
        });
    let progress = presence::surface_with(
        ctx,
        "switcher",
        switcher.open,
        Motion::KEY_ENTER.into(),
        Motion::KEY_EXIT.into(),
    );
    let scale = if state.reduce_motion || !switcher.open {
        1.0
    } else {
        m::ENTER_SCALE + (1.0 - m::ENTER_SCALE) * progress
    };
    let card = body(switcher, state, width);
    let grow = SubtreeTransform {
        scale,
        opacity: progress.clamp(0.0, 1.0),
        ..SubtreeTransform::IDENTITY
    };
    if !state.key_hints {
        return root.child(shadow_gutter(card).transform(grow));
    }
    // A little after the panel, and leaving with it.
    let shown = if switcher.open {
        ((progress - 0.2) / 0.8).clamp(0.0, 1.0)
    } else {
        progress.clamp(0.0, 1.0)
    };
    let word = |key: &'static str, does: &str| KeyHint::new(&[CapPart::Word(key)], does);
    let strip = hint_strip(
        &[
            KeyHint::new(&[CapPart::Glyph(Icon::KeyboardTab)], "Next"),
            word("Q", "Close"),
            word("F", "Float"),
            word("Esc", "Cancel"),
        ],
        &state.theme,
    )
    .transform(SubtreeTransform::IDENTITY.with_opacity(shown));
    // As much room above as the strip takes below keeps the panel centred.
    let stack = col()
        .items_center()
        .gap(metric::hints::OFFSET)
        .child(box_().h(metric::hints::HEIGHT))
        .child(card.transform(grow))
        .child(strip);
    root.child(shadow_gutter(stack))
}

fn body(switcher: &Switcher, state: &ShellState, output_width: f32) -> Element<ShellMessage> {
    let theme = &state.theme;
    let ink = Rgba::from_color(theme.scheme.on_surface);
    let quiet = Rgba::from_color(theme.scheme.on_surface_variant);
    let (first, count) = visible(switcher.windows.len(), switcher.index, output_width);
    let width = (row_width(count) + 2.0 * m::PAD).max(m::MIN_WIDTH);

    let current = switcher.selected().and_then(|id| window(state, id));
    let title = current.map_or_else(String::new, |w| w.title.clone());
    let detail = current.map_or_else(String::new, |w| {
        let floating = w.is_floating.then(|| "floating".to_owned());
        [workspace_label(state, w), app_name(state, w), floating]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
    });
    let position = format!("{} of {}", switcher.index + 1, switcher.windows.len());
    let heading = row()
        .gap(m::PAD)
        .items_center()
        .p(triton_engine::Edges::new(0.0, SPACE[1], 0.0, SPACE[1]))
        .child(
            col()
                .flex_1()
                .child(text(title, TypeStyle::HEADLINE_M, ink).truncate())
                .child(text(detail, TypeStyle::BODY_S, quiet).truncate()),
        )
        .child(text(position, TypeStyle::BODY_S, quiet));

    let mut cards = row().gap(m::CARD_GAP).justify_center();
    for (at, &id) in switcher.windows.iter().enumerate().skip(first).take(count) {
        if let Some(window) = window(state, id) {
            cards = cards.child(tile(window, at == switcher.index, state));
        }
    }

    panel(Material::Thick, m::RADIUS, theme)
        .id(NodeKey::named("switcher"))
        .w(width)
        .p(triton_engine::Edges::all(m::PAD))
        .gap(m::GAP)
        // Clicks between the cards are not clicks beside the panel.
        .on_click(|| ShellMessage::None)
        .child(heading)
        .child(cards)
}

fn tile(window: &WindowInfo, selected: bool, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let s = &theme.scheme;
    let (fill, ink) = if selected {
        (s.primary_container, s.on_primary_container)
    } else {
        (s.surface_container_highest, s.on_surface)
    };
    let (fill, ink) = (Rgba::from_color(fill), Rgba::from_color(ink));
    let picture = icon_key(window, state).and_then(|key| state.pictures.get(&key));
    let glyph = match picture {
        Some(id) => image(id, ImageStyle::default()).size(m::ICON, m::ICON),
        None => icon(
            Icon::WebAsset,
            IconStyle::Filled,
            m::ICON,
            Rgba::from_color(s.on_surface_variant),
        ),
    };
    let id = window.id;
    let mut thumb = box_()
        .w_full()
        .h(m::THUMB)
        .items_center()
        .justify_center()
        .rounded(m::THUMB_RADIUS)
        .bg(Rgba::from_color(s.surface_container_lowest))
        .child(glyph);
    if window.is_floating {
        thumb = thumb.child(
            corner().justify_end().child(
                row()
                    .px(SPACE[1])
                    .rounded(m::THUMB_RADIUS)
                    .bg(Rgba::from_color(s.surface_container_highest))
                    .child(text(
                        "Floating",
                        TypeStyle::LABEL_S,
                        Rgba::from_color(s.on_surface),
                    )),
            ),
        );
    }
    if window.is_urgent {
        thumb = thumb.child(corner().child(badge(Badge::Dot(fill), theme)));
    }
    let caption = workspace_label(state, window).unwrap_or_default();
    let line = |content: String, style: TypeStyle, color: Rgba| {
        row()
            .w_full()
            .justify_center()
            .child(text(content, style, color).truncate())
    };
    let ring = if selected {
        Rgba::from_color(s.primary)
    } else {
        Rgba::TRANSPARENT
    };
    col()
        .id(NodeKey::named(&format!("switcher-window-{id}")))
        .w(m::CARD)
        .p(triton_engine::Edges::all(m::CARD_PAD))
        .gap(SPACE[1])
        .rounded(m::CARD_RADIUS)
        .bg(fill)
        .border(m::RING, ring)
        .hover_bg(fill.over(ink, STATE_LAYER.hover))
        .press_bg(fill.over(ink, STATE_LAYER.press))
        .on_click(move || ShellMessage::Switcher(SwitcherMsg::Pick(id)))
        .child(thumb)
        .child(
            col()
                .child(line(window.title.clone(), TypeStyle::LABEL_L, ink))
                .child(line(caption, TypeStyle::BODY_S, ink.with_alpha(0.75))),
        )
}

/// A layer over the thumbnail for what sits in its top corners.
fn corner() -> Element<ShellMessage> {
    row().absolute().inset_all(SPACE[1]).items_start()
}

/// What a key does while the switcher has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyAction {
    Walk(isize),
    Commit,
    Cancel,
    Close,
    Float,
}

pub(crate) fn key_action(press: &KeyPress) -> Option<KeyAction> {
    Some(match press.key {
        Key::Tab if press.shift => KeyAction::Walk(-1),
        Key::Tab | Key::Right => KeyAction::Walk(1),
        Key::Left => KeyAction::Walk(-1),
        Key::Enter | Key::Space => KeyAction::Commit,
        Key::Escape => KeyAction::Cancel,
        Key::Char('q' | 'Q') => KeyAction::Close,
        Key::Char('f' | 'F') => KeyAction::Float,
        Key::Char('`' | '~') => KeyAction::Walk(if press.shift { -1 } else { 1 }),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_row_keeps_the_selection_in_the_middle() {
        let wide = 1920.0;
        let (_, count) = visible(12, 0, wide);
        assert_eq!(visible(12, 0, wide), (0, count));
        assert_eq!(visible(12, 6, wide), (6 - count / 2, count));
        assert_eq!(visible(12, 11, wide), (12 - count, count));
        assert_eq!(visible(2, 1, wide), (0, 2));
        assert!(visible(12, 0, 400.0).1 < count);
    }
}
