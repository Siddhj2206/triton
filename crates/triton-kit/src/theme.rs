//! The theme a view is built with, and applying a Triton material to an
//! element. These are Material 3 Futura decisions, so they live here; the
//! engine only knows fills, highlights, borders and blur.

use triton_design::color::{STATE_LAYER, Scheme, Variant};
use triton_design::material::{self, Material};
use triton_engine::{Element, Rgba};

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
        Rgba::from_color(material.fill(&self.scheme, self.variant))
    }

    /// 1px inner top highlight for `Glass` and `Thick` materials.
    pub fn material_highlight(&self, material: Material) -> Option<Rgba> {
        material
            .floats()
            .then(|| Rgba::from_color(material::highlight(self.variant)))
    }

    /// Standard subtle outer/inner hairline outline for floating surfaces.
    pub fn material_border(&self, material: Material) -> Option<Rgba> {
        material
            .floats()
            .then(|| Rgba::from_color(material::border(self.variant)))
    }

    /// Veil fill for controls sitting on Glass or Thick Glass.
    pub fn veil(&self) -> Rgba {
        Rgba::from_color(material::veil(self.variant))
    }

    /// Emphasized veil fill (hover / pressed).
    pub fn veil_hi(&self) -> Rgba {
        Rgba::from_color(material::veil_hi(self.variant))
    }
}

/// Applying a Triton material to an [`Element`].
pub trait MaterialExt {
    /// Apply a Triton design material (`Solid`, `Mica`, `Glass`, `Thick`):
    /// its fill tint, top highlight and hairline border, and compositor blur
    /// where the material has one.
    #[must_use]
    fn material(self, material: Material, theme: &Theme) -> Self;
}

impl<M> MaterialExt for Element<M> {
    fn material(self, material: Material, theme: &Theme) -> Self {
        let mut element = self.bg(theme.material_fill(material));
        if let Some(highlight) = theme.material_highlight(material) {
            element = element.top_highlight(highlight);
        }
        if let Some(border) = theme.material_border(material) {
            element = element.border(1.0, border);
        }
        if material.spec(theme.variant).is_some() {
            element = element.blur_behind();
        }
        element
    }
}

/// The hover and press state layers of a control (M3): its `ink` laid over
/// its `fill` at [`STATE_LAYER`]'s hover and press opacities. Every clickable
/// fill in the kit and shell goes through this, so they all react alike; a
/// `fill` may be see-through (`Rgba::TRANSPARENT` for a bare control).
pub trait StateLayerExt {
    #[must_use]
    fn state_layers(self, fill: Rgba, ink: Rgba) -> Self;
}

impl<M> StateLayerExt for Element<M> {
    fn state_layers(self, fill: Rgba, ink: Rgba) -> Self {
        self.hover_bg(fill.over(ink, STATE_LAYER.hover))
            .press_bg(fill.over(ink, STATE_LAYER.press))
    }
}

/// Composable micro-interaction helpers on any [`Element`] backed by
/// [`triton_engine::Animator`]'s general `phase` and `impulse` primitives.
pub trait MotionExt: Sized {
    /// Continuously rotate this element while `active` is `true` at
    /// [`triton_design::motion::CYCLE_PERIOD`], coasting smoothly to complete
    /// its current 360° turn when `active` stops. Settles to 0 fps at rest.
    fn cycle_rotate(
        self,
        key: impl Into<triton_engine::ui::NodeKey>,
        active: bool,
        anim: &mut triton_engine::anim::Animator,
    ) -> Self;

    /// Sample an [`triton_engine::Animator::impulse`] scalar track centered at
    /// `1.0` and apply it as a uniform scale transform when moving.
    fn impulse_scale(
        self,
        key: impl Into<triton_engine::ui::NodeKey>,
        anim: &mut triton_engine::anim::Animator,
    ) -> Self;
}

impl<M> MotionExt for Element<M> {
    fn cycle_rotate(
        self,
        key: impl Into<triton_engine::ui::NodeKey>,
        active: bool,
        anim: &mut triton_engine::anim::Animator,
    ) -> Self {
        let angle = anim.phase(
            key,
            active,
            triton_design::motion::CYCLE_PERIOD,
            triton_design::motion::Spring::SPATIAL,
        ) * std::f32::consts::TAU;
        if angle.abs() > 1e-4 {
            self.transform(triton_engine::style::SubtreeTransform::rotation(angle))
        } else {
            self
        }
    }

    fn impulse_scale(
        self,
        key: impl Into<triton_engine::ui::NodeKey>,
        anim: &mut triton_engine::anim::Animator,
    ) -> Self {
        let s = anim.animate(
            key,
            1.0_f32,
            triton_design::motion::Spring::SPATIAL_EXPRESSIVE_FAST,
        );
        if (s - 1.0).abs() > 1e-4 {
            self.transform(triton_engine::style::SubtreeTransform::scaling(s))
        } else {
            self
        }
    }
}
