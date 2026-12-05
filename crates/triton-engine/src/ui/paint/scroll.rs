//! Scroll containers: their offsets and content size, bringing a node into
//! view, the edge fades and rounded clip their children get, and the
//! overlay scrollbars.

use taffy::prelude::*;

use super::super::frame::compute_scrollbar_geometry;
use super::super::layout::TextMeasureContext;
use super::super::{BuiltFrame, Element, NodeKey, ScrollAlign, ScrollUpdate};
use super::{PaintCtx, Placement, intersect_edge_fade, rect_to_scissor};
use crate::gpu::{DrawList, EdgeFade, KIND_FILL, QuadInstance, RoundClip};
use crate::style::Rect;

/// A container's scroll offsets and the size of what it holds.
#[derive(Debug, Clone, Copy)]
pub(super) struct Scroll {
    pub x: f32,
    pub y: f32,
    pub content_w: f32,
    pub content_h: f32,
}

/// The container's scroll state this frame. Descendants asked to be brought
/// into view move the offsets, and the move is reported in `frame`.
pub(super) fn resolve<M>(
    pc: &PaintCtx<'_>,
    node_id: NodeId,
    layout: &Layout,
    elem: &Element<M>,
    local_rect: Rect,
    frame: &mut BuiltFrame<M>,
) -> Scroll {
    let tree = pc.tree;
    let interaction = pc.interaction;
    let mut scroll_y = if elem.scrollable {
        elem.key.map_or(0.0, |k| interaction.scroll_offset(k))
    } else {
        0.0
    };
    let mut scroll_x = if elem.scrollable_x {
        elem.key.map_or(0.0, |k| interaction.scroll_offset_x(k))
    } else {
        0.0
    };

    // Compute total content extent for scroll clamping and scroll-aware edge fades.
    let child_id = |i: usize| tree.child_at_index(node_id, i).ok();
    let child_count = tree.child_count(node_id);
    let mut content_height = local_rect.h;
    let mut content_width = local_rect.w;
    if elem.scrollable || elem.scrollable_x {
        let mut max_bottom = 0.0f32;
        let mut max_right = 0.0f32;
        for cid in (0..child_count).filter_map(child_id) {
            if let Ok(cl) = tree.layout(cid) {
                max_bottom = max_bottom.max(cl.location.y + cl.size.height);
                max_right = max_right.max(cl.location.x + cl.size.width);
            }
        }
        if elem.scrollable {
            content_height = max_bottom + layout.padding.bottom;
            let max_y = (content_height - local_rect.h).max(0.0);
            if scroll_y > max_y {
                scroll_y = max_y;
                if let Some(container) = elem.key {
                    frame.scroll_updates.push(ScrollUpdate {
                        container,
                        horizontal: false,
                        offset: scroll_y,
                    });
                }
            }
        }
        if elem.scrollable_x {
            content_width = max_right + layout.padding.right;
            let max_x = (content_width - local_rect.w).max(0.0);
            if scroll_x > max_x {
                scroll_x = max_x;
                if let Some(container) = elem.key {
                    frame.scroll_updates.push(ScrollUpdate {
                        container,
                        horizontal: true,
                        offset: scroll_x,
                    });
                }
            }
        }
    }

    // Bring requested descendants into view before painting them.
    if (elem.scrollable || elem.scrollable_x)
        && let Some(container) = elem.key
        && !interaction.scroll_into_view.is_empty()
    {
        for &(target, align) in &interaction.scroll_into_view {
            let Some(rel) = descendant_rect(tree, node_id, elem, target) else {
                continue;
            };
            if elem.scrollable {
                let next = reveal(
                    align,
                    scroll_y,
                    (rel.y, rel.y + rel.h),
                    (layout.padding.top, layout.padding.bottom),
                    local_rect.h,
                    (content_height - local_rect.h).max(0.0),
                );
                if (next - scroll_y).abs() > 0.01 {
                    scroll_y = next;
                    frame.scroll_updates.push(ScrollUpdate {
                        container,
                        horizontal: false,
                        offset: next,
                    });
                }
            }
            if elem.scrollable_x {
                let next = reveal(
                    align,
                    scroll_x,
                    (rel.x, rel.x + rel.w),
                    (layout.padding.left, layout.padding.right),
                    local_rect.w,
                    (content_width - local_rect.w).max(0.0),
                );
                if (next - scroll_x).abs() > 0.01 {
                    scroll_x = next;
                    frame.scroll_updates.push(ScrollUpdate {
                        container,
                        horizontal: true,
                        offset: next,
                    });
                }
            }
        }
    }
    Scroll {
        x: scroll_x,
        y: scroll_y,
        content_w: content_width,
        content_h: content_height,
    }
}

/// The edge fade the children get: the element's own `edge_fade` (shrunk to
/// what can still scroll each way) and its rounded clip, inside the one it
/// inherited.
pub(super) fn child_edge_fade<M>(
    at: &Placement,
    elem: &Element<M>,
    scroll: Scroll,
) -> Option<EdgeFade> {
    let Placement {
        local: local_rect,
        screen: screen_rect,
        scale,
        eff_scale,
        edge_fade,
        ..
    } = *at;
    let Scroll {
        x: scroll_x,
        y: scroll_y,
        content_w: content_width,
        content_h: content_height,
    } = scroll;
    let child_edge_fade = if let Some(widths) = elem.edge_fade {
        let (top_w, bottom_w) = if elem.scrollable {
            let max_scroll = (content_height - local_rect.h).max(0.0);
            (
                widths.top.min(scroll_y).max(0.0),
                widths.bottom.min((max_scroll - scroll_y).max(0.0)).max(0.0),
            )
        } else {
            (widths.top.max(0.0), widths.bottom.max(0.0))
        };
        let (left_w, right_w) = if elem.scrollable_x {
            let max_scroll = (content_width - local_rect.w).max(0.0);
            (
                widths.left.min(scroll_x).max(0.0),
                widths.right.min((max_scroll - scroll_x).max(0.0)).max(0.0),
            )
        } else {
            (widths.left.max(0.0), widths.right.max(0.0))
        };
        let local_widths = [
            left_w * eff_scale,
            right_w * eff_scale,
            top_w * eff_scale,
            bottom_w * eff_scale,
        ];
        if local_widths.iter().any(|&w| w > 0.0) {
            let local_ef = EdgeFade {
                rect: [
                    screen_rect.x * scale,
                    screen_rect.y * scale,
                    screen_rect.w * scale,
                    screen_rect.h * scale,
                ],
                widths: local_widths,
                round: RoundClip::default(),
            };
            Some(match edge_fade {
                Some(outer) => intersect_edge_fade(outer, local_ef),
                None => local_ef,
            })
        } else {
            edge_fade
        }
    } else {
        edge_fade
    };

    // A clipping element with rounded corners clips its children to them.
    if elem.visual.clip && elem.visual.radii.0.iter().any(|&r| r > 0.0) {
        let rect = [
            screen_rect.x * scale,
            screen_rect.y * scale,
            screen_rect.w * scale,
            screen_rect.h * scale,
        ];
        let round = EdgeFade {
            rect,
            widths: [0.0; 4],
            round: RoundClip {
                rect,
                radii: elem.visual.radii.0.map(|r| r * eff_scale),
            },
        };
        Some(match child_edge_fade {
            Some(outer) => intersect_edge_fade(outer, round),
            None => round,
        })
    } else {
        child_edge_fade
    }
}

/// The overlay thumbs of a container whose content overflows it: vertical
/// at the right edge, horizontal along the bottom.
pub(super) fn paint_scrollbars<M>(
    at: &Placement,
    elem: &Element<M>,
    scroll: Scroll,
    child_clip: Option<Rect>,
    pivot: (f32, f32),
    draw_list: &mut DrawList,
) {
    let Placement {
        local: local_rect,
        placed,
        tf,
        scale,
        eff_scale,
        edge_fade,
        ..
    } = *at;
    let Scroll {
        x: scroll_x,
        y: scroll_y,
        content_w: content_width,
        content_h: content_height,
    } = scroll;
    if elem.scrollable
        && content_height > local_rect.h + 1.0
        && elem.scrollbar.width > 0.0
        && elem.scrollbar.color.a > 0.0
    {
        let sb = elem.scrollbar;
        let (track_h, thumb_h, max_scroll) =
            compute_scrollbar_geometry(local_rect.h, content_height, sb);
        let progress = (scroll_y / max_scroll).clamp(0.0, 1.0);
        let thumb_y = placed.y + (sb.track_inset + progress * (track_h - thumb_h)) * tf.scale;
        let thumb_w = sb.width;
        let thumb_x = placed.x + placed.w - (thumb_w + sb.margin) * tf.scale;
        let scroll_scissor = child_clip.map(|c| rect_to_scissor(c, scale));
        let mark = draw_list.mark();
        draw_list.push_quad_faded(
            scroll_scissor,
            edge_fade,
            QuadInstance {
                dst: [
                    thumb_x * scale,
                    thumb_y * scale,
                    thumb_w * eff_scale,
                    thumb_h * eff_scale,
                ],
                radii: [thumb_w * 0.5 * eff_scale; 4],
                fill: sb.color.to_array(),
                border: [0.0; 4],
                misc: [KIND_FILL, 0.0, 0.0, tf.opacity],
                xf: [0.0; 4],
            },
        );
        if tf.is_rotated() {
            draw_list.rotate_since(mark, pivot.0, pivot.1, tf.rotate);
        }
    }

    // 8b. Horizontal thumb along the bottom edge of a `scroll_x()` container.
    if elem.scrollable_x
        && content_width > local_rect.w + 1.0
        && elem.scrollbar.width > 0.0
        && elem.scrollbar.color.a > 0.0
    {
        let sb = elem.scrollbar;
        let (track_w, thumb_w, max_scroll) =
            compute_scrollbar_geometry(local_rect.w, content_width, sb);
        let progress = (scroll_x / max_scroll).clamp(0.0, 1.0);
        let thumb_x = placed.x + (sb.track_inset + progress * (track_w - thumb_w)) * tf.scale;
        let thumb_y = placed.y + placed.h - (sb.width + sb.margin) * tf.scale;
        let scroll_scissor = child_clip.map(|c| rect_to_scissor(c, scale));
        let mark = draw_list.mark();
        draw_list.push_quad_faded(
            scroll_scissor,
            edge_fade,
            QuadInstance {
                dst: [
                    thumb_x * scale,
                    thumb_y * scale,
                    thumb_w * eff_scale,
                    sb.width * eff_scale,
                ],
                radii: [sb.width * 0.5 * eff_scale; 4],
                fill: sb.color.to_array(),
                border: [0.0; 4],
                misc: [KIND_FILL, 0.0, 0.0, tf.opacity],
                xf: [0.0; 4],
            },
        );
        if tf.is_rotated() {
            draw_list.rotate_since(mark, pivot.0, pivot.1, tf.rotate);
        }
    }
}

/// The scroll offset that shows `[start, end)` inside a viewport of `extent`
/// as `align` asks, clamped to `0..=max`: nearest `current` with the
/// container's `(before, after)` padding kept clear, or centred on the viewport.
fn reveal(
    align: ScrollAlign,
    current: f32,
    (start, end): (f32, f32),
    (before, after): (f32, f32),
    extent: f32,
    max: f32,
) -> f32 {
    if align == ScrollAlign::Center {
        return ((start + end - extent) / 2.0).clamp(0.0, max);
    }
    let (start, end) = (start - before, end + after);
    let next = if start < current {
        start
    } else if end > current + extent {
        (end - extent).min(start)
    } else {
        current
    };
    next.clamp(0.0, max)
}

/// Layout rect of the descendant keyed `target`, relative to `node`'s border
/// box (scroll offsets ignored). A nested scroll container stands in for
/// anything inside it, since it brings its own content into view.
pub(super) fn descendant_rect<M>(
    tree: &TaffyTree<TextMeasureContext>,
    node: NodeId,
    elem: &Element<M>,
    target: NodeKey,
) -> Option<Rect> {
    for (i, child) in elem.children.iter().enumerate() {
        let Ok(cid) = tree.child_at_index(node, i) else {
            continue;
        };
        let Ok(cl) = tree.layout(cid) else {
            continue;
        };
        let here = Rect::new(cl.location.x, cl.location.y, cl.size.width, cl.size.height);
        if child.key == Some(target) {
            return Some(here);
        }
        if let Some(inner) = descendant_rect(tree, cid, child, target) {
            if child.scrollable || child.scrollable_x {
                return Some(here);
            }
            return Some(Rect::new(
                here.x + inner.x,
                here.y + inner.y,
                inner.w,
                inner.h,
            ));
        }
    }
    None
}
