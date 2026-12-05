//! What an element draws of its own: its shadow, its box (fill, border,
//! highlight, wave), its content (text, image, polyline, path) and a caret.

use triton_design::shape::Point;

use super::super::{Element, ElementContent, TextAlign, TextOverflow};
use super::{PaintCtx, Placement, intersect_edge_fade, rect_to_scissor};
use crate::gpu::{
    DrawList, EdgeFade, IMAGE_CLIP_ROUNDED, IMAGE_CLIP_WAVE, ImageInstance, KIND_CAPSULE,
    KIND_FILL, KIND_SHADOW, KIND_TOP_HIGHLIGHT, KIND_WAVE, QuadInstance, RoundClip,
};
use crate::image::{ImageFit, compute_contain_dst, compute_uv_rect};
use crate::style::{Rect, Rgba};
use crate::text::GlyphPen;

/// The element's own primitives, back to front. They are drawn at the
/// unrotated `placed` frame; the caller spins them about its centre.
pub(super) fn paint_own<M>(
    pc: &mut PaintCtx<'_>,
    at: &Placement,
    elem: &Element<M>,
    draw_list: &mut DrawList,
) {
    paint_shadow(at, elem, draw_list);
    paint_box(pc, at, elem, draw_list);
    if at.in_viewport() {
        match &elem.content {
            ElementContent::Container => {}
            ElementContent::Text { .. } => paint_text(pc, at, elem, draw_list),
            ElementContent::Image { .. } => paint_image(pc, at, elem, draw_list),
            ElementContent::Polyline { .. } => paint_polyline(at, elem, draw_list),
            ElementContent::Path(content) => super::path::paint_path(
                pc,
                content,
                at.local,
                at.placed,
                at.tf,
                (at.scissor, at.edge_fade),
                draw_list,
            ),
        }
    }
    paint_caret(at, elem, draw_list);
}

/// An SDF drop shadow, behind the element. A translucent fill (Glass, Thick,
/// alpha < 0.99) asks for the caster's interior cut out, so the dark shadow
/// never shows through and muddies the glass.
fn paint_shadow<M>(at: &Placement, elem: &Element<M>, draw_list: &mut DrawList) {
    let Some(sh) = elem.visual.shadow else {
        return;
    };
    let Placement {
        local: local_rect,
        placed,
        tf,
        scale,
        eff_scale,
        clip: clip_rect,
        scissor,
        edge_fade,
        ..
    } = *at;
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

/// The element's box: fill or gradient (or the hover/press fill), border,
/// top highlight or wave.
fn paint_box<M>(
    pc: &mut PaintCtx<'_>,
    at: &Placement,
    elem: &Element<M>,
    draw_list: &mut DrawList,
) {
    let Placement {
        local: local_rect,
        placed,
        tf,
        scale,
        eff_scale,
        scissor,
        edge_fade,
        ..
    } = *at;
    let (hover, press) = elem.key.map_or((0.0, 0.0), |key| {
        super::state_layer(
            pc,
            key,
            elem.visual.hover_fill.is_some(),
            elem.visual.press_fill.is_some(),
        )
    });
    // Each layer eases in over what is under it (from clear, with no fill).
    let over = |under: Option<Rgba>, layer: Option<Rgba>, t: f32| match layer {
        Some(layer) if t > 0.0 => Some(under.unwrap_or(layer.with_alpha(0.0)).lerp(layer, t)),
        _ => under,
    };
    let fill = over(elem.visual.fill, elem.visual.hover_fill, hover);
    let fill = over(fill, elem.visual.press_fill, press);

    // Image elements own their clip/border via `ImageInstance` (the textured
    // pass draws wave/rounded clips and inner borders on top of the image), so
    // a `.wave()` or `.border()` image never emits a quad that would sit over
    // or under it. An explicit `fill` still paints a shape quad behind the
    // image (e.g. a `Contain` letterbox backdrop).
    let is_image = matches!(elem.content, ElementContent::Image { .. });
    let solid_override = hover > 0.0 || press > 0.0;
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
    if has_shape && at.in_viewport() && placed.w > 0.0 && placed.h > 0.0 {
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
        // A clear fill with no gradient, border or highlight paints nothing
        // (unselected rows are `.bg(TRANSPARENT)`): leave its quad out. The
        // hit target, shadow and children are recorded apart from this, and
        // a hover or press fill fading in has alpha, so it still draws.
        let edge_alpha = if kind == KIND_TOP_HIGHLIGHT || border_w > 0.0 {
            border_arr[3]
        } else {
            0.0
        };
        if gradient.is_none() && fill_arr[3] <= 0.0 && edge_alpha <= 0.0 {
            return;
        }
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
}

/// A text leaf, ellipsized or faded where it overflows.
fn paint_text<M>(
    pc: &mut PaintCtx<'_>,
    at: &Placement,
    elem: &Element<M>,
    draw_list: &mut DrawList,
) {
    let ElementContent::Text {
        text: content,
        font,
        color,
        align,
        wrap,
        overflow,
    } = &elem.content
    else {
        return;
    };
    if content.is_empty() {
        return;
    }
    let Placement {
        local: local_rect,
        placed,
        screen: screen_rect,
        tf,
        scale,
        eff_scale,
        clip: clip_rect,
        scissor,
        edge_fade,
        ..
    } = *at;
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

/// An image leaf: one textured quad, fitted, clipped and crossfading.
fn paint_image<M>(
    pc: &mut PaintCtx<'_>,
    at: &Placement,
    elem: &Element<M>,
    draw_list: &mut DrawList,
) {
    let ElementContent::Image { id, style } = &elem.content else {
        return;
    };
    let Placement {
        local: local_rect,
        placed,
        tf,
        scale,
        eff_scale,
        scissor,
        edge_fade,
        ..
    } = *at;
    if placed.is_empty() {
        return;
    }
    let clamped_radii = elem.visual.radii.clamped(local_rect.w, local_rect.h);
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
    let revisions = [
        pc.images.revision(*id),
        style.crossfade_to.map_or(0, |to| pc.images.revision(to)),
    ];
    draw_list.push_image_faded(
        *id,
        style.crossfade_to,
        revisions,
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

/// A polyline leaf: one round-capped SDF capsule per segment.
fn paint_polyline<M>(at: &Placement, elem: &Element<M>, draw_list: &mut DrawList) {
    let ElementContent::Polyline {
        points,
        width,
        color,
    } = &elem.content
    else {
        return;
    };
    let visible = !points.is_empty() && *width > 0.0 && color.a > 0.0;
    if !visible {
        return;
    }
    let Placement {
        placed,
        tf,
        scale,
        eff_scale,
        scissor,
        edge_fade,
        ..
    } = *at;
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

/// Where `elem`'s caret is drawn, in logical surface px.
pub(super) fn caret_rect<M>(at: &Placement, elem: &Element<M>) -> Option<Rect> {
    let (cx_off, ch, _) = elem.visual.caret?;
    let Placement { placed, tf, .. } = *at;
    Some(Rect::new(
        placed.x + cx_off * tf.scale,
        placed.y + (placed.h - ch * tf.scale) * 0.5,
        2.0 * tf.scale,
        ch * tf.scale,
    ))
}

/// A text field's caret, inside the element's clip.
fn paint_caret<M>(at: &Placement, elem: &Element<M>, draw_list: &mut DrawList) {
    let Some((cx_off, ch, ccol)) = elem.visual.caret else {
        return;
    };
    let Placement {
        placed,
        tf,
        scale,
        eff_scale,
        scissor,
        edge_fade,
        ..
    } = *at;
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
