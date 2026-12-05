//! What a painted frame draws: the [`DrawList`] that
//! [`layout_and_paint`](crate::ui::layout_and_paint) fills, its batches and
//! instances, and the damage rect a diff of two of them gives. Tests read it
//! to check what was drawn; the renderer that consumes it is private.

pub use crate::damage::DamageRect;
pub use crate::gpu::{
    AtlasKind, DrawBatch, DrawList, DrawMark, EdgeFade, GRADIENT_CONIC, GRADIENT_LINEAR,
    GRADIENT_RADIAL, GlyphInstance, IMAGE_CLIP_ROUNDED, IMAGE_CLIP_WAVE, ImageInstance,
    KIND_CAPSULE, KIND_FILL, KIND_SHADOW, KIND_TOP_HIGHLIGHT, KIND_WAVE, MASK_COLOR_BITMAP,
    MASK_GRADIENT_CONIC, MASK_GRADIENT_LINEAR, MASK_GRADIENT_RADIAL, MASK_SOLID, QuadInstance,
    RoundClip, ScissorRect,
};
