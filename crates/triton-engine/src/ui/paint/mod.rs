//! Paint pass: walks the laid-out tree emitting GPU primitives, blur/input
//! regions, hit targets and semantic node records.

mod content;
mod hits;
mod path;
mod scroll;

use taffy::prelude::*;

use super::layout::TextMeasureContext;
use super::{BuiltFrame, Element, InteractionState, NodeKey};
use crate::anim::{Animator, Transition};
use crate::gpu::{DrawList, EdgeFade, ScissorRect};
use crate::image::ImageStore;
use crate::style::{Rect, SubtreeTransform};
use crate::text::TextEngine;

/// Frame-invariant state threaded through the paint walk.
pub(super) struct PaintCtx<'a> {
    pub tree: &'a TaffyTree<TextMeasureContext>,
    pub scale: f32,
    pub interaction: &'a InteractionState,
    /// Eases hover and press (see [`state_layer`]).
    pub anim: &'a mut Animator,
    pub text: &'a mut TextEngine,
    pub images: &'a ImageStore,
    pub scratch_glyphs: Vec<crate::gpu::GlyphInstance>,
    pub key_path: Vec<NodeKey>,
    pub record_nodes: bool,
}

/// How a hover or press fill comes and goes: about 80 ms, quick off the mark.
const STATE_LAYER: Transition = Transition::tween(
    std::time::Duration::from_millis(80),
    triton_design::motion::Easing::OUT_STRONG,
);

/// How far `key`'s hover and press fills are shown (`0..=1` each), eased
/// so a state layer fades in and out instead of blinking.
pub(super) fn state_layer(
    pc: &mut PaintCtx<'_>,
    key: NodeKey,
    hover: bool,
    press: bool,
) -> (f32, f32) {
    let mut amount = |part: &str, has: bool, on: bool| {
        if !has {
            return 0.0;
        }
        let target = if on { 1.0 } else { 0.0 };
        pc.anim.animate(key.child(part), target, STATE_LAYER)
    };
    let hovered = pc.interaction.is_hovered(key);
    let pressed = pc.interaction.is_pressed(key);
    (
        amount("hover layer", hover, hovered),
        amount("press layer", press, pressed),
    )
}

/// State a parent hands down to each child during the paint walk.
#[derive(Debug, Clone, Copy)]
pub(super) struct Inherited {
    /// Layout-space origin of the parent's content box (scroll applied).
    pub origin: (f32, f32),
    pub tf: SubtreeTransform,
    pub clip: Option<Rect>,
    pub edge_fade: Option<EdgeFade>,
    pub scroll_ancestor: Option<NodeKey>,
    pub blur_ancestor: Option<Rect>,
    pub input_ancestor: Option<Rect>,
    /// `false` inside an `input_transparent` subtree.
    pub pointer: bool,
}

impl Inherited {
    pub const ROOT: Self = Self {
        origin: (0.0, 0.0),
        tf: SubtreeTransform::IDENTITY,
        clip: None,
        edge_fade: None,
        scroll_ancestor: None,
        blur_ancestor: None,
        input_ancestor: None,
        pointer: true,
    };
}

/// Where one element lands this frame, and what clips it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Placement {
    /// The layout box, in surface space before the transform.
    pub local: Rect,
    /// The unrotated frame on screen: own primitives are drawn here and then
    /// spun about its centre.
    pub placed: Rect,
    /// Axis-aligned bounds on screen, for clipping, culling and regions.
    pub screen: Rect,
    pub tf: SubtreeTransform,
    /// Buffer px per logical px.
    pub scale: f32,
    /// `scale` times the transform's own scale.
    pub eff_scale: f32,
    pub clip: Option<Rect>,
    pub scissor: Option<ScissorRect>,
    pub edge_fade: Option<EdgeFade>,
}

impl Placement {
    /// Whether any of the element shows inside its clip.
    pub fn in_viewport(&self) -> bool {
        self.clip
            .is_none_or(|c| !self.screen.intersect(c).is_empty())
    }

    /// The centre of `placed`, in buffer px: what rotation turns about.
    fn pivot(&self) -> (f32, f32) {
        (
            (self.placed.x + self.placed.w * 0.5) * self.scale,
            (self.placed.y + self.placed.h * 0.5) * self.scale,
        )
    }
}

/// Paint one element and its subtree: work out where it lands, draw its own
/// primitives, record its regions, node and hit entry, then walk its
/// children inside its clip, scroll and fades, and draw its scrollbars on top.
pub(super) fn paint_node<M>(
    pc: &mut PaintCtx<'_>,
    node_id: NodeId,
    mut elem: Element<M>,
    inh: Inherited,
    draw_list: &mut DrawList,
    frame: &mut BuiltFrame<M>,
) {
    let Inherited {
        origin,
        tf: parent_tf,
        clip: clip_rect,
        edge_fade,
        scroll_ancestor,
        blur_ancestor,
        input_ancestor,
        pointer,
    } = inh;
    let pointer = pointer && !elem.input_transparent;
    let tree = pc.tree;
    let scale = pc.scale;
    let interaction = pc.interaction;
    let layout = *tree.layout(node_id).expect("node layout");
    let local_rect = Rect::new(
        origin.0 + layout.location.x,
        origin.1 + layout.location.y,
        layout.size.width,
        layout.size.height,
    );

    let mut own = elem.visual.transform;
    if let (Some(pressed_scale), Some(key)) = (elem.visual.press_scale, elem.key) {
        let target = if interaction.is_pressed(key) {
            pressed_scale
        } else {
            1.0
        };
        own.scale *= pc.anim.animate(
            key.child("press scale"),
            target,
            triton_design::motion::Spring::SPATIAL_FAST,
        );
    }
    let cx = local_rect.x + local_rect.w * own.origin[0];
    let cy = local_rect.y + local_rect.h * own.origin[1];
    let tf = if own.is_identity() {
        parent_tf
    } else {
        parent_tf.compose_about(own, cx, cy)
    };
    if tf.opacity <= 0.001 {
        // An entering surface starts out invisible: hold on to what it was
        // asked to scroll to.
        let hidden = interaction
            .scroll_into_view
            .iter()
            .map(|&(target, _)| target)
            .filter(|&target| {
                elem.key == Some(target)
                    || scroll::descendant_rect(tree, node_id, &elem, target).is_some()
            });
        frame.scroll_deferred.extend(hidden);
        return;
    }

    let at = Placement {
        local: local_rect,
        placed: tf.place(local_rect),
        screen: tf.map_rect(local_rect),
        tf,
        scale,
        eff_scale: scale * tf.scale,
        clip: clip_rect,
        scissor: clip_rect.map(|c| rect_to_scissor(c, scale)),
        edge_fade,
    };
    let pivot = at.pivot();

    let own_mark = draw_list.mark();
    content::paint_own(pc, &at, &elem, draw_list);
    if let Some(caret) = content::paint_caret(pc, &at, &elem, draw_list) {
        frame.caret = Some(caret);
    }
    if tf.is_rotated() {
        draw_list.rotate_since(own_mark, pivot.0, pivot.1, tf.rotate);
    }
    let (child_blur_ancestor, child_input_ancestor) =
        hits::record_regions(&at, &elem, (blur_ancestor, input_ancestor), pointer, frame);

    let child_clip = if elem.visual.clip {
        Some(match clip_rect {
            Some(prev) => prev.intersect(at.screen),
            None => at.screen,
        })
    } else {
        clip_rect
    };
    let scroll = scroll::resolve(pc, node_id, &layout, &elem, local_rect, frame);
    let child_edge_fade = scroll::child_edge_fade(&at, &elem, scroll);

    if let Some(k) = elem.key {
        pc.key_path.push(k);
    }
    hits::record_node(pc, &at, &elem, frame);
    hits::record_hit(
        &at,
        &mut elem,
        pointer,
        scroll_ancestor,
        (scroll.content_w, scroll.content_h),
        frame,
    );

    let child_origin = (local_rect.x - scroll.x, local_rect.y - scroll.y);
    let child_scroll_ancestor = if elem.scrollable || elem.scrollable_x {
        elem.key
    } else {
        scroll_ancestor
    };
    let children = std::mem::take(&mut elem.children);
    let child_ids =
        (0..tree.child_count(node_id)).filter_map(|i| tree.child_at_index(node_id, i).ok());
    for (cid, child_elem) in child_ids.zip(children) {
        paint_node(
            pc,
            cid,
            child_elem,
            Inherited {
                origin: child_origin,
                tf,
                clip: child_clip,
                edge_fade: child_edge_fade,
                scroll_ancestor: child_scroll_ancestor,
                blur_ancestor: child_blur_ancestor,
                input_ancestor: child_input_ancestor,
                pointer,
            },
            draw_list,
            frame,
        );
    }
    if elem.key.is_some() {
        pc.key_path.pop();
    }

    scroll::paint_scrollbars(&at, &elem, scroll, child_clip, pivot, draw_list);
}

fn rect_contains(outer: Rect, inner: Rect) -> bool {
    const EPS: f32 = 0.5;
    inner.x >= outer.x - EPS
        && inner.y >= outer.y - EPS
        && inner.x + inner.w <= outer.x + outer.w + EPS
        && inner.y + inner.h <= outer.y + outer.h + EPS
}

fn intersect_edge_fade(outer: EdgeFade, inner: EdgeFade) -> EdgeFade {
    let ox0 = outer.rect[0];
    let oy0 = outer.rect[1];
    let ox1 = ox0 + outer.rect[2];
    let oy1 = oy0 + outer.rect[3];
    let ix0 = inner.rect[0];
    let iy0 = inner.rect[1];
    let ix1 = ix0 + inner.rect[2];
    let iy1 = iy0 + inner.rect[3];

    let x0 = ox0.max(ix0);
    let y0 = oy0.max(iy0);
    let x1 = ox1.min(ix1);
    let y1 = oy1.min(iy1);

    let edge_w = |w: f32, inset: f32| if w > 0.0 { (w - inset).max(0.0) } else { 0.0 };
    let left = edge_w(outer.widths[0], x0 - ox0).max(edge_w(inner.widths[0], x0 - ix0));
    let right = edge_w(outer.widths[1], ox1 - x1).max(edge_w(inner.widths[1], ix1 - x1));
    let top = edge_w(outer.widths[2], y0 - oy0).max(edge_w(inner.widths[2], y0 - iy0));
    let bottom = edge_w(outer.widths[3], oy1 - y1).max(edge_w(inner.widths[3], iy1 - y1));

    EdgeFade {
        rect: [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)],
        widths: [left, right, top, bottom],
        // One rounded clip at a time: the innermost.
        round: if inner.round.is_on() {
            inner.round
        } else {
            outer.round
        },
    }
}

fn rect_to_scissor(r: Rect, scale: f32) -> ScissorRect {
    let x = (r.x * scale).floor() as i32;
    let y = (r.y * scale).floor() as i32;
    let x1 = ((r.x + r.w) * scale).ceil() as i32;
    let y1 = ((r.y + r.h) * scale).ceil() as i32;
    ScissorRect {
        x: x.max(0),
        y: y.max(0),
        w: (x1 - x.max(0)).max(0),
        h: (y1 - y.max(0)).max(0),
    }
}
