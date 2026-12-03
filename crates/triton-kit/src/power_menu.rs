//! The power menu's row of cells: the focused one expands into a labelled
//! pill, and a choice that ends the session can be held to do it at once.

use crate::Theme;
use crate::theme::StateLayerExt;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::ShadowToken;
use triton_design::metric;
use triton_design::motion::PRESS_SCALE;
use triton_design::motion::Spring;
use triton_design::shape::CORNER_SMOOTHING;
use triton_design::typography::TypeStyle;
use triton_engine::anim::Animator;
use triton_engine::style::{Corners, Rgba};
use triton_engine::ui::{ClickHandler, DragPhase, Element, NodeKey, box_, col, icon, row, text};

// ── power_menu ───────────────────────────────────────────────────────────────

/// Compact-cell fill of a [`power_menu`] action (Power board `--pc/--sc/--tc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PowerCellTone {
    /// `primary_container`/`on_primary_container` — the default first action.
    Primary,
    /// `secondary_container` — sleep, log out.
    #[default]
    Secondary,
    /// `tertiary_container`, solid `tertiary` when focused — restart, shut down.
    Tertiary,
}

/// One cell of a [`power_menu`] row.
pub struct PowerItem<M> {
    /// Glyph; larger and Filled when expanded.
    pub icon: Icon,
    /// Compact caption and the expanded title.
    pub label: String,
    /// Secondary line under the expanded title (board: "Press Enter").
    pub hint: Option<String>,
    pub tone: PowerCellTone,
    pub on_click: Option<ClickHandler<M>>,
    /// Press (`true`) and release (`false`), for a choice that is held to
    /// confirm; takes the place of `on_click`.
    pub on_hold: Option<Box<dyn Fn(bool) -> M>>,
    /// How far a hold has got, 0 to 1, filled in from the leading edge.
    pub held: f32,
}

impl<M> std::fmt::Debug for PowerItem<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PowerItem")
            .field("icon", &self.icon)
            .field("label", &self.label)
            .field("hint", &self.hint)
            .field("tone", &self.tone)
            .field("on_click", &self.on_click.is_some())
            .field("on_hold", &self.on_hold.is_some())
            .field("held", &self.held)
            .finish()
    }
}

const POWER_CELL: f32 = metric::power::CELL;
const POWER_EXPANDED: f32 = metric::power::EXPANDED;
/// Inner join radius on unfocused cells — larger than `connected_inner` since
/// the cells are much taller.
const POWER_INNER: f32 = metric::power::INNER;

fn power_tone_colors(tone: PowerCellTone, theme: &Theme) -> (Rgba, Rgba) {
    let s = &theme.scheme;
    match tone {
        PowerCellTone::Primary => (
            Rgba::from_color(s.primary_container),
            Rgba::from_color(s.on_primary_container),
        ),
        PowerCellTone::Secondary => (
            Rgba::from_color(s.secondary_container),
            Rgba::from_color(s.on_secondary_container),
        ),
        PowerCellTone::Tertiary => (
            Rgba::from_color(s.tertiary_container),
            Rgba::from_color(s.on_tertiary_container),
        ),
    }
}

/// Power-board connected row: square cells with round end caps, where the
/// `focused` cell expands on `Spring::SPATIAL` into a wide pill — icon + Jost
/// title + hint — while the rest stay compact icon+label tiles. One progress channel drives width, radii, smoothing, and the
/// compact/expanded content crossfade so every property moves together.
pub fn power_menu<M: 'static>(
    key: impl Into<NodeKey>,
    focused: usize,
    theme: &Theme,
    anim: &mut Animator,
    items: Vec<PowerItem<M>>,
) -> Element<M> {
    let group_key = key.into();
    let count = items.len();
    let expanded_bg = Rgba::from_color(theme.scheme.tertiary);
    let expanded_fg = Rgba::from_color(theme.scheme.on_tertiary);

    let cells = items.into_iter().enumerate().map(|(i, item)| {
        let cell_key = group_key.child(("power cell", i));
        let on = i == focused;
        let progress = anim.spring(
            cell_key.child("power progress"),
            f32::from(u8::from(on)),
            Spring::SPATIAL,
        );
        let (rest_bg, rest_fg) = power_tone_colors(item.tone, theme);
        // Only a destructive choice changes colour under focus.
        let strong = on && item.tone == PowerCellTone::Tertiary;
        let bg = anim.color(
            cell_key.child("power bg"),
            if strong { expanded_bg } else { rest_bg },
            Spring::EFFECTS,
        );
        let fg = anim.color(
            cell_key.child("power fg"),
            if strong { expanded_fg } else { rest_fg },
            Spring::EFFECTS,
        );

        let width = POWER_CELL + (POWER_EXPANDED - POWER_CELL) * progress;
        let half = POWER_CELL * 0.5;
        let rest_l = if i == 0 { half } else { POWER_INNER };
        let rest_r = if i + 1 == count { half } else { POWER_INNER };
        let left = rest_l + (half - rest_l) * progress;
        let right = rest_r + (half - rest_r) * progress;
        let corners = Corners::each(left, right, right, left).clamped(width, POWER_CELL);
        let smoothing = CORNER_SMOOTHING * (1.0 - progress.clamp(0.0, 1.0));

        // Compact content: icon over caption (`.btn` column layout).
        let compact = col()
            .absolute()
            .inset_all(0.0)
            .items_center()
            .justify_center()
            .gap(metric::power::TEXT_GAP)
            .opacity(1.0 - progress)
            .child(icon(
                item.icon,
                IconStyle::Outlined,
                metric::power::ICON,
                fg,
            ))
            .child(text(item.label.clone(), TypeStyle::LABEL_L, fg));

        // Expanded content: row of Filled glyph + Jost title + hint.
        let mut texts =
            col()
                .gap(metric::power::TITLE_GAP)
                .child(text(item.label, TypeStyle::HEADLINE_M, fg));
        if let Some(hint) = item.hint {
            texts = texts.child(text(hint, TypeStyle::BODY_S, fg));
        }
        let expanded = row()
            .absolute()
            .inset_all(0.0)
            .items_center()
            .justify_center()
            .gap(metric::power::CONTENT_GAP)
            .opacity(progress)
            .child(icon(
                item.icon,
                IconStyle::Filled,
                metric::power::ICON_FOCUSED,
                fg,
            ))
            .child(texts);

        // The hold fills the cell with its ink's state layer, leading edge first.
        let fill = (item.held > 0.0).then(|| {
            box_()
                .absolute()
                .inset_xy(0.0, 0.0)
                .w(width * item.held.clamp(0.0, 1.0))
                .h(POWER_CELL)
                .bg(fg.with_alpha(metric::power::HOLD_ALPHA))
        });
        let mut cell = box_()
            .id(cell_key)
            .w(width)
            .h(POWER_CELL)
            .clip()
            .rounded(Corners(corners))
            .smoothing(smoothing)
            .bg(bg)
            .child_opt(fill)
            .child(compact)
            .child(expanded);

        // The expanded pill floats above the row (board `0 14px 40px` shadow).
        if progress > 0.05 {
            cell = cell.shadow(ShadowToken::FLOATING);
        }
        if item.on_click.is_some() || item.on_hold.is_some() {
            cell = cell.state_layers(bg, fg).press_scale(PRESS_SCALE);
        }
        if let Some(hold) = item.on_hold {
            cell = cell.on_drag_gesture(move |drag| match drag.phase {
                DragPhase::Start => Some(hold(true)),
                DragPhase::End | DragPhase::Cancel => Some(hold(false)),
                DragPhase::Move => None,
            });
        } else if let Some(click) = item.on_click {
            cell = cell.on_click(click);
        }
        cell
    });

    row()
        .id(group_key)
        .gap(metric::power::GAP)
        .items_center()
        .justify_center()
        .children(cells)
}
