//! Core geometry, color, typography, and material styling primitives.

pub use triton_design::color::Color as Rgba;
pub use triton_design::material::ShadowToken as DropShadow;
pub use triton_design::shape::Edges;
use triton_design::typography::{Family, TypeStyle, Weight};

/// Logical-pixel axis-aligned rectangle.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    /// Center below this trigger, flip above if it fits better, and keep
    /// the result inside the usable viewport, even on a tiny output.
    pub fn popover(self, size: (f32, f32), viewport: Self) -> Self {
        let w = size.0.clamp(0., viewport.w.max(0.));
        let h = size.1.clamp(0., viewport.h.max(0.));
        let x = (self.x + (self.w - w) * 0.5).round();
        let below = self.y + self.h;
        let bottom = viewport.y + viewport.h;
        let y = if below + h > bottom && self.y - viewport.y > bottom - below {
            self.y - h
        } else {
            below
        };
        Self::new(
            x.clamp(viewport.x, viewport.x + (viewport.w - w).max(0.)),
            y.clamp(viewport.y, viewport.y + (viewport.h - h).max(0.)),
            w,
            h,
        )
    }

    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn intersect(self, other: Self) -> Self {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.w).min(other.x + other.w);
        let y1 = (self.y + self.h).min(other.y + other.h);
        Self {
            x: x0,
            y: y0,
            w: (x1 - x0).max(0.0),
            h: (y1 - y0).max(0.0),
        }
    }

    pub fn is_empty(self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

/// Per-corner radii in logical px: `[top_left, top_right, bottom_right, bottom_left]`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Corners(pub [f32; 4]);

impl Corners {
    pub const ZERO: Self = Self([0.0; 4]);

    pub const fn all(r: f32) -> Self {
        Self([r, r, r, r])
    }

    pub const fn each(tl: f32, tr: f32, br: f32, bl: f32) -> Self {
        Self([tl, tr, br, bl])
    }

    /// Clamp radii to half the shortest side so pills (`RADII.full`) render cleanly.
    pub fn clamped(self, w: f32, h: f32) -> [f32; 4] {
        let max_r = (w.min(h) * 0.5).max(0.0);
        self.0.map(|r| r.clamp(0.0, max_r))
    }
}

impl From<f32> for Corners {
    fn from(r: f32) -> Self {
        Self::all(r)
    }
}

impl From<[f32; 4]> for Corners {
    fn from(r: [f32; 4]) -> Self {
        Self(r)
    }
}

/// Font styling for a text run.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontSpec {
    pub family: &'static str,
    pub size: f32,
    pub line_height: f32,
    pub weight: u16,
    /// Extra letter spacing in logical px.
    pub letter_spacing: f32,
    pub uppercase: bool,
    /// Figures of equal width (`tnum`), so a changing number does not jitter.
    pub tabular: bool,
}

impl FontSpec {
    pub const fn ui(size: f32) -> Self {
        Self {
            family: Family::Ui.name(),
            size,
            line_height: size * 1.35,
            weight: 400,
            letter_spacing: 0.0,
            uppercase: false,
            tabular: false,
        }
    }

    pub const fn display(size: f32) -> Self {
        Self {
            family: Family::Display.name(),
            size,
            line_height: size * 1.15,
            weight: 600,
            letter_spacing: 0.0,
            uppercase: false,
            tabular: false,
        }
    }

    pub const fn mono(size: f32) -> Self {
        Self {
            family: Family::Mono.name(),
            size,
            line_height: size * 1.4,
            weight: 500,
            letter_spacing: 0.0,
            uppercase: false,
            tabular: false,
        }
    }

    pub const fn from_type_style(ts: TypeStyle) -> Self {
        Self {
            family: ts.family.name(),
            size: ts.size,
            line_height: ts.line_height,
            weight: ts.weight.numeric(),
            letter_spacing: ts.tracking * ts.size,
            uppercase: ts.uppercase,
            tabular: false,
        }
    }

    /// Only shipped weights can be asked for (see [`Weight`]).
    pub const fn weight(mut self, weight: Weight) -> Self {
        self.weight = weight.numeric();
        self
    }

    pub const fn tabular(mut self) -> Self {
        self.tabular = true;
        self
    }

    pub const fn line_height(mut self, lh: f32) -> Self {
        self.line_height = lh;
        self
    }
}

impl From<TypeStyle> for FontSpec {
    fn from(ts: TypeStyle) -> Self {
        Self::from_type_style(ts)
    }
}

/// A 2D similarity transform (translate + uniform scale + rotation) plus
/// opacity, applied to a subtree during paint.
///
/// An element's own transform pivots about its layout center: scale and
/// rotation happen around the center, then the translation applies. Nested
/// transforms compose, so a rotated card rotates everything inside it.
/// Rotation is in radians, clockwise on screen (y down).
///
/// ```
/// use triton_engine::SubtreeTransform;
/// let tilt = SubtreeTransform::rotation(0.1).scaled(0.95).with_opacity(0.8);
/// assert_eq!(tilt.rotate, 0.1);
/// ```
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubtreeTransform {
    pub translate_x: f32,
    pub translate_y: f32,
    pub scale: f32,
    pub opacity: f32,
    /// Clockwise rotation in radians.
    pub rotate: f32,
    /// What `scale` holds still, as fractions of the element: `[0.5, 0.5]` is
    /// the center, `[1.0, 0.0]` the top right corner.
    pub origin: [f32; 2],
}

impl Default for SubtreeTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl SubtreeTransform {
    pub const IDENTITY: Self = Self {
        translate_x: 0.0,
        translate_y: 0.0,
        scale: 1.0,
        opacity: 1.0,
        rotate: 0.0,
        origin: [0.5, 0.5],
    };

    /// A pure translation.
    pub const fn translation(x: f32, y: f32) -> Self {
        Self {
            translate_x: x,
            translate_y: y,
            ..Self::IDENTITY
        }
    }

    /// A pure clockwise rotation (radians) about the element center.
    pub const fn rotation(radians: f32) -> Self {
        Self {
            rotate: radians,
            ..Self::IDENTITY
        }
    }

    /// A pure uniform scale about the element center.
    pub const fn scaling(scale: f32) -> Self {
        Self {
            scale,
            ..Self::IDENTITY
        }
    }

    pub const fn translated(mut self, x: f32, y: f32) -> Self {
        self.translate_x += x;
        self.translate_y += y;
        self
    }

    pub const fn scaled(mut self, scale: f32) -> Self {
        self.scale *= scale;
        self
    }

    /// Scale from this point of the element instead of its center.
    pub const fn from_origin(mut self, x: f32, y: f32) -> Self {
        self.origin = [x, y];
        self
    }

    pub const fn rotated(mut self, radians: f32) -> Self {
        self.rotate += radians;
        self
    }

    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    pub fn is_identity(&self) -> bool {
        self.translate_x.abs() < 1e-4
            && self.translate_y.abs() < 1e-4
            && (self.scale - 1.0).abs() < 1e-4
            && (self.opacity - 1.0).abs() < 1e-4
            && self.rotate.abs() < 1e-6
    }

    /// Whether this transform rotates (beyond float noise).
    pub fn is_rotated(&self) -> bool {
        self.rotate.abs() > 1e-5
    }

    /// Compose `child` inside `self`, with the child's scale and rotation
    /// pivoting about its center `(cx, cy)` (in the parent's layout space).
    pub fn compose_about(self, child: Self, cx: f32, cy: f32) -> Self {
        // child:  q   = c + s_c·R_c·(p − c) + t_c
        // parent: p'' = T_p + s_p·R_p·q
        // ⇒ s = s_p·s_c, θ = θ_p + θ_c,
        //   T = T_p + s_p·R_p·(c − s_c·R_c·c + t_c)
        let (sc, cc) = child.rotate.sin_cos();
        let rcx = child.scale * (cc * cx - sc * cy);
        let rcy = child.scale * (sc * cx + cc * cy);
        let (px, py) = (cx - rcx + child.translate_x, cy - rcy + child.translate_y);
        let (tx, ty) = self.map_point(px, py);
        Self {
            translate_x: tx,
            translate_y: ty,
            scale: self.scale * child.scale,
            opacity: (self.opacity * child.opacity).clamp(0.0, 1.0),
            rotate: self.rotate + child.rotate,
            origin: self.origin,
        }
    }

    /// Map a layout-space point to surface space.
    pub fn map_point(self, x: f32, y: f32) -> (f32, f32) {
        if self.is_rotated() {
            let (s, c) = self.rotate.sin_cos();
            (
                self.translate_x + self.scale * (c * x - s * y),
                self.translate_y + self.scale * (s * x + c * y),
            )
        } else {
            (
                self.translate_x + x * self.scale,
                self.translate_y + y * self.scale,
            )
        }
    }

    /// Map `r` to surface space *before* rotation: a rect of the scaled size
    /// centered on the mapped center. Primitives emitted inside it are then
    /// rotated by [`Self::rotate`] about its center.
    pub fn place(self, r: Rect) -> Rect {
        let (cx, cy) = self.map_point(r.x + r.w * 0.5, r.y + r.h * 0.5);
        let (w, h) = (r.w * self.scale, r.h * self.scale);
        Rect::new(cx - w * 0.5, cy - h * 0.5, w, h)
    }

    /// Axis-aligned surface-space bounds of `r` (equals [`Self::place`] when
    /// not rotated).
    pub fn map_rect(self, r: Rect) -> Rect {
        let placed = self.place(r);
        if !self.is_rotated() {
            return placed;
        }
        rotated_bounds(placed, self.rotate)
    }
}

/// Axis-aligned bounds of `r` rotated by `radians` about its center.
pub fn rotated_bounds(r: Rect, radians: f32) -> Rect {
    let (s, c) = radians.sin_cos();
    let (hw, hh) = (r.w * 0.5, r.h * 0.5);
    let ex = (c * hw).abs() + (s * hh).abs();
    let ey = (s * hw).abs() + (c * hh).abs();
    let (cx, cy) = (r.x + hw, r.y + hh);
    Rect::new(cx - ex, cy - ey, ex * 2.0, ey * 2.0)
}

#[test]
fn popover_flips_and_respects_insets() {
    let viewport = Rect::new(8., 8., 84., 84.);
    let trigger = Rect::new(85., 76., 10., 10.);
    assert_eq!(
        trigger.popover((40., 30.), viewport),
        Rect::new(52., 46., 40., 30.)
    );
    assert_eq!(trigger.popover((200., 200.), viewport), viewport);
    assert_eq!(
        Rect::new(0., 10., 10., 10.).popover((30., 30.), viewport),
        Rect::new(8., 20., 30., 30.)
    );
}
