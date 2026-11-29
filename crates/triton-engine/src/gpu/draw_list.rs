//! Backend-agnostic frame command buffer: instance layouts, z-ordered batches,
//! content hashing and damage diffing.

use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;

use crate::damage::DamageRect;
use crate::image::ImageId;
use crate::style::{Rect, rotated_bounds};

/// Primitive kinds for [`QuadInstance::misc`]`[0]`.
pub const KIND_FILL: f32 = 0.0;
pub const KIND_TOP_HIGHLIGHT: f32 = 1.0;
pub const KIND_SHADOW: f32 = 2.0;
pub const KIND_WAVE: f32 = 3.0;
pub const KIND_CAPSULE: f32 = 4.0;

/// Highest per-instance vertex attribute location used by any pass (`IMAGE`
/// uses locations `1..=8`; `QUAD` `1..=6`; `GLYPH` `1..=4`).
pub(super) const MAX_INSTANCE_ATTR: u32 = 8;

/// Gradient kinds for [`QuadInstance::xf`]`[2]` and mask [`GlyphInstance`]s.
pub const GRADIENT_LINEAR: f32 = 0.0;
pub const GRADIENT_RADIAL: f32 = 1.0;
pub const GRADIENT_CONIC: f32 = 2.0;

/// Glyph-pass kinds for [`GlyphInstance::misc`]`[0]`.
pub const MASK_SOLID: f32 = 0.0;
pub const MASK_COLOR_BITMAP: f32 = 1.0;
/// Coverage mask filled by a gradient ramp: `color` holds the gradient
/// geometry (quad-local buffer px) and `misc[3]` the ramp row.
pub const MASK_GRADIENT_LINEAR: f32 = 2.0;
pub const MASK_GRADIENT_RADIAL: f32 = 3.0;
pub const MASK_GRADIENT_CONIC: f32 = 4.0;

/// One SDF shape or shadow instance (24 floats, 96 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct QuadInstance {
    pub dst: [f32; 4],
    pub radii: [f32; 4],
    /// Straight RGBA fill, or the gradient geometry in quad-local buffer px
    /// when `xf[1] > 0` (linear: `[x0, y0, x1, y1]`; radial: `[cx, cy, rx,
    /// ry]`; conic: `[cx, cy, start_radians, 0]`).
    pub fill: [f32; 4],
    pub border: [f32; 4],
    /// `[kind, smoothing, border_w_or_blur, opacity]`.
    pub misc: [f32; 4],
    /// `[rotation (radians, about the dst center), gradient ramp row + 1
    /// (0 = solid fill), gradient kind, 0]`.
    pub xf: [f32; 4],
}

/// One glyph or vector-mask instance (16 floats, 64 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct GlyphInstance {
    pub dst: [f32; 4],
    pub uv: [f32; 4],
    /// Straight RGBA, or gradient geometry for `MASK_GRADIENT_*` kinds.
    pub color: [f32; 4],
    /// `[kind (MASK_*), opacity, rotation (radians, about the dst center),
    /// gradient ramp row]`.
    pub misc: [f32; 4],
}

/// Clip shape mode for [`ImageInstance::misc`]`[0]`.
pub const IMAGE_CLIP_ROUNDED: f32 = 0.0;
pub const IMAGE_CLIP_WAVE: f32 = 1.0;

/// One textured-quad image instance (32 floats, 128 bytes).
///
/// All geometry lives in physical buffer pixels; `uv0`/`uv1` are normalized
/// `[u0, v0, uw, vh]` rects into `u_tex0`/`u_tex1` so a wallpaper crossfade can
/// `Cover`-crop two differently-proportioned sources independently.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ImageInstance {
    /// Destination rect `[x, y, w, h]` in buffer px.
    pub dst: [f32; 4],
    /// Per-corner radii `[tl, tr, br, bl]` in buffer px for
    /// [`IMAGE_CLIP_ROUNDED`], or `[phase, amp, lobes, 0]` for [`IMAGE_CLIP_WAVE`].
    pub radii: [f32; 4],
    /// UV rect `[u0, v0, uw, vh]` into the batch's primary texture (`u_tex0`).
    pub uv0: [f32; 4],
    /// UV rect `[u0, v0, uw, vh]` into the crossfade texture (`u_tex1`).
    pub uv1: [f32; 4],
    /// Straight RGBA inner border color (drawn over the image edge).
    pub border: [f32; 4],
    /// `[clip mode, smoothing, border_w (buffer px), opacity]`.
    pub misc: [f32; 4],
    /// `[crossfade_t, blur, desaturate, premultiplied]`: the first three are
    /// normalized `0.0..=1.0`; `premultiplied` is `1.0` when `u_tex0` already
    /// holds premultiplied RGBA (FBO layer textures) and `0.0` for straight
    /// alpha CPU uploads.
    pub fx: [f32; 4],
    /// `[rotation (radians, about the dst center), 0, 0, 0]`.
    pub xf: [f32; 4],
}

/// Scissor rectangle in physical buffer pixels, origin top-left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScissorRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Edge-fade mask in physical buffer pixels: `rect = [x, y, w, h]`,
/// `widths = [left, right, top, bottom]`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgeFade {
    pub rect: [f32; 4],
    pub widths: [f32; 4],
}

/// A batch of primitives sharing one scissor clip rect and edge fade, preserving z-order.
#[derive(Debug, Clone)]
pub enum DrawBatch {
    Quads {
        scissor: Option<ScissorRect>,
        edge_fade: Option<EdgeFade>,
        instances: Vec<QuadInstance>,
    },
    Glyphs {
        scissor: Option<ScissorRect>,
        edge_fade: Option<EdgeFade>,
        instances: Vec<GlyphInstance>,
    },
    Images {
        image_id: ImageId,
        crossfade_to: Option<ImageId>,
        scissor: Option<ScissorRect>,
        edge_fade: Option<EdgeFade>,
        instances: Vec<ImageInstance>,
    },
    /// A subtree rasterized into an offscreen [`LayerCache`] FBO and composited
    /// as a single premultiplied textured quad at `dst`.
    CachedLayer {
        /// [`crate::ui::NodeKey`] identity; stable across frames for cache hits.
        key: u64,
        /// Offscreen texture width in physical (buffer) pixels.
        width: u32,
        /// Offscreen texture height in physical (buffer) pixels.
        height: u32,
        /// Deterministic hash of `content`; a hit composites without re-rasterizing.
        content_hash: u64,
        /// Composite destination rect `[x, y, w, h]` in physical buffer px.
        dst: [f32; 4],
        /// Opacity applied when compositing the cached texture.
        opacity: f32,
        /// Composite rotation (radians) about the `dst` center.
        rotation: f32,
        scissor: Option<ScissorRect>,
        edge_fade: Option<EdgeFade>,
        /// The subtree's own draw list (rendered into the FBO on a cache miss).
        content: Box<DrawList>,
    },
}

/// A position in a [`DrawList`] returned by [`DrawList::mark`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawMark {
    batch: usize,
    instance: usize,
}

impl DrawBatch {
    /// Number of primitives in this batch (a cached layer counts as one).
    pub fn len(&self) -> usize {
        match self {
            DrawBatch::Quads { instances, .. } => instances.len(),
            DrawBatch::Glyphs { instances, .. } => instances.len(),
            DrawBatch::Images { instances, .. } => instances.len(),
            DrawBatch::CachedLayer { .. } => 1,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Ordered command buffer of scissor-aware batches for a single surface frame.
#[derive(Debug, Default, Clone)]
pub struct DrawList {
    pub batches: Vec<DrawBatch>,
}

impl DrawList {
    pub fn clear(&mut self) {
        self.batches.clear();
    }

    pub fn push_quad(&mut self, scissor: Option<ScissorRect>, quad: QuadInstance) {
        self.push_quad_faded(scissor, None, quad);
    }

    pub fn push_quad_faded(
        &mut self,
        scissor: Option<ScissorRect>,
        edge_fade: Option<EdgeFade>,
        quad: QuadInstance,
    ) {
        if let Some(DrawBatch::Quads {
            scissor: last_sc,
            edge_fade: last_ef,
            instances,
        }) = self.batches.last_mut()
            && *last_sc == scissor
            && *last_ef == edge_fade
        {
            instances.push(quad);
            return;
        }
        self.batches.push(DrawBatch::Quads {
            scissor,
            edge_fade,
            instances: vec![quad],
        });
    }

    pub fn push_glyphs(&mut self, scissor: Option<ScissorRect>, glyphs: &[GlyphInstance]) {
        self.push_glyphs_faded(scissor, None, glyphs);
    }

    pub fn push_glyphs_faded(
        &mut self,
        scissor: Option<ScissorRect>,
        edge_fade: Option<EdgeFade>,
        glyphs: &[GlyphInstance],
    ) {
        if glyphs.is_empty() {
            return;
        }
        if let Some(DrawBatch::Glyphs {
            scissor: last_sc,
            edge_fade: last_ef,
            instances,
        }) = self.batches.last_mut()
            && *last_sc == scissor
            && *last_ef == edge_fade
        {
            instances.extend_from_slice(glyphs);
            return;
        }
        self.batches.push(DrawBatch::Glyphs {
            scissor,
            edge_fade,
            instances: glyphs.to_vec(),
        });
    }

    pub fn push_image(
        &mut self,
        image_id: ImageId,
        scissor: Option<ScissorRect>,
        image: ImageInstance,
    ) {
        self.push_image_faded(image_id, None, scissor, None, image);
    }

    pub fn push_image_faded(
        &mut self,
        image_id: ImageId,
        crossfade_to: Option<ImageId>,
        scissor: Option<ScissorRect>,
        edge_fade: Option<EdgeFade>,
        image: ImageInstance,
    ) {
        if let Some(DrawBatch::Images {
            image_id: last_id,
            crossfade_to: last_xf,
            scissor: last_sc,
            edge_fade: last_ef,
            instances,
        }) = self.batches.last_mut()
            && *last_id == image_id
            && *last_xf == crossfade_to
            && *last_sc == scissor
            && *last_ef == edge_fade
        {
            instances.push(image);
            return;
        }
        self.batches.push(DrawBatch::Images {
            image_id,
            crossfade_to,
            scissor,
            edge_fade,
            instances: vec![image],
        });
    }

    pub fn quad_count(&self) -> usize {
        self.batches
            .iter()
            .map(|b| match b {
                DrawBatch::Quads { instances, .. } => instances.len(),
                DrawBatch::Glyphs { .. }
                | DrawBatch::Images { .. }
                | DrawBatch::CachedLayer { .. } => 0,
            })
            .sum()
    }

    pub fn glyph_count(&self) -> usize {
        self.batches
            .iter()
            .map(|b| match b {
                DrawBatch::Glyphs { instances, .. } => instances.len(),
                DrawBatch::Quads { .. }
                | DrawBatch::Images { .. }
                | DrawBatch::CachedLayer { .. } => 0,
            })
            .sum()
    }

    pub fn image_count(&self) -> usize {
        self.batches
            .iter()
            .map(|b| match b {
                DrawBatch::Images { instances, .. } => instances.len(),
                DrawBatch::Quads { .. }
                | DrawBatch::Glyphs { .. }
                | DrawBatch::CachedLayer { .. } => 0,
            })
            .sum()
    }

    /// Append a cached-layer composite batch for an `Element::layer(key)` subtree.
    #[allow(clippy::too_many_arguments)]
    pub fn push_cached_layer(
        &mut self,
        key: u64,
        width: u32,
        height: u32,
        content_hash: u64,
        dst: [f32; 4],
        opacity: f32,
        scissor: Option<ScissorRect>,
        edge_fade: Option<EdgeFade>,
        content: DrawList,
    ) {
        self.batches.push(DrawBatch::CachedLayer {
            key,
            width,
            height,
            content_hash,
            dst,
            opacity,
            rotation: 0.0,
            scissor,
            edge_fade,
            content: Box::new(content),
        });
    }

    /// Number of [`DrawBatch::CachedLayer`] composite batches in this frame.
    pub fn layer_count(&self) -> usize {
        self.batches
            .iter()
            .filter(|b| matches!(b, DrawBatch::CachedLayer { .. }))
            .count()
    }

    /// Position of the next primitive pushed; pair with [`Self::rotate_since`].
    pub fn mark(&self) -> DrawMark {
        let batch = self.batches.len().saturating_sub(1);
        let instance = self.batches.last().map_or(0, DrawBatch::len);
        DrawMark { batch, instance }
    }

    /// Rotate every primitive pushed since `mark` by `radians` about the
    /// buffer-px pivot `(cx, cy)`: each primitive's center orbits the pivot and
    /// the primitive itself turns by the same angle (SDF shapes, glyphs, masks
    /// and images all stay crisp because they are evaluated in their own frame).
    pub fn rotate_since(&mut self, mark: DrawMark, cx: f32, cy: f32, radians: f32) {
        if radians.abs() <= 1e-6 {
            return;
        }
        let (s, c) = radians.sin_cos();
        let orbit = |dst: &mut [f32; 4]| {
            let (mx, my) = (dst[0] + dst[2] * 0.5 - cx, dst[1] + dst[3] * 0.5 - cy);
            let (nx, ny) = (cx + c * mx - s * my, cy + s * mx + c * my);
            dst[0] = nx - dst[2] * 0.5;
            dst[1] = ny - dst[3] * 0.5;
        };
        for (bi, batch) in self.batches.iter_mut().enumerate().skip(mark.batch) {
            let from = if bi == mark.batch { mark.instance } else { 0 };
            match batch {
                DrawBatch::Quads { instances, .. } => {
                    for q in instances.iter_mut().skip(from) {
                        orbit(&mut q.dst);
                        q.xf[0] += radians;
                    }
                }
                DrawBatch::Glyphs { instances, .. } => {
                    for g in instances.iter_mut().skip(from) {
                        orbit(&mut g.dst);
                        g.misc[2] += radians;
                    }
                }
                DrawBatch::Images { instances, .. } => {
                    for i in instances.iter_mut().skip(from) {
                        orbit(&mut i.dst);
                        i.xf[0] += radians;
                    }
                }
                DrawBatch::CachedLayer { dst, rotation, .. } => {
                    if bi > mark.batch || mark.instance == 0 {
                        orbit(dst);
                        *rotation += radians;
                    }
                }
            }
        }
    }

    /// Deterministic hash over every batch in this draw list.
    ///
    /// All floats are hashed by bit pattern (`f32::to_bits`), and nested
    /// `CachedLayer` contents fold in recursively, so two frames produce the
    /// same hash iff their visible content is bit-identical. Layer subtree
    /// `SubtreeTransform`s intentionally live *outside* the hashed `content`,
    /// so translate/scale/opacity morphs reuse the cached FBO.
    pub fn content_hash(&self) -> u64 {
        let mut h = DefaultHasher::new();
        for batch in &self.batches {
            hash_batch(&mut h, batch);
        }
        h.finish()
    }

    /// Damage bounding rect (top-left physical buffer px, padded 2px for SDF
    /// `fwidth` anti-aliasing fringe) covering everything that changed between
    /// `prev` and `self`, or `None` when the frames are identical.
    ///
    /// Matching batch kinds (equal `scissor`/`edge_fade`/image ids) are diffed
    /// instance-by-instance; any structural difference unions the bounding
    /// rects of the differing batches from both frames.
    pub fn diff_bounds(&self, prev: &DrawList) -> Option<DamageRect> {
        if self.batches.len() == prev.batches.len()
            && self
                .batches
                .iter()
                .zip(&prev.batches)
                .all(|(a, b)| batch_bit_eq(a, b))
        {
            return None;
        }
        let mut acc: Option<DamageRect> = None;
        let n = self.batches.len().max(prev.batches.len());
        for i in 0..n {
            let d = match (self.batches.get(i), prev.batches.get(i)) {
                (Some(a), Some(b)) if batches_compatible(a, b) => diff_within(a, b),
                (a, b) => union_opt(batch_bounds(a), batch_bounds(b)),
            };
            acc = union_opt(acc, d);
        }
        acc
    }
}

/// AA fringe padding (buffer px) applied around every changed primitive.
const DIFF_PAD: f32 = 2.0;

fn union_opt(a: Option<DamageRect>, b: Option<DamageRect>) -> Option<DamageRect> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.union(b)),
        (Some(_), None) => a,
        (None, Some(_)) => b,
        (None, None) => None,
    }
}

/// Bit-exact `[f32; 4]` comparison (`-0.0 != 0.0`, `NaN == NaN` by pattern).
fn f4_eq(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(x, y)| x.to_bits() == y.to_bits())
}

fn edge_fade_eq(a: Option<EdgeFade>, b: Option<EdgeFade>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => f4_eq(&x.rect, &y.rect) && f4_eq(&x.widths, &y.widths),
        (None, None) => true,
        _ => false,
    }
}

fn quad_eq(a: &QuadInstance, b: &QuadInstance) -> bool {
    f4_eq(&a.dst, &b.dst)
        && f4_eq(&a.radii, &b.radii)
        && f4_eq(&a.fill, &b.fill)
        && f4_eq(&a.border, &b.border)
        && f4_eq(&a.misc, &b.misc)
        && f4_eq(&a.xf, &b.xf)
}

fn glyph_eq(a: &GlyphInstance, b: &GlyphInstance) -> bool {
    f4_eq(&a.dst, &b.dst)
        && f4_eq(&a.uv, &b.uv)
        && f4_eq(&a.color, &b.color)
        && f4_eq(&a.misc, &b.misc)
}

fn image_eq(a: &ImageInstance, b: &ImageInstance) -> bool {
    f4_eq(&a.dst, &b.dst)
        && f4_eq(&a.radii, &b.radii)
        && f4_eq(&a.uv0, &b.uv0)
        && f4_eq(&a.uv1, &b.uv1)
        && f4_eq(&a.border, &b.border)
        && f4_eq(&a.misc, &b.misc)
        && f4_eq(&a.fx, &b.fx)
        && f4_eq(&a.xf, &b.xf)
}

fn slice_eq<T>(a: &[T], b: &[T], eq: impl Fn(&T, &T) -> bool) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| eq(x, y))
}

/// Exact float-bit equality between two batches (all fields, all instances).
fn batch_bit_eq(a: &DrawBatch, b: &DrawBatch) -> bool {
    match (a, b) {
        (
            DrawBatch::Quads {
                scissor: sa,
                edge_fade: ea,
                instances: ia,
            },
            DrawBatch::Quads {
                scissor: sb,
                edge_fade: eb,
                instances: ib,
            },
        ) => sa == sb && edge_fade_eq(*ea, *eb) && slice_eq(ia, ib, quad_eq),
        (
            DrawBatch::Glyphs {
                scissor: sa,
                edge_fade: ea,
                instances: ia,
            },
            DrawBatch::Glyphs {
                scissor: sb,
                edge_fade: eb,
                instances: ib,
            },
        ) => sa == sb && edge_fade_eq(*ea, *eb) && slice_eq(ia, ib, glyph_eq),
        (
            DrawBatch::Images {
                image_id: ida,
                crossfade_to: ca,
                scissor: sa,
                edge_fade: ea,
                instances: ia,
            },
            DrawBatch::Images {
                image_id: idb,
                crossfade_to: cb,
                scissor: sb,
                edge_fade: eb,
                instances: ib,
            },
        ) => {
            ida == idb
                && ca == cb
                && sa == sb
                && edge_fade_eq(*ea, *eb)
                && slice_eq(ia, ib, image_eq)
        }
        (
            DrawBatch::CachedLayer {
                key: ka,
                width: wa,
                height: ha,
                content_hash: cha,
                dst: da,
                opacity: oa,
                rotation: ra,
                scissor: sa,
                edge_fade: ea,
                ..
            },
            DrawBatch::CachedLayer {
                key: kb,
                width: wb,
                height: hb,
                content_hash: chb,
                dst: db,
                opacity: ob,
                rotation: rb,
                scissor: sb,
                edge_fade: eb,
                ..
            },
        ) => {
            ra.to_bits() == rb.to_bits()
                && ka == kb
                && wa == wb
                && ha == hb
                && cha == chb
                && f4_eq(da, db)
                && oa.to_bits() == ob.to_bits()
                && sa == sb
                && edge_fade_eq(*ea, *eb)
        }
        _ => false,
    }
}

/// `true` when two batches can be diffed element-by-element: same kind with
/// equal `scissor`/`edge_fade`/identity fields.
fn batches_compatible(a: &DrawBatch, b: &DrawBatch) -> bool {
    match (a, b) {
        (
            DrawBatch::Quads {
                scissor: sa,
                edge_fade: ea,
                ..
            },
            DrawBatch::Quads {
                scissor: sb,
                edge_fade: eb,
                ..
            },
        )
        | (
            DrawBatch::Glyphs {
                scissor: sa,
                edge_fade: ea,
                ..
            },
            DrawBatch::Glyphs {
                scissor: sb,
                edge_fade: eb,
                ..
            },
        ) => sa == sb && edge_fade_eq(*ea, *eb),
        (
            DrawBatch::Images {
                image_id: ida,
                crossfade_to: ca,
                scissor: sa,
                edge_fade: ea,
                ..
            },
            DrawBatch::Images {
                image_id: idb,
                crossfade_to: cb,
                scissor: sb,
                edge_fade: eb,
                ..
            },
        ) => ida == idb && ca == cb && sa == sb && edge_fade_eq(*ea, *eb),
        (
            DrawBatch::CachedLayer {
                key: ka,
                width: wa,
                height: ha,
                scissor: sa,
                edge_fade: ea,
                ..
            },
            DrawBatch::CachedLayer {
                key: kb,
                width: wb,
                height: hb,
                scissor: sb,
                edge_fade: eb,
                ..
            },
        ) => ka == kb && wa == wb && ha == hb && sa == sb && edge_fade_eq(*ea, *eb),
        _ => false,
    }
}

/// Damage rect covering one primitive `dst` clipped to `scissor`, padded 2px
/// for SDF anti-aliasing fringe.
fn prim_damage(dst: [f32; 4], rotation: f32, scissor: Option<ScissorRect>) -> DamageRect {
    let dst = if rotation.abs() > 1e-6 {
        let b = rotated_bounds(Rect::new(dst[0], dst[1], dst[2], dst[3]), rotation);
        // Rotated quads grow an AA margin in the vertex shader.
        [b.x - 1.5, b.y - 1.5, b.w + 3.0, b.h + 3.0]
    } else {
        dst
    };
    let x = (dst[0] - DIFF_PAD).floor() as i32;
    let y = (dst[1] - DIFF_PAD).floor() as i32;
    let x1 = (dst[0] + dst[2] + DIFF_PAD).ceil() as i32;
    let y1 = (dst[1] + dst[3] + DIFF_PAD).ceil() as i32;
    let r = DamageRect {
        x,
        y,
        w: (x1 - x).max(0),
        h: (y1 - y).max(0),
    };
    match scissor {
        Some(sc) => r.intersect(DamageRect {
            x: sc.x,
            y: sc.y,
            w: sc.w,
            h: sc.h,
        }),
        None => r,
    }
}

/// Union of every primitive's padded damage rect inside one batch.
fn batch_bounds(batch: Option<&DrawBatch>) -> Option<DamageRect> {
    let batch = batch?;
    let mut acc: Option<DamageRect> = None;
    let mut add = |dst: [f32; 4], rotation: f32, scissor: Option<ScissorRect>| {
        acc = union_opt(acc, Some(prim_damage(dst, rotation, scissor)));
    };
    match batch {
        DrawBatch::Quads {
            scissor, instances, ..
        } => {
            for q in instances {
                add(q.dst, q.xf[0], *scissor);
            }
        }
        DrawBatch::Glyphs {
            scissor, instances, ..
        } => {
            for g in instances {
                add(g.dst, g.misc[2], *scissor);
            }
        }
        DrawBatch::Images {
            scissor, instances, ..
        } => {
            for i in instances {
                add(i.dst, i.xf[0], *scissor);
            }
        }
        DrawBatch::CachedLayer {
            dst,
            rotation,
            scissor,
            ..
        } => add(*dst, *rotation, *scissor),
    }
    acc
}

/// Instance-level diff inside two compatible batches (union of each side's
/// padded rects for changed/added/removed instances).
#[allow(clippy::many_single_char_names)]
fn diff_instances<T>(
    scissor: Option<ScissorRect>,
    a: &[T],
    b: &[T],
    dst: impl Fn(&T) -> ([f32; 4], f32),
    eq: impl Fn(&T, &T) -> bool,
) -> Option<DamageRect> {
    let mut acc: Option<DamageRect> = None;
    for j in 0..a.len().max(b.len()) {
        match (a.get(j), b.get(j)) {
            (Some(x), Some(y)) if eq(x, y) => {}
            (x, y) => {
                for i in [x, y].into_iter().flatten() {
                    let (d, rot) = dst(i);
                    acc = union_opt(acc, Some(prim_damage(d, rot, scissor)));
                }
            }
        }
    }
    acc
}

fn diff_within(a: &DrawBatch, b: &DrawBatch) -> Option<DamageRect> {
    match (a, b) {
        (
            DrawBatch::Quads {
                scissor,
                instances: ia,
                ..
            },
            DrawBatch::Quads { instances: ib, .. },
        ) => diff_instances(*scissor, ia, ib, |q| (q.dst, q.xf[0]), quad_eq),
        (
            DrawBatch::Glyphs {
                scissor,
                instances: ia,
                ..
            },
            DrawBatch::Glyphs { instances: ib, .. },
        ) => diff_instances(*scissor, ia, ib, |g| (g.dst, g.misc[2]), glyph_eq),
        (
            DrawBatch::Images {
                scissor,
                instances: ia,
                ..
            },
            DrawBatch::Images { instances: ib, .. },
        ) => diff_instances(*scissor, ia, ib, |i| (i.dst, i.xf[0]), image_eq),
        (
            DrawBatch::CachedLayer {
                content_hash: ha,
                dst: da,
                opacity: oa,
                rotation: ra,
                scissor: sa,
                ..
            },
            DrawBatch::CachedLayer {
                content_hash: hb,
                dst: db,
                opacity: ob,
                rotation: rb,
                scissor: sb,
                ..
            },
        ) => {
            if ha == hb
                && f4_eq(da, db)
                && oa.to_bits() == ob.to_bits()
                && ra.to_bits() == rb.to_bits()
            {
                None
            } else {
                union_opt(
                    Some(prim_damage(*da, *ra, *sa)),
                    Some(prim_damage(*db, *rb, *sb)),
                )
            }
        }
        _ => None,
    }
}

fn hash_f4<H: Hasher>(h: &mut H, v: &[f32; 4]) {
    for x in v {
        h.write_u32(x.to_bits());
    }
}

fn hash_scissor<H: Hasher>(h: &mut H, scissor: Option<ScissorRect>) {
    match scissor {
        Some(sc) => {
            h.write_u8(1);
            h.write_i32(sc.x);
            h.write_i32(sc.y);
            h.write_i32(sc.w);
            h.write_i32(sc.h);
        }
        None => h.write_u8(0),
    }
}

fn hash_edge_fade<H: Hasher>(h: &mut H, edge_fade: Option<EdgeFade>) {
    match edge_fade {
        Some(ef) => {
            h.write_u8(1);
            hash_f4(h, &ef.rect);
            hash_f4(h, &ef.widths);
        }
        None => h.write_u8(0),
    }
}

fn hash_batch<H: Hasher>(h: &mut H, batch: &DrawBatch) {
    match batch {
        DrawBatch::Quads {
            scissor,
            edge_fade,
            instances,
        } => {
            h.write_u8(0);
            hash_scissor(h, *scissor);
            hash_edge_fade(h, *edge_fade);
            for q in instances {
                hash_f4(h, &q.dst);
                hash_f4(h, &q.radii);
                hash_f4(h, &q.fill);
                hash_f4(h, &q.border);
                hash_f4(h, &q.misc);
                hash_f4(h, &q.xf);
            }
        }
        DrawBatch::Glyphs {
            scissor,
            edge_fade,
            instances,
        } => {
            h.write_u8(1);
            hash_scissor(h, *scissor);
            hash_edge_fade(h, *edge_fade);
            for g in instances {
                hash_f4(h, &g.dst);
                hash_f4(h, &g.uv);
                hash_f4(h, &g.color);
                hash_f4(h, &g.misc);
            }
        }
        DrawBatch::Images {
            image_id,
            crossfade_to,
            scissor,
            edge_fade,
            instances,
        } => {
            h.write_u8(2);
            h.write_u64(image_id.0);
            h.write_u64(crossfade_to.map_or(0, |id| id.0));
            hash_scissor(h, *scissor);
            hash_edge_fade(h, *edge_fade);
            for i in instances {
                hash_f4(h, &i.dst);
                hash_f4(h, &i.radii);
                hash_f4(h, &i.uv0);
                hash_f4(h, &i.uv1);
                hash_f4(h, &i.border);
                hash_f4(h, &i.misc);
                hash_f4(h, &i.fx);
                hash_f4(h, &i.xf);
            }
        }
        DrawBatch::CachedLayer {
            key,
            width,
            height,
            content_hash,
            dst,
            opacity,
            rotation,
            scissor,
            edge_fade,
            content,
        } => {
            h.write_u8(3);
            h.write_u32(rotation.to_bits());
            h.write_u64(*key);
            h.write_u32(*width);
            h.write_u32(*height);
            h.write_u64(*content_hash);
            hash_f4(h, dst);
            h.write_u32(opacity.to_bits());
            hash_scissor(h, *scissor);
            hash_edge_fade(h, *edge_fade);
            h.write_u64(content.content_hash());
        }
    }
}
