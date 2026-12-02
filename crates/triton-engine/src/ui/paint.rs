//! Paint pass: walks the laid-out tree emitting GPU primitives, blur/input
//! regions, hit targets and semantic node records.

use taffy::prelude::*;
use triton_design::shape::Point;

use super::frame::compute_scrollbar_geometry;
use super::layout::TextMeasureContext;
use super::{
    BLUR_OPACITY_THRESHOLD, BlurRect, BuiltFrame, Element, ElementContent, HitEntry,
    InteractionState, NodeFlags, NodeInfo, NodeKey, NodeKind, PathContent, ScrollAlign,
    ScrollUpdate, TextAlign, TextOverflow,
};
use crate::gpu::{
    DrawBatch, DrawList, EdgeFade, GlyphInstance, IMAGE_CLIP_ROUNDED, IMAGE_CLIP_WAVE,
    ImageInstance, KIND_CAPSULE, KIND_FILL, KIND_SHADOW, KIND_TOP_HIGHLIGHT, KIND_WAVE,
    MASK_GRADIENT_LINEAR, MASK_SOLID, QuadInstance, RoundClip, ScissorRect,
};
use crate::image::{ImageFit, ImageStore, compute_contain_dst, compute_uv_rect};
use crate::style::{DropShadow, Edges, Rect, Rgba, SubtreeTransform};
use crate::text::{GlyphPen, MAX_PATH_MASK, TextEngine};
use crate::vector::{FillRule, LineCap, LineJoin, Paint, Path, Stroke};

/// Frame-invariant state threaded through the paint walk.
pub(super) struct PaintCtx<'a> {
    pub tree: &'a TaffyTree<TextMeasureContext>,
    pub scale: f32,
    pub interaction: &'a InteractionState,
    pub text: &'a mut TextEngine,
    pub images: &'a ImageStore,
    pub scratch_glyphs: Vec<crate::gpu::GlyphInstance>,
    pub key_path: Vec<NodeKey>,
    pub record_nodes: bool,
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
    if let Some(pressed_scale) = elem.visual.press_scale
        && elem.key.is_some_and(|k| interaction.is_pressed(k))
    {
        own.scale *= pressed_scale;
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
                elem.key == Some(target) || descendant_rect(tree, node_id, &elem, target).is_some()
            });
        frame.scroll_deferred.extend(hidden);
        return;
    }

    // `placed` is the element's unrotated frame on screen; own primitives are
    // emitted there and then spun about its center. `screen_rect` is the
    // axis-aligned bounds used for clipping, culling and regions.
    let placed = tf.place(local_rect);
    let screen_rect = tf.map_rect(local_rect);
    let pivot = (
        (placed.x + placed.w * 0.5) * scale,
        (placed.y + placed.h * 0.5) * scale,
    );
    let scissor = clip_rect.map(|c| rect_to_scissor(c, scale));
    let eff_scale = scale * tf.scale;

    // 0. Offscreen FBO layer: paint the whole subtree into a fresh DrawList in
    //    FBO-local space, then emit a single `CachedLayer` composite batch. The
    //    element's own transform is peeled off so translate/scale/opacity morphs
    //    only change `dst`/`opacity` and keep `content_hash` stable.
    if let Some(layer_key) = elem.layer_key {
        let local_pad = elem.visual.shadow.map_or(Edges::ZERO, DropShadow::gutter);
        let fbo_lw = local_rect.w + local_pad.left + local_pad.right;
        let fbo_lh = local_rect.h + local_pad.top + local_pad.bottom;
        if fbo_lw <= 0.0 || fbo_lh <= 0.0 {
            return;
        }
        let fbo_w = (fbo_lw * scale).ceil().max(1.0) as u32;
        let fbo_h = (fbo_lh * scale).ceil().max(1.0) as u32;

        elem.layer_key = None;
        elem.visual.transform = SubtreeTransform::IDENTITY;
        let mut layer_draw_list = DrawList::default();
        let mut local_frame = BuiltFrame::default();
        // Shift the subtree so `local_rect` sits at `(pad.left, pad.top)` inside
        // the FBO; the shadow gutter then has room inside the texture.
        paint_node(
            pc,
            node_id,
            elem,
            Inherited {
                origin: (
                    local_pad.left - layout.location.x,
                    local_pad.top - layout.location.y,
                ),
                scroll_ancestor,
                pointer,
                ..Inherited::ROOT
            },
            &mut layer_draw_list,
            &mut local_frame,
        );

        // Map an FBO-local rect back into real screen (logical surface) coords:
        // shift from FBO space into layout space, then apply the outer tf.
        let to_layout = |r: Rect| {
            Rect::new(
                local_rect.x - local_pad.left + r.x,
                local_rect.y - local_pad.top + r.y,
                r.w,
                r.h,
            )
        };
        let to_screen = |r: Rect| tf.map_rect(to_layout(r));
        if tf.opacity >= BLUR_OPACITY_THRESHOLD {
            for br in &local_frame.blur_rects {
                let mapped = to_screen(br.rect);
                let clipped = clip_rect.map_or(mapped, |c| mapped.intersect(c));
                let covered = blur_ancestor.is_some_and(|a| rect_contains(a, clipped));
                if !clipped.is_empty() && !covered {
                    frame.blur_rects.push(BlurRect {
                        rect: clipped,
                        radii: br.radii.map(|r| r * tf.scale),
                    });
                }
            }
        }
        for br in &local_frame.input_rects {
            let mapped = to_screen(br.rect);
            let clipped = clip_rect.map_or(mapped, |c| mapped.intersect(c));
            let covered = input_ancestor.is_some_and(|a| rect_contains(a, clipped));
            if !clipped.is_empty() && !covered {
                frame.input_rects.push(BlurRect {
                    rect: clipped,
                    radii: br.radii.map(|r| r * tf.scale),
                });
            }
        }
        for mut hit in local_frame.hits {
            // Inner hits are unrotated in FBO space; re-place them through the
            // outer transform and carry its rotation for exact hit tests.
            hit.rect = tf.place(to_layout(hit.rect));
            hit.rotation += tf.rotate;
            hit.clip = match hit.clip {
                Some(inner) => Some(match clip_rect {
                    Some(outer) => to_screen(inner).intersect(outer),
                    None => to_screen(inner),
                }),
                None => clip_rect,
            };
            // `content_height` shares units with `rect.h` for scroll clamping.
            hit.content_height *= tf.scale;
            frame.hits.push(hit);
        }
        for mut node in local_frame.nodes {
            node.rect = to_screen(node.rect);
            node.clip = match node.clip {
                Some(inner) => Some(match clip_rect {
                    Some(outer) => to_screen(inner).intersect(outer),
                    None => to_screen(inner),
                }),
                None => clip_rect,
            };
            node.opacity = (node.opacity * tf.opacity).clamp(0.0, 1.0);
            node.rotation += tf.rotate;
            frame.nodes.push(node);
        }

        let content_hash = layer_draw_list.content_hash();
        // Snap composite logical extent to the allocated physical FBO dimensions
        // so tf.scale == 1.0 maps texels 1:1 even at fractional display scales.
        let snapped_lw = fbo_w as f32 / scale;
        let snapped_lh = fbo_h as f32 / scale;
        let dst_r = tf.place(Rect::new(
            local_rect.x - local_pad.left,
            local_rect.y - local_pad.top,
            snapped_lw,
            snapped_lh,
        ));
        let mark = draw_list.mark();
        draw_list.batches.push(DrawBatch::CachedLayer {
            key: layer_key.0,
            width: fbo_w,
            height: fbo_h,
            content_hash,
            dst: [
                dst_r.x * scale,
                dst_r.y * scale,
                dst_r.w * scale,
                dst_r.h * scale,
            ],
            opacity: tf.opacity,
            rotation: 0.0,
            scissor,
            edge_fade,
            content: Box::new(layer_draw_list),
        });
        if tf.is_rotated() {
            let (lcx, lcy) = tf.map_point(
                local_rect.x - local_pad.left + snapped_lw * 0.5,
                local_rect.y - local_pad.top + snapped_lh * 0.5,
            );
            draw_list.rotate_since(mark, lcx * scale, lcy * scale, tf.rotate);
        }
        return;
    }

    // 1. Optional SDF drop shadow (painted behind the element itself).
    //    For translucent fills (Glass/Thick/alpha < 0.99), request an interior
    //    caster cutout so the dark shadow never bleeds through and muddies the glass.
    let in_viewport = clip_rect.is_none_or(|c| !screen_rect.intersect(c).is_empty());
    let own_mark = draw_list.mark();
    if let Some(sh) = elem.visual.shadow {
        let pad = sh.blur * 2.0;
        let sx = placed.x + sh.offset_x * tf.scale - sh.spread * tf.scale - pad * tf.scale;
        let sy = placed.y + sh.offset_y * tf.scale - sh.spread * tf.scale - pad * tf.scale;
        let sw = placed.w + (sh.spread + pad) * 2.0 * tf.scale;
        let sh_h = placed.h + (sh.spread + pad) * 2.0 * tf.scale;
        let shadow_rect = crate::style::rotated_bounds(Rect::new(sx, sy, sw, sh_h), tf.rotate);
        if clip_rect.is_none_or(|c| !shadow_rect.intersect(c).is_empty()) {
            let radii = elem
                .visual
                .radii
                .clamped(local_rect.w, local_rect.h)
                .map(|r| (r + sh.spread).max(0.0) * eff_scale);
            let cutout = elem.visual.fill.is_some_and(|f| f.a > 0.0 && f.a < 0.99);
            draw_list.push_quad_faded(
                scissor,
                edge_fade,
                QuadInstance {
                    dst: [sx * scale, sy * scale, sw * scale, sh_h * scale],
                    radii,
                    fill: sh.color.to_array(),
                    border: [
                        sh.offset_x * eff_scale,
                        sh.offset_y * eff_scale,
                        sh.spread * eff_scale,
                        if cutout { 1.0 } else { 0.0 },
                    ],
                    misc: [
                        KIND_SHADOW,
                        elem.visual.smoothing,
                        sh.blur * eff_scale,
                        tf.opacity,
                    ],
                    xf: [0.0; 4],
                },
            );
        }
    }

    // 2. Background fill / hover-press state / border / top highlight / wave
    let hovered = elem.key.is_some_and(|k| interaction.is_hovered(k));
    let pressed = elem.key.is_some_and(|k| interaction.is_pressed(k));
    let fill = if pressed && elem.visual.press_fill.is_some() {
        elem.visual.press_fill
    } else if hovered && elem.visual.hover_fill.is_some() {
        elem.visual.hover_fill
    } else {
        elem.visual.fill
    };

    // Image elements own their clip/border via `ImageInstance` (the textured
    // pass draws wave/rounded clips and inner borders on top of the image), so
    // a `.wave()` or `.border()` image never emits a quad that would sit over
    // or under it. An explicit `fill` still paints a shape quad behind the
    // image (e.g. a `Contain` letterbox backdrop).
    let is_image = matches!(elem.content, ElementContent::Image { .. });
    let solid_override = (pressed && elem.visual.press_fill.is_some())
        || (hovered && elem.visual.hover_fill.is_some());
    let gradient = elem
        .visual
        .fill_gradient
        .as_ref()
        .filter(|_| !solid_override);
    let has_shape = fill.is_some()
        || gradient.is_some()
        || elem.visual.top_highlight.is_some()
        || (!is_image && (elem.visual.border_width > 0.0 || elem.wave.is_some()));

    let clamped_radii = elem.visual.radii.clamped(local_rect.w, local_rect.h);
    if has_shape && in_viewport && placed.w > 0.0 && placed.h > 0.0 {
        let (fill_arr, grad_xf) = match gradient {
            Some(g) => {
                let (geom, kind) = g.geometry(placed.w * scale, placed.h * scale);
                let row = pc.text.gradient_ramp(g);
                (geom, [0.0, row + 1.0, kind, 0.0])
            }
            None => (fill.unwrap_or(Rgba::TRANSPARENT).to_array(), [0.0; 4]),
        };
        let quad_border_w = if is_image {
            0.0
        } else {
            elem.visual.border_width * eff_scale
        };
        let (kind, radii, border_arr, border_w) = if let Some((phase, amp)) = elem.wave {
            (
                KIND_WAVE,
                [phase, amp, 9.0, 0.0],
                elem.visual
                    .border_color
                    .unwrap_or(Rgba::TRANSPARENT)
                    .to_array(),
                quad_border_w,
            )
        } else if let Some(hl) = elem.visual.top_highlight {
            (
                KIND_TOP_HIGHLIGHT,
                clamped_radii.map(|r| r * eff_scale),
                hl.to_array(),
                quad_border_w,
            )
        } else {
            (
                KIND_FILL,
                clamped_radii.map(|r| r * eff_scale),
                elem.visual
                    .border_color
                    .unwrap_or(Rgba::TRANSPARENT)
                    .to_array(),
                quad_border_w,
            )
        };
        draw_list.push_quad_faded(
            scissor,
            edge_fade,
            QuadInstance {
                dst: [
                    placed.x * scale,
                    placed.y * scale,
                    placed.w * scale,
                    placed.h * scale,
                ],
                radii,
                fill: fill_arr,
                border: border_arr,
                misc: [kind, elem.visual.smoothing, border_w, tf.opacity],
                xf: grad_xf,
            },
        );
    }

    // Report compositor blur & Wayland input regions in logical surface coords.
    // Blur regions are gated on effective opacity (so fading surfaces never
    // smear content below at full compositor blur strength), clipped to any
    // enclosing clip_rect (so scrolled-off materials never leak blur outside
    // their viewport), and deduplicated when an ancestor already registered blur.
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

    // 3. Text content
    if in_viewport
        && let ElementContent::Text {
            text: content,
            font,
            color,
            align,
            wrap,
            overflow,
        } = &elem.content
        && !content.is_empty()
    {
        let max_w = if *wrap { Some(local_rect.w) } else { None };
        let mut measured = pc.text.measure(content, font, max_w);
        let overflows = !*wrap && measured.width > local_rect.w + 0.5;
        let ellipsized;
        let mut content: &str = content;
        let mut scissor = scissor;
        let mut edge_fade = edge_fade;
        match overflow {
            TextOverflow::Ellipsis if overflows => {
                ellipsized = pc.text.ellipsize(content, font, local_rect.w);
                content = &ellipsized;
                measured = pc.text.measure(content, font, None);
            }
            TextOverflow::Fade(width) if overflows => {
                let own = clip_rect.map_or(screen_rect, |c| c.intersect(screen_rect));
                scissor = Some(rect_to_scissor(own, scale));
                let fade = EdgeFade {
                    rect: [
                        screen_rect.x * scale,
                        screen_rect.y * scale,
                        screen_rect.w * scale,
                        screen_rect.h * scale,
                    ],
                    widths: [0.0, f32::from(*width) * eff_scale, 0.0, 0.0],
                    round: RoundClip::default(),
                };
                edge_fade = Some(match edge_fade {
                    Some(outer) => intersect_edge_fade(outer, fade),
                    None => fade,
                });
            }
            _ => {}
        }
        let dx = match align {
            TextAlign::Start => 0.0,
            TextAlign::Center => ((local_rect.w - measured.width) * 0.5).max(0.0),
            TextAlign::End => (local_rect.w - measured.width).max(0.0),
        };
        let dy = ((local_rect.h - measured.height) * 0.5).max(0.0);
        pc.scratch_glyphs.clear();
        let pen = GlyphPen {
            // The origin is already transformed; undo the scale the text
            // engine applies to it with the glyphs.
            origin: (
                (placed.x + dx * tf.scale) / tf.scale.max(f32::EPSILON),
                (placed.y + dy * tf.scale) / tf.scale.max(f32::EPSILON),
            ),
            scale: eff_scale,
            color: *color,
            opacity: tf.opacity,
        };
        pc.text
            .layout_glyphs(content, font, max_w, pen, &mut pc.scratch_glyphs);
        draw_list.push_glyphs_faded(scissor, edge_fade, &pc.scratch_glyphs);
    }

    // 4. Image content (textured quad batch, z-ordered with quads/glyphs)
    if in_viewport
        && let ElementContent::Image { id, style } = &elem.content
        && !placed.is_empty()
    {
        let (src_w, src_h) = pc
            .images
            .dimensions(*id)
            .map_or((placed.w, placed.h), |(w, h)| (w as f32, h as f32));
        let full_rect = [placed.x, placed.y, placed.w, placed.h];
        let (dst_rect, uv0) = match style.fit {
            ImageFit::Contain => (
                compute_contain_dst(src_w, src_h, full_rect),
                [0.0, 0.0, 1.0, 1.0],
            ),
            ImageFit::Cover | ImageFit::Fill => (
                full_rect,
                compute_uv_rect(src_w, src_h, placed.w, placed.h, style.fit),
            ),
        };
        // Independent Cover/Contain/Fill UVs for the crossfade target so two
        // differently-proportioned wallpapers both crop correctly mid-fade.
        let uv1 = style.crossfade_to.map_or([0.0, 0.0, 1.0, 1.0], |to_id| {
            pc.images
                .dimensions(to_id)
                .map_or([0.0, 0.0, 1.0, 1.0], |(w, h)| {
                    compute_uv_rect(w as f32, h as f32, placed.w, placed.h, style.fit)
                })
        });
        let (clip_mode, radii) = if let Some((phase, amp)) = elem.wave {
            (IMAGE_CLIP_WAVE, [phase, amp, 9.0, 0.0])
        } else {
            (IMAGE_CLIP_ROUNDED, clamped_radii.map(|r| r * eff_scale))
        };
        draw_list.push_image_faded(
            *id,
            style.crossfade_to,
            scissor,
            edge_fade,
            ImageInstance {
                dst: [
                    dst_rect[0] * scale,
                    dst_rect[1] * scale,
                    dst_rect[2] * scale,
                    dst_rect[3] * scale,
                ],
                radii,
                uv0,
                uv1,
                border: elem
                    .visual
                    .border_color
                    .unwrap_or(Rgba::TRANSPARENT)
                    .to_array(),
                misc: [
                    clip_mode,
                    elem.visual.smoothing,
                    elem.visual.border_width * eff_scale,
                    (style.opacity * tf.opacity).clamp(0.0, 1.0),
                ],
                fx: [
                    if style.crossfade_to.is_some() {
                        style.crossfade_t.clamp(0.0, 1.0)
                    } else {
                        0.0
                    },
                    style.blur.clamp(0.0, 1.0),
                    style.desaturate.clamp(0.0, 1.0),
                    0.0,
                ],
                xf: [0.0; 4],
            },
        );
    }

    // 4b. Polyline content (round-capped SDF capsule segments)
    if in_viewport
        && let ElementContent::Polyline {
            points,
            width,
            color,
        } = &elem.content
        && !points.is_empty()
        && *width > 0.0
        && color.a > 0.0
    {
        let radius = (*width * 0.5 * eff_scale).max(0.5);
        let pad = radius + 2.0;
        let to_buf = |pt: Point| -> (f32, f32) {
            (
                (placed.x + pt.x * tf.scale) * scale,
                (placed.y + pt.y * tf.scale) * scale,
            )
        };
        let emit_capsule = |draw_list: &mut DrawList, p0: (f32, f32), p1: (f32, f32)| {
            let min_x = p0.0.min(p1.0) - pad;
            let min_y = p0.1.min(p1.1) - pad;
            let max_x = p0.0.max(p1.0) + pad;
            let max_y = p0.1.max(p1.1) + pad;
            draw_list.push_quad_faded(
                scissor,
                edge_fade,
                QuadInstance {
                    dst: [
                        min_x,
                        min_y,
                        (max_x - min_x).max(1.0),
                        (max_y - min_y).max(1.0),
                    ],
                    radii: [p0.0 - min_x, p0.1 - min_y, p1.0 - min_x, p1.1 - min_y],
                    fill: color.to_array(),
                    border: [0.0; 4],
                    misc: [KIND_CAPSULE, 0.0, radius, tf.opacity],
                    xf: [0.0; 4],
                },
            );
        };
        if points.len() == 1 {
            let p = to_buf(points[0]);
            emit_capsule(draw_list, p, p);
        } else {
            for seg in points.windows(2) {
                emit_capsule(draw_list, to_buf(seg[0]), to_buf(seg[1]));
            }
        }
    }

    // 4c. Vector path content (cached coverage masks, GPU-colored).
    if in_viewport && let ElementContent::Path(content) = &elem.content {
        paint_path(
            pc,
            content,
            local_rect,
            placed,
            tf,
            (scissor, edge_fade),
            draw_list,
        );
    }

    // 5. Optional text caret (rendered inside this node's clip)
    if let Some((cx_off, ch, ccol)) = elem.visual.caret {
        let caret_x = placed.x + cx_off * tf.scale;
        let caret_y = placed.y + (placed.h - ch * tf.scale) * 0.5;
        draw_list.push_quad_faded(
            scissor,
            edge_fade,
            QuadInstance {
                dst: [
                    caret_x * scale,
                    caret_y * scale,
                    (2.0 * eff_scale).max(1.0),
                    ch * eff_scale,
                ],
                radii: [eff_scale; 4],
                fill: ccol.to_array(),
                border: [0.0; 4],
                misc: [KIND_FILL, 0.0, 0.0, tf.opacity],
                xf: [0.0; 4],
            },
        );
    }
    if tf.is_rotated() {
        draw_list.rotate_since(own_mark, pivot.0, pivot.1, tf.rotate);
    }

    // 6. Scroll, clipping, and edge-fade setup for children
    let child_clip = if elem.visual.clip {
        Some(match clip_rect {
            Some(prev) => prev.intersect(screen_rect),
            None => screen_rect,
        })
    } else {
        clip_rect
    };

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
        }
        if elem.scrollable_x {
            content_width = max_right + layout.padding.right;
        }
    }

    // Bring requested descendants into view before painting them.
    if (elem.scrollable || elem.scrollable_x)
        && let Some(container) = elem.key
        && !interaction.scroll_into_view.is_empty()
    {
        for &(target, align) in &interaction.scroll_into_view {
            let Some(rel) = descendant_rect(tree, node_id, &elem, target) else {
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
    let child_edge_fade = if elem.visual.clip && elem.visual.radii.0.iter().any(|&r| r > 0.0) {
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
    };

    // Record semantic node info for every laid-out element (back-to-front).
    if let Some(k) = elem.key {
        pc.key_path.push(k);
    }
    if pc.record_nodes {
        let node_kind = match &elem.content {
            ElementContent::Container => NodeKind::Container,
            ElementContent::Text { text: content, .. } => NodeKind::Text(content.clone()),
            ElementContent::Image { .. } => NodeKind::Image,
            ElementContent::Polyline { .. } => NodeKind::Polyline,
            ElementContent::Path(_) => NodeKind::Path,
        };
        frame.nodes.push(NodeInfo {
            key: elem.key,
            path: pc.key_path.clone(),
            rect: screen_rect,
            rotation: tf.rotate,
            clip: clip_rect,
            kind: node_kind,
            opacity: tf.opacity,
            flags: NodeFlags {
                scrollable: elem.scrollable,
                scrollable_x: elem.scrollable_x,
                focusable: elem.focusable,
                hoverable: elem.hoverable,
                input_opaque: elem.input_opaque,
                blur: elem.visual.blur,
                captures_input: elem.captures_input,
                has_shadow: elem.visual.shadow.is_some(),
            },
        });
    }

    // Record hit entry BEFORE painting children so children sit later in the
    // vector (higher z-order when reverse-iterating).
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
        let h = elem.handlers;
        frame.hits.push(HitEntry {
            key: elem.key,
            rect: placed,
            rotation: tf.rotate,
            clip: clip_rect,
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

    // 7. Recurse into children
    let child_origin = (local_rect.x - scroll_x, local_rect.y - scroll_y);
    let child_scroll_ancestor = if elem.scrollable || elem.scrollable_x {
        elem.key
    } else {
        scroll_ancestor
    };
    for (cid, child_elem) in (0..child_count).filter_map(child_id).zip(elem.children) {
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

    // 8. Overlay scrollbar thumb when scrollable content overflows the viewport.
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
fn descendant_rect<M>(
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

/// Mask style of one path pass.
#[derive(Clone, Copy)]
enum MaskStyle<'a> {
    Fill(FillRule),
    Stroke(&'a Stroke),
}

/// Emit the fill and stroke of a path element as cached coverage masks.
fn paint_path(
    pc: &mut PaintCtx<'_>,
    content: &PathContent,
    local_rect: Rect,
    placed: Rect,
    tf: SubtreeTransform,
    regions: (Option<ScissorRect>, Option<EdgeFade>),
    draw_list: &mut DrawList,
) {
    let scale = pc.scale;
    let (k, off_x, off_y) = match content.view_box {
        Some((vw, vh)) if vw > 0.0 && vh > 0.0 => {
            let k = (local_rect.w / vw).min(local_rect.h / vh);
            (
                k,
                (local_rect.w - vw * k) * 0.5,
                (local_rect.h - vh * k) * 0.5,
            )
        }
        _ => (1.0, 0.0, 0.0),
    };
    let units_to_px = scale * tf.scale * k;
    if units_to_px <= 1e-4 || content.trim.1 <= content.trim.0 {
        return;
    }
    let origin = (
        (placed.x + off_x * tf.scale) * scale,
        (placed.y + off_y * tf.scale) * scale,
    );
    let box_px = [
        placed.x * scale,
        placed.y * scale,
        placed.w * scale,
        placed.h * scale,
    ];
    let job = PathJob {
        cut: content.cut.as_ref(),
        path: &content.path,
        trim: content.trim,
        origin,
        units_to_px,
        box_px,
        opacity: tf.opacity,
        regions,
    };
    if let Some(fill) = &content.fill {
        emit_path_mask(
            pc,
            &job,
            MaskStyle::Fill(content.fill_rule),
            fill,
            draw_list,
        );
    }
    if let Some((stroke, paint)) = &content.stroke
        && stroke.width > 0.0
    {
        emit_path_mask(pc, &job, MaskStyle::Stroke(stroke), paint, draw_list);
    }
}

/// Remove from the mask `data`, placed at `at`, whatever `other` covers along
/// with a gap `gap` wide around it.
fn cut_out(
    data: &mut [u8],
    at: zeno::Placement,
    other: &Path,
    gap: f32,
    scale: f32,
    offset: (f32, f32),
) {
    let mut cmds = Vec::new();
    other.emit(&mut cmds);
    let mut around = zeno::Stroke::new(gap * 2.0);
    around.join(zeno::Join::Round).cap(zeno::Cap::Round);
    // The shape itself, then the band around its outline.
    for style in [zeno::Style::from(zeno::Fill::NonZero), around.into()] {
        let mut mask = zeno::Mask::new(&cmds[..]);
        mask.transform(Some(zeno::Transform::scale(scale, scale)))
            .offset([offset.0, offset.1])
            .style(style);
        let (cover, over) = mask.render();
        for y in 0..at.height {
            let row = at.top + y as i32 - over.top;
            if row < 0 || row >= over.height as i32 {
                continue;
            }
            for x in 0..at.width {
                let column = at.left + x as i32 - over.left;
                if column < 0 || column >= over.width as i32 {
                    continue;
                }
                let taken = cover[(row as u32 * over.width + column as u32) as usize];
                let held = &mut data[(y * at.width + x) as usize];
                *held = (u32::from(*held) * u32::from(255 - taken) / 255) as u8;
            }
        }
    }
}

struct PathJob<'a> {
    cut: Option<&'a (Path, f32)>,
    path: &'a Path,
    trim: (f32, f32),
    /// Buffer-px position of path-space `(0, 0)`.
    origin: (f32, f32),
    units_to_px: f32,
    box_px: [f32; 4],
    opacity: f32,
    regions: (Option<ScissorRect>, Option<EdgeFade>),
}

fn emit_path_mask(
    pc: &mut PaintCtx<'_>,
    job: &PathJob<'_>,
    style: MaskStyle<'_>,
    paint: &Paint,
    draw_list: &mut DrawList,
) {
    use std::hash::Hasher;

    // Quantize scale (1/64) and subpixel phase (1/4 px) so animated moves
    // and springs reuse cached masks instead of re-rasterizing every frame.
    let s = (job.units_to_px * 64.0).round() / 64.0;
    let (bx, by) = (job.origin.0.floor(), job.origin.1.floor());
    let mut sub = (
        ((job.origin.0 - bx) * 4.0).round() / 4.0,
        ((job.origin.1 - by) * 4.0).round() / 4.0,
    );
    // Masks beyond the atlas limit rasterize smaller and stretch.
    let b = job.path.bounds();
    let stroke_pad = match style {
        MaskStyle::Stroke(st) => st.width * st.miter_limit.max(1.0),
        MaskStyle::Fill(_) => 0.0,
    };
    let est = (b.w.max(b.h) + stroke_pad + 2.0) * s;
    let limit = (MAX_PATH_MASK - 4) as f32;
    let d = if est > limit { limit / est } else { 1.0 };
    if d < 1.0 {
        sub = (0.0, 0.0);
    }
    let rs = s * d;

    let mut h = std::collections::hash_map::DefaultHasher::new();
    job.path.hash_into(&mut h);
    h.write_u32(job.trim.0.to_bits());
    h.write_u32(job.trim.1.to_bits());
    match style {
        MaskStyle::Fill(rule) => {
            h.write_u8(0);
            h.write_u8(rule as u8);
            if let Some((other, gap)) = job.cut {
                other.hash_into(&mut h);
                h.write_u32(gap.to_bits());
            }
        }
        MaskStyle::Stroke(st) => {
            h.write_u8(1);
            st.hash_into(&mut h);
        }
    }
    h.write_u32(rs.to_bits());
    h.write_u32(sub.0.to_bits());
    h.write_u32(sub.1.to_bits());
    let key = h.finish();

    let Some(slot) = pc.text.path_mask(key, || {
        let trimmed;
        let geometry = if job.trim.0 > 0.0 || job.trim.1 < 1.0 {
            trimmed = job.path.trim(job.trim.0, job.trim.1);
            &trimmed
        } else {
            job.path
        };
        if geometry.is_empty() {
            return None;
        }
        let mut cmds = Vec::new();
        geometry.emit(&mut cmds);
        let mut mask = zeno::Mask::new(&cmds[..]);
        mask.transform(Some(zeno::Transform::scale(rs, rs)))
            .offset([sub.0, sub.1]);
        match style {
            MaskStyle::Fill(rule) => {
                mask.style(match rule {
                    FillRule::NonZero => zeno::Fill::NonZero,
                    FillRule::EvenOdd => zeno::Fill::EvenOdd,
                });
            }
            MaskStyle::Stroke(st) => {
                let mut zs = zeno::Stroke::new(st.width);
                zs.cap(match st.cap {
                    LineCap::Butt => zeno::Cap::Butt,
                    LineCap::Round => zeno::Cap::Round,
                    LineCap::Square => zeno::Cap::Square,
                })
                .join(match st.join {
                    LineJoin::Miter => zeno::Join::Miter,
                    LineJoin::Round => zeno::Join::Round,
                    LineJoin::Bevel => zeno::Join::Bevel,
                })
                .miter_limit(st.miter_limit);
                if !st.dash.is_empty() && st.dash.iter().any(|&v| v > 0.0) {
                    zs.dash(&st.dash, st.dash_offset);
                }
                mask.style(zs);
            }
        }
        let (mut data, pl) = mask.render();
        if let (MaskStyle::Fill(_), Some((other, gap))) = (&style, job.cut) {
            cut_out(&mut data, pl, other, *gap, rs, sub);
        }
        Some((data, pl.width, pl.height, pl.left, pl.top))
    }) else {
        return;
    };

    let dst = [
        bx + slot.left as f32 / d,
        by + slot.top as f32 / d,
        slot.width as f32 / d,
        slot.height as f32 / d,
    ];
    let (color, kind, row) = match paint {
        Paint::Solid(c) => (c.to_array(), MASK_SOLID, 0.0),
        Paint::Gradient(g) => {
            let (mut geom, gkind) = g.geometry(job.box_px[2], job.box_px[3]);
            let (dx, dy) = (job.box_px[0] - dst[0], job.box_px[1] - dst[1]);
            geom[0] += dx;
            geom[1] += dy;
            if gkind == crate::gpu::GRADIENT_LINEAR {
                geom[2] += dx;
                geom[3] += dy;
            }
            (geom, MASK_GRADIENT_LINEAR + gkind, pc.text.gradient_ramp(g))
        }
    };
    draw_list.push_glyphs_faded(
        job.regions.0,
        job.regions.1,
        &[GlyphInstance {
            dst,
            uv: slot.uv,
            color,
            misc: [kind, job.opacity, 0.0, row],
        }],
    );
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
