//! Fills and strokes: [`Paint`], [`Gradient`], [`Stroke`].

use std::hash::Hasher;

use crate::gpu::{GRADIENT_CONIC, GRADIENT_LINEAR, GRADIENT_RADIAL};
use crate::style::Rgba;

/// One gradient color stop at `offset` (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorStop {
    pub offset: f32,
    pub color: Rgba,
}

/// Gradient geometry. Positions are fractions of the painted box
/// (`(0.0, 0.0)` = top-left, `(1.0, 1.0)` = bottom-right) and angles are
/// radians clockwise from +x, so `Linear { angle: 0.0 }` runs left → right
/// and `Linear { angle: FRAC_PI_2 }` top → bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GradientShape {
    /// CSS-style: the gradient line passes through the box centre and is
    /// just long enough for the corners to reach the end colors.
    Linear { angle: f32 },
    /// Ellipse at `center` with radii `radius` (fractions of box size);
    /// `radius = (0.5, 0.5)` touches the box edges.
    Radial {
        center: (f32, f32),
        radius: (f32, f32),
    },
    /// Sweep around `center` starting at `angle`.
    Conic { center: (f32, f32), angle: f32 },
}

/// A linear, radial or conic color gradient.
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
///     .stop(0.0, Rgba::new(0.0, 0.0, 0.0, 0.0))
///     .stop(1.0, Rgba::new(0.0, 0.0, 0.0, 0.6));
/// // Evenly spaced colors, centred spotlight.
/// let glow = Gradient::radial().colors([Rgba::WHITE, Rgba::TRANSPARENT]);
/// // Rainbow ring.
/// let hue = Gradient::conic(0.0).colors([
///     Rgba::new(1.0, 0.0, 0.0, 1.0),
///     Rgba::new(0.0, 1.0, 0.0, 1.0),
///     Rgba::new(0.0, 0.0, 1.0, 1.0),
///     Rgba::new(1.0, 0.0, 0.0, 1.0),
/// ]);
/// # let _ = (scrim, glow, hue);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub shape: GradientShape,
    pub stops: Vec<ColorStop>,
}

impl Gradient {
    /// Linear gradient along `angle` (radians clockwise from +x).
    pub fn linear(angle: f32) -> Self {
        Self {
            shape: GradientShape::Linear { angle },
            stops: Vec::new(),
        }
    }

    /// Radial gradient centred in the box, touching its edges.
    pub fn radial() -> Self {
        Self {
            shape: GradientShape::Radial {
                center: (0.5, 0.5),
                radius: (0.5, 0.5),
            },
            stops: Vec::new(),
        }
    }

    /// Conic (sweep) gradient centred in the box, starting at `angle`.
    pub fn conic(angle: f32) -> Self {
        Self {
            shape: GradientShape::Conic {
                center: (0.5, 0.5),
                angle,
            },
            stops: Vec::new(),
        }
    }

    /// Move a radial/conic centre (fractions of the box). No-op for linear.
    #[must_use]
    pub fn center(mut self, x: f32, y: f32) -> Self {
        match &mut self.shape {
            GradientShape::Radial { center, .. } | GradientShape::Conic { center, .. } => {
                *center = (x, y);
            }
            GradientShape::Linear { .. } => {}
        }
        self
    }

    /// Set radial radii (fractions of the box width / height). No-op otherwise.
    #[must_use]
    pub fn radius(mut self, rx: f32, ry: f32) -> Self {
        if let GradientShape::Radial { radius, .. } = &mut self.shape {
            *radius = (rx, ry);
        }
        self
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
        match self.shape {
            GradientShape::Linear { angle } => {
                let (s, c) = angle.sin_cos();
                let half = f32::midpoint(w * c.abs(), h * s.abs());
                let (cx, cy) = (w * 0.5, h * 0.5);
                (
                    [cx - c * half, cy - s * half, cx + c * half, cy + s * half],
                    GRADIENT_LINEAR,
                )
            }
            GradientShape::Radial { center, radius } => (
                [center.0 * w, center.1 * h, radius.0 * w, radius.1 * h],
                GRADIENT_RADIAL,
            ),
            GradientShape::Conic { center, angle } => {
                ([center.0 * w, center.1 * h, angle, 0.0], GRADIENT_CONIC)
            }
        }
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
    #[allow(clippy::many_single_char_names)]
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
            Paint::Solid(c) => Paint::Solid(Rgba::new(c.r, c.g, c.b, c.a * opacity)),
            Paint::Gradient(g) => Paint::Gradient(g.with_opacity(opacity)),
        }
    }
}

/// End-cap shape of open strokes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

/// Corner shape where stroke segments meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// Fill rule for self-intersecting / nested contours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

/// Stroke geometry (width in path units, before `view_box` scaling).
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f32,
    /// Alternating dash / gap lengths; empty = solid.
    pub dash: Vec<f32>,
    pub dash_offset: f32,
}

impl Stroke {
    pub fn new(width: f32) -> Self {
        Self {
            width,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.0,
            dash: Vec::new(),
            dash_offset: 0.0,
        }
    }

    pub(crate) fn hash_into(&self, h: &mut impl Hasher) {
        h.write_u32(self.width.to_bits());
        h.write_u8(self.cap as u8);
        h.write_u8(self.join as u8);
        h.write_u32(self.miter_limit.to_bits());
        for d in &self.dash {
            h.write_u32(d.to_bits());
        }
        h.write_u32(self.dash_offset.to_bits());
    }
}
