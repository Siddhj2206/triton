//! Backend-agnostic frame command buffer: instance layouts, z-ordered batches,
//! content hashing and damage diffing.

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
/// uses locations `1..=8`; `QUAD` `1..=6`; `GLYPH` `1..=4`); each pass has
/// its own vertex array, so none sees another's.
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
/// `widths = [left, right, top, bottom]`. `round` adds a rounded clip, its
/// own rect and corner radii (`tl, tr, br, bl`), for a `.clip()` on a
/// `.rounded()` element; zero radii leave it off.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgeFade {
    pub rect: [f32; 4],
    pub widths: [f32; 4],
    pub round: RoundClip,
}

/// A rounded clip in physical buffer pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RoundClip {
    pub rect: [f32; 4],
    pub radii: [f32; 4],
}

impl RoundClip {
    pub fn is_on(&self) -> bool {
        self.radii.iter().any(|&r| r > 0.0)
    }
}

/// Which R8 coverage atlas a [`DrawBatch::Glyphs`] samples: text glyphs, or
/// vector path masks (icons, charts), kept apart so masks that change every
/// tick never evict text. Color glyphs read the bitmap atlas either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AtlasKind {
    #[default]
    Text,
    Path,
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
        /// The coverage atlas `instances`' UVs point into.
        atlas: AtlasKind,
        instances: Vec<GlyphInstance>,
    },
    Images {
        image_id: ImageId,
        crossfade_to: Option<ImageId>,
        /// [`crate::ImageStore::revision`] of both images when drawn: new
        /// pixels under the same ids damage this batch.
        revisions: [u64; 2],
        scissor: Option<ScissorRect>,
        edge_fade: Option<EdgeFade>,
        instances: Vec<ImageInstance>,
    },
}

/// A position in a [`DrawList`] returned by [`DrawList::mark`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawMark {
    batch: usize,
    instance: usize,
}

impl DrawBatch {
    /// Number of primitives in this batch.
    pub fn len(&self) -> usize {
        match self {
            DrawBatch::Quads { instances, .. } => instances.len(),
            DrawBatch::Glyphs { instances, .. } => instances.len(),
            DrawBatch::Images { instances, .. } => instances.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The batch's own scissor clip.
    pub fn scissor(&self) -> Option<ScissorRect> {
        match self {
            DrawBatch::Quads { scissor, .. }
            | DrawBatch::Glyphs { scissor, .. }
            | DrawBatch::Images { scissor, .. } => *scissor,
        }
    }

    /// Conservative bounds of every pixel the batch can touch (the same
    /// padded, scissored rects the damage diff uses), or `None` when empty.
    pub(super) fn bounds(&self) -> Option<DamageRect> {
        batch_bounds(Some(self))
    }
}

/// Ordered command buffer of scissor-aware batches for a single surface frame.
#[derive(Debug, Default)]
pub struct DrawList {
    pub batches: Vec<DrawBatch>,
    /// Emptied instance storage from cleared batches, reused by the next
    /// frame's batches so a steady frame allocates nothing.
    pool: InstancePool,
}

/// Instance `Vec`s kept, empty, for reuse.
#[derive(Debug, Default)]
struct InstancePool {
    quads: Vec<Vec<QuadInstance>>,
    glyphs: Vec<Vec<GlyphInstance>>,
    images: Vec<Vec<ImageInstance>>,
}

impl InstancePool {
    /// No more spare `Vec`s per kind than this: a frame that once had many
    /// batches does not pin their storage forever.
    const KEEP: usize = 256;

    fn take<T>(pool: &mut Vec<Vec<T>>, first: T) -> Vec<T> {
        let mut v = pool.pop().unwrap_or_default();
        v.push(first);
        v
    }

    fn give<T>(pool: &mut Vec<Vec<T>>, mut v: Vec<T>) {
        if pool.len() < Self::KEEP && v.capacity() > 0 {
            v.clear();
            pool.push(v);
        }
    }
}

impl Clone for DrawList {
    /// The batches only: the spare storage stays with the original.
    fn clone(&self) -> Self {
        Self {
            batches: self.batches.clone(),
            pool: InstancePool::default(),
        }
    }
}

impl DrawList {
    /// Empty the list, keeping every batch's instance storage for reuse.
    pub fn clear(&mut self) {
        let pool = &mut self.pool;
        for batch in self.batches.drain(..) {
            match batch {
                DrawBatch::Quads { instances, .. } => {
                    InstancePool::give(&mut pool.quads, instances)
                }
                DrawBatch::Glyphs { instances, .. } => {
                    InstancePool::give(&mut pool.glyphs, instances);
                }
                DrawBatch::Images { instances, .. } => {
                    InstancePool::give(&mut pool.images, instances);
                }
            }
        }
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
        let instances = InstancePool::take(&mut self.pool.quads, quad);
        self.batches.push(DrawBatch::Quads {
            scissor,
            edge_fade,
            instances,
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
        self.push_masks_in(AtlasKind::Text, scissor, edge_fade, glyphs);
    }

    /// Push vector path mask instances, whose UVs point into the path atlas.
    pub fn push_path_masks_faded(
        &mut self,
        scissor: Option<ScissorRect>,
        edge_fade: Option<EdgeFade>,
        masks: &[GlyphInstance],
    ) {
        self.push_masks_in(AtlasKind::Path, scissor, edge_fade, masks);
    }

    fn push_masks_in(
        &mut self,
        atlas: AtlasKind,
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
            atlas: last_atlas,
            instances,
        }) = self.batches.last_mut()
            && *last_sc == scissor
            && *last_ef == edge_fade
            && *last_atlas == atlas
        {
            instances.extend_from_slice(glyphs);
            return;
        }
        let mut instances = self.pool.glyphs.pop().unwrap_or_default();
        instances.extend_from_slice(glyphs);
        self.batches.push(DrawBatch::Glyphs {
            scissor,
            edge_fade,
            atlas,
            instances,
        });
    }

    pub fn push_image(
        &mut self,
        image_id: ImageId,
        scissor: Option<ScissorRect>,
        image: ImageInstance,
    ) {
        self.push_image_faded(image_id, None, [0, 0], scissor, None, image);
    }

    pub fn push_image_faded(
        &mut self,
        image_id: ImageId,
        crossfade_to: Option<ImageId>,
        revisions: [u64; 2],
        scissor: Option<ScissorRect>,
        edge_fade: Option<EdgeFade>,
        image: ImageInstance,
    ) {
        if let Some(DrawBatch::Images {
            image_id: last_id,
            crossfade_to: last_xf,
            revisions: last_rev,
            scissor: last_sc,
            edge_fade: last_ef,
            instances,
        }) = self.batches.last_mut()
            && *last_id == image_id
            && *last_xf == crossfade_to
            && *last_rev == revisions
            && *last_sc == scissor
            && *last_ef == edge_fade
        {
            instances.push(image);
            return;
        }
        self.batches.push(DrawBatch::Images {
            image_id,
            crossfade_to,
            revisions,
            scissor,
            edge_fade,
            instances: InstancePool::take(&mut self.pool.images, image),
        });
    }

    pub fn quad_count(&self) -> usize {
        self.batches
            .iter()
            .map(|b| match b {
                DrawBatch::Quads { instances, .. } => instances.len(),
                DrawBatch::Glyphs { .. } | DrawBatch::Images { .. } => 0,
            })
            .sum()
    }

    pub fn glyph_count(&self) -> usize {
        self.batches
            .iter()
            .map(|b| match b {
                DrawBatch::Glyphs { instances, .. } => instances.len(),
                DrawBatch::Quads { .. } | DrawBatch::Images { .. } => 0,
            })
            .sum()
    }

    pub fn image_count(&self) -> usize {
        self.batches
            .iter()
            .map(|b| match b {
                DrawBatch::Images { instances, .. } => instances.len(),
                DrawBatch::Quads { .. } | DrawBatch::Glyphs { .. } => 0,
            })
            .sum()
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
            }
        }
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
        (Some(x), Some(y)) => {
            f4_eq(&x.rect, &y.rect)
                && f4_eq(&x.widths, &y.widths)
                && f4_eq(&x.round.rect, &y.round.rect)
                && f4_eq(&x.round.radii, &y.round.radii)
        }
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
                atlas: aa,
                instances: ia,
            },
            DrawBatch::Glyphs {
                scissor: sb,
                edge_fade: eb,
                atlas: ab,
                instances: ib,
            },
        ) => aa == ab && sa == sb && edge_fade_eq(*ea, *eb) && slice_eq(ia, ib, glyph_eq),
        (
            DrawBatch::Images {
                image_id: ida,
                crossfade_to: ca,
                revisions: ra,
                scissor: sa,
                edge_fade: ea,
                instances: ia,
            },
            DrawBatch::Images {
                image_id: idb,
                crossfade_to: cb,
                revisions: rb,
                scissor: sb,
                edge_fade: eb,
                instances: ib,
            },
        ) => {
            ida == idb
                && ca == cb
                && ra == rb
                && sa == sb
                && edge_fade_eq(*ea, *eb)
                && slice_eq(ia, ib, image_eq)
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
        ) => sa == sb && edge_fade_eq(*ea, *eb),
        (
            DrawBatch::Glyphs {
                scissor: sa,
                edge_fade: ea,
                atlas: aa,
                ..
            },
            DrawBatch::Glyphs {
                scissor: sb,
                edge_fade: eb,
                atlas: ab,
                ..
            },
        ) => aa == ab && sa == sb && edge_fade_eq(*ea, *eb),
        (
            DrawBatch::Images {
                image_id: ida,
                crossfade_to: ca,
                revisions: ra,
                scissor: sa,
                edge_fade: ea,
                ..
            },
            DrawBatch::Images {
                image_id: idb,
                crossfade_to: cb,
                revisions: rb,
                scissor: sb,
                edge_fade: eb,
                ..
            },
        ) => ida == idb && ca == cb && ra == rb && sa == sb && edge_fade_eq(*ea, *eb),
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
    }
    acc
}

/// Instance-level diff inside two compatible batches (union of each side's
/// padded rects for changed/added/removed instances).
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
        _ => None,
    }
}
