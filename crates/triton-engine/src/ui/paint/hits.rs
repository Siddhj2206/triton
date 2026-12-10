//! What an element leaves besides pixels: blur and input regions, its node
//! record, and its hit entry.

use super::super::element::BLUR_OPACITY_THRESHOLD;
use super::super::{
    BlurRect, BuiltFrame, Element, ElementContent, HitEntry, NodeFlags, NodeInfo, NodeKey, NodeKind,
};
use super::{PaintCtx, Placement, rect_contains};
use crate::style::Rect;

/// Report the compositor blur and Wayland input regions, in logical surface
/// coordinates, and return the ones children are covered by. Blur is gated
/// on effective opacity (so a fading surface never smears what is below at
/// full strength), clipped to the enclosing clip (so a scrolled-off material
/// never blurs outside its viewport), and left out when an ancestor's blur
/// already covers it.
pub(super) fn record_regions<M>(
    at: &Placement,
    elem: &Element<M>,
    (blur_ancestor, input_ancestor): (Option<Rect>, Option<Rect>),
    pointer: bool,
    frame: &mut BuiltFrame<M>,
) -> (Option<Rect>, Option<Rect>) {
    let Placement {
        local: local_rect,
        screen: screen_rect,
        tf,
        clip: clip_rect,
        ..
    } = *at;
    let blur_radii = elem
        .visual
        .radii
        .clamped(local_rect.w, local_rect.h)
        .map(|r| r * tf.scale);
    let clipped_screen_rect = clip_rect.map_or(screen_rect, |c| screen_rect.intersect(c));
    let covered_by_blur_ancestor =
        blur_ancestor.is_some_and(|a| rect_contains(a, clipped_screen_rect));
    let emitted_blur = elem.visual.blur
        && !covered_by_blur_ancestor
        && tf.opacity >= BLUR_OPACITY_THRESHOLD
        && !clipped_screen_rect.is_empty();
    if emitted_blur {
        frame.blur_rects.push(BlurRect {
            rect: clipped_screen_rect,
            radii: blur_radii,
        });
    }
    let covered_by_input_ancestor =
        input_ancestor.is_some_and(|a| rect_contains(a, clipped_screen_rect));
    let emitted_input = pointer
        && elem.captures_input
        && !covered_by_input_ancestor
        && !clipped_screen_rect.is_empty();
    if emitted_input {
        frame.input_rects.push(BlurRect {
            rect: clipped_screen_rect,
            radii: blur_radii,
        });
    }
    let child_blur_ancestor = if emitted_blur {
        Some(clipped_screen_rect)
    } else {
        blur_ancestor
    };
    let child_input_ancestor = if emitted_input {
        Some(clipped_screen_rect)
    } else {
        input_ancestor
    };
    (child_blur_ancestor, child_input_ancestor)
}

/// Record the element's semantic node (headless sessions and tests).
pub(super) fn record_node<M>(
    pc: &PaintCtx<'_>,
    at: &Placement,
    elem: &Element<M>,
    frame: &mut BuiltFrame<M>,
) {
    if !pc.record_nodes {
        return;
    }
    let node_kind = match &elem.content {
        ElementContent::Container => NodeKind::Container,
        ElementContent::Text { text: content, .. } => NodeKind::Text(content.clone()),
        ElementContent::Image { .. } => NodeKind::Image,
        ElementContent::Polyline { .. } => NodeKind::Polyline,
        ElementContent::Path(_) => NodeKind::Path,
    };
    let effective_opacity = match &elem.content {
        ElementContent::Text { color, .. } => at.tf.opacity * color.a,
        _ => at.tf.opacity,
    };
    frame.nodes.push(NodeInfo {
        key: elem.key,
        path: pc.key_path.clone(),
        rect: at.screen,
        rotation: at.tf.rotate,
        clip: at.clip,
        kind: node_kind,
        opacity: effective_opacity,
        role: elem.role,
        flags: NodeFlags {
            scrollable: elem.scrollable,
            scrollable_x: elem.scrollable_x,
            focusable: elem.focusable,
            hoverable: elem.hoverable,
            input_opaque: elem.input_opaque,
            blur: elem.visual.blur,
            captures_input: elem.captures_input,
            has_shadow: elem.visual.shadow.is_some(),
            text_truncated: matches!(
                elem.content,
                ElementContent::Text {
                    overflow: crate::TextOverflow::Ellipsis,
                    ..
                }
            ),
        },
    });
}

/// Record the element's hit entry, taking its handlers. It goes in before
/// the children's, so they sit later in the list (above it when hit testing
/// walks it in reverse).
pub(super) fn record_hit<M>(
    at: &Placement,
    elem: &mut Element<M>,
    pointer: bool,
    scroll_ancestor: Option<NodeKey>,
    (content_width, content_height): (f32, f32),
    frame: &mut BuiltFrame<M>,
) {
    let wants_pointer = elem.handlers.is_pointer_interactive()
        || elem.handlers.on_hover.is_some()
        || elem.handlers.on_scroll.is_some()
        || elem.scrollable
        || elem.scrollable_x
        || elem.focusable
        || elem.hoverable
        || elem.input_opaque;
    let wants_keys = elem.handlers.on_key.is_some() || elem.handlers.on_surface_key.is_some();
    if (pointer && wants_pointer) || wants_keys {
        let h = std::mem::take(&mut elem.handlers);
        frame.hits.push(HitEntry {
            key: elem.key,
            rect: at.placed,
            rotation: at.tf.rotate,
            clip: at.clip,
            pointer_events: pointer,
            scrollable: elem.scrollable,
            scrollable_x: elem.scrollable_x,
            scrollbar: elem.scrollbar,
            scroll_ancestor,
            input_opaque: elem.input_opaque,
            content_height,
            content_width,
            focusable: elem.focusable,
            hoverable: elem.hoverable,
            on_click: h.on_click,
            on_secondary_click: h.on_secondary_click,
            on_middle_click: h.on_middle_click,
            on_drag: h.on_drag,
            on_drag_gesture: h.on_drag_gesture,
            on_key: h.on_key,
            on_surface_key: h.on_surface_key,
            on_hover: h.on_hover,
            on_scroll: h.on_scroll,
        });
    }
}
