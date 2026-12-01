//! Core geometry, color, typography, and material styling primitives.

use triton_design::color::{Color, Scheme, Variant, over, with_alpha};
use triton_design::material::{HIGHLIGHT, Material, ShadowToken};
use triton_design::typography::{Family, TypeStyle};

/// RGBA color in straight (non-premultiplied) 0.0..=1.0 float channels.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self::new(0.0, 0.0, 0.0, 0.0);
    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::new(0.0, 0.0, 0.0, 1.0);

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn from_color(c: Color) -> Self {
        Self {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        }
    }

    pub const fn with_alpha(self, alpha: f32) -> Self {
        Self {
            a: self.a * alpha,
            ..self
        }
    }

    pub const fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    /// Composite `overlay` over `self` at `opacity`.
    pub fn over(self, overlay: Self, opacity: f32) -> Self {
        let base = Color::from_rgba(self.r, self.g, self.b, self.a);
        let top = Color::from_rgba(overlay.r, overlay.g, overlay.b, overlay.a);
        Self::from_color(over(base, top, opacity))
    }
}

impl From<Color> for Rgba {
    fn from(c: Color) -> Self {
        Self::from_color(c)
    }
}

impl From<[f32; 4]> for Rgba {
    fn from([r, g, b, a]: [f32; 4]) -> Self {
        Self { r, g, b, a }
    }
}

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

/// Edge insets (padding / margin) in logical px.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Edges {
    pub const ZERO: Self = Self::all(0.0);

    pub const fn all(v: f32) -> Self {
        Self {
            top: v,
            right: v,
            bottom: v,
            left: v,
        }
    }

    pub const fn xy(horizontal: f32, vertical: f32) -> Self {
        Self {
            top: vertical,
            right: horizontal,
            bottom: vertical,
            left: horizontal,
        }
    }

    pub const fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }
}

impl From<f32> for Edges {
    fn from(v: f32) -> Self {
        Self::all(v)
    }
}

/// Font styling for a text run.
#[must_use]
#[derive(Debug, Clone, PartialEq)]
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

    pub const fn weight(mut self, weight: u16) -> Self {
        self.weight = weight;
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

/// Drop shadow specification for SDF shadow quads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Rgba,
}

impl DropShadow {
    /// Minimum transparent gutter (`Edges`) around a caster so the drop shadow
    /// reaches zero alpha cleanly without clipping against a layer surface edge.
    #[must_use]
    pub fn gutter(self) -> Edges {
        let pad = (self.blur * 2.0 + self.spread).max(0.0);
        Edges::new(
            (pad - self.offset_y).max(0.0).ceil(),
            (pad + self.offset_x).max(0.0).ceil(),
            (pad + self.offset_y).max(0.0).ceil(),
            (pad - self.offset_x).max(0.0).ceil(),
        )
    }
}

impl From<ShadowToken> for DropShadow {
    fn from(tok: ShadowToken) -> Self {
        Self {
            offset_x: tok.x,
            offset_y: tok.y,
            blur: tok.blur,
            spread: tok.spread,
            color: Rgba::from_color(tok.color),
        }
    }
}

/// Active theme bundle passed down during view construction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub scheme: Scheme,
    pub variant: Variant,
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

impl Theme {
    pub const fn dark() -> Self {
        Self {
            scheme: Scheme::DARK,
            variant: Variant::Dark,
        }
    }

    pub const fn light() -> Self {
        Self {
            scheme: Scheme::LIGHT,
            variant: Variant::Light,
        }
    }

    /// Fill color for a Triton material (`Solid`, `Mica`, `Glass`, `Thick`).
    pub fn material_fill(&self, material: Material) -> Rgba {
        let base = match material {
            Material::Solid | Material::Mica => self.scheme.surface_container_low,
            Material::Glass | Material::Thick => self.scheme.surface_container_high,
        };
        match material.spec(self.variant) {
            Some(spec) => Rgba::from_color(with_alpha(base, spec.alpha)),
            None => Rgba::from_color(base),
        }
    }

    /// 1px inner top highlight for `Glass` and `Thick` materials.
    pub fn material_highlight(&self, material: Material) -> Option<Rgba> {
        if material.floats() {
            let alpha = match self.variant {
                Variant::Dark => HIGHLIGHT.a,
                Variant::Light => 0.55,
            };
            Some(Rgba::new(1.0, 1.0, 1.0, alpha))
        } else {
            None
        }
    }

    /// Standard subtle outer/inner hairline outline for floating surfaces.
    pub fn material_border(&self, material: Material) -> Option<Rgba> {
        if material.floats() {
            let c = match self.variant {
                Variant::Dark => Rgba::new(1.0, 1.0, 1.0, 0.08),
                Variant::Light => Rgba::new(0.0, 0.0, 0.0, 0.08),
            };
            Some(c)
        } else {
            None
        }
    }

    /// Veil fill for controls sitting on Glass or Thick Glass.
    pub fn veil(&self) -> Rgba {
        Rgba::from_color(triton_design::material::veil(self.variant))
    }

    /// Emphasized veil fill (hover / pressed).
    pub fn veil_hi(&self) -> Rgba {
        Rgba::from_color(triton_design::material::veil_hi(self.variant))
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
