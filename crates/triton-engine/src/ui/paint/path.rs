//! Path elements: fill and stroke rasterized into cached coverage masks.

use super::super::PathContent;
use super::PaintCtx;
use crate::gpu::{
    DrawList, EdgeFade, GlyphInstance, MASK_GRADIENT_LINEAR, MASK_SOLID, ScissorRect,
};
use crate::style::{Rect, SubtreeTransform};
use crate::text::MAX_PATH_MASK;
use crate::vector::{FillRule, LineCap, LineJoin, Paint, Path, Stroke};

/// Mask style of one path pass.
#[derive(Clone, Copy)]
enum MaskStyle<'a> {
    Fill(FillRule),
    Stroke(&'a Stroke),
}

/// Emit the fill and stroke of a path element as cached coverage masks.
pub(super) fn paint_path(
    pc: &mut PaintCtx<'_>,
    content: &PathContent,
    local_rect: Rect,
    placed: Rect,
    tf: SubtreeTransform,
    regions: (Option<ScissorRect>, Option<EdgeFade>),
    draw_list: &mut DrawList,
) {
    let scale = pc.scale;
    // A stretched canvas is scaled into the box before rasterizing, so its
    // strokes keep their width.
    let stretched = match content.view_box {
        Some((vw, vh)) if content.stretch && vw > 0.0 && vh > 0.0 => {
            let (sx, sy) = (local_rect.w / vw, local_rect.h / vh);
            let cut = content
                .cut
                .as_ref()
                .map(|(other, gap)| (other.scaled(sx, sy), *gap));
            Some((content.path.scaled(sx, sy), cut))
        }
        _ => None,
    };
    let (path, cut) = match &stretched {
        Some((path, cut)) => (path, cut.as_ref()),
        None => (&content.path, content.cut.as_ref()),
    };
    let (k, off_x, off_y) = match content.view_box {
        _ if stretched.is_some() => (1.0, 0.0, 0.0),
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
        cut,
        path,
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
    draw_list.push_path_masks_faded(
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
