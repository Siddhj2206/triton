//! Vector graphics: Bézier [`Path`]s, [`Paint`] (solid / [`Gradient`]) and
//! [`Stroke`] styles, rendered by the [`crate::path`] element.
//!
//! Paths rasterize on the CPU into the shared coverage-mask atlas (cached by
//! geometry + scale, so a static or merely moving/rotating/fading path costs
//! one textured quad per frame) and are colored on the GPU, including
//! gradients. Animating the geometry itself (trim, morph) re-rasterizes only
//! the changed path.

mod paint;
mod path;

pub use paint::{ColorStop, FillRule, Gradient, GradientShape, LineCap, LineJoin, Paint, Stroke};
pub use path::Path;
