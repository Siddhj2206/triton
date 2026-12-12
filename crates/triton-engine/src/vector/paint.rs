//! Fills and strokes: [`Paint`], [`Gradient`], [`Stroke`].

use std::hash::Hasher;

use crate::gpu::GRADIENT_LINEAR;
use crate::style::Rgba;

/// One gradient color stop at `offset` (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorStop {
    pub offset: f32,
    pub color: Rgba,
}

/// A linear color gradient.
///
/// Colors interpolate in premultiplied space (no grey fringes when fading
/// to transparent). Stops must be added in increasing offset order.
///
/// ```
/// use std::f32::consts::FRAC_PI_2;
/// use triton_engine::{Gradient, Rgba};
///
/// // Top-to-bottom scrim.
/// let scrim = Gradient::linear(FRAC_PI_2)
///     .stop(0.0, Rgba::from_rgba(0.0, 0.0, 0.0, 0.0))
///     .stop(1.0, Rgba::from_rgba(0.0, 0.0, 0.0, 0.6));
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub angle: f32,
    pub stops: Vec<ColorStop>,
}

impl Gradient {
    /// Linear gradient along `angle` (radians clockwise from +x).
    pub fn linear(angle: f32) -> Self {
        Self {
            angle,
            stops: Vec::new(),
        }
    }

    /// Add a stop.
    #[must_use]
    pub fn stop(mut self, offset: f32, color: impl Into<Rgba>) -> Self {
        let last = self.stops.last().map_or(0.0, |s| s.offset);
        self.stops.push(ColorStop {
            offset: offset.clamp(last, 1.0),
            color: color.into(),
        });
        self
    }

    /// Replace the stops with evenly spaced `colors`.
    #[must_use]
    pub fn colors(mut self, colors: impl IntoIterator<Item = Rgba>) -> Self {
        let colors: Vec<Rgba> = colors.into_iter().collect();
        let n = colors.len().saturating_sub(1).max(1) as f32;
        self.stops = colors
            .into_iter()
            .enumerate()
            .map(|(i, color)| ColorStop {
                offset: i as f32 / n,
                color,
            })
            .collect();
        self
    }

    /// Multiply every stop's alpha by `opacity`.
    #[must_use]
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        for s in &mut self.stops {
            s.color.a *= opacity;
        }
        self
    }

    /// Geometry for the GPU in px of a `w × h` box: `(geom, kind)` where
    /// `geom` follows [`crate::gpu::QuadInstance::fill`]'s gradient layout.
    pub(crate) fn geometry(&self, w: f32, h: f32) -> ([f32; 4], f32) {
        let angle = self.angle;
        let (s, c) = angle.sin_cos();
        let half = f32::midpoint(w * c.abs(), h * s.abs());
        let (cx, cy) = (w * 0.5, h * 0.5);
        (
            [cx - c * half, cy - s * half, cx + c * half, cy + s * half],
            GRADIENT_LINEAR,
        )
    }

    pub(crate) fn stops_hash(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for s in &self.stops {
            h.write_u32(s.offset.to_bits());
            for c in s.color.to_array() {
                h.write_u32(c.to_bits());
            }
        }
        h.finish()
    }

    /// Bake `width` premultiplied RGBA8 texels of this gradient's ramp.
    pub(crate) fn bake_ramp(&self, out: &mut [u8]) {
        let width = out.len() / 4;
        let premul = |c: Rgba| [c.r * c.a, c.g * c.a, c.b * c.a, c.a];
        for i in 0..width {
            let t = i as f32 / (width.saturating_sub(1).max(1)) as f32;
            let px = match self.stops.as_slice() {
                [] => [0.0; 4],
                [only] => premul(only.color),
                stops => {
                    let j = stops.partition_point(|s| s.offset < t);
                    if j == 0 {
                        premul(stops[0].color)
                    } else if j >= stops.len() {
                        premul(stops[stops.len() - 1].color)
                    } else {
                        let (a, b) = (stops[j - 1], stops[j]);
                        let span = b.offset - a.offset;
                        let f = if span > 0.0 {
                            (t - a.offset) / span
                        } else {
                            1.0
                        };
                        let (pa, pb) = (premul(a.color), premul(b.color));
                        std::array::from_fn(|k| pa[k] + (pb[k] - pa[k]) * f)
                    }
                }
            };
            for k in 0..4 {
                out[i * 4 + k] = (px[k].clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
}

/// A fill or stroke source: a solid color or a [`Gradient`].
#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    Solid(Rgba),
    Gradient(Gradient),
}

impl<T: Into<Rgba>> From<T> for Paint {
    fn from(c: T) -> Self {
        Paint::Solid(c.into())
    }
}

impl From<Gradient> for Paint {
    fn from(g: Gradient) -> Self {
        Paint::Gradient(g)
    }
}

impl Paint {
    /// Multiply alpha by `opacity`.
    #[must_use]
    pub fn with_opacity(self, opacity: f32) -> Self {
        match self {
            Paint::Solid(c) => Paint::Solid(Rgba::from_rgba(c.r, c.g, c.b, c.a * opacity)),
            Paint::Gradient(g) => Paint::Gradient(g.with_opacity(opacity)),
        }
    }
}

/// Corner shape where stroke segments meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// Stroke geometry (width in path units, before `view_box` scaling).
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub join: LineJoin,
    pub miter_limit: f32,
}

impl Stroke {
    pub fn new(width: f32) -> Self {
        Self {
            width,
            join: LineJoin::Miter,
            miter_limit: 4.0,
        }
    }

    pub(crate) fn hash_into(&self, h: &mut impl Hasher) {
        h.write_u32(self.width.to_bits());
        h.write_u8(self.join as u8);
        h.write_u32(self.miter_limit.to_bits());
    }
}
