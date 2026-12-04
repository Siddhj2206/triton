//! Material 3 Futura, Triton's design language, as code.
//!
//! Sizes, colours, type, materials and springs come from `tokens.json`, the token
//! file of the design canvas, via `build.rs`: to change them, edit `tokens.json` and
//! rebuild. The rest is the design's rules as pure, tested code: the easing curves
//! and the standard enter, exit and reduced motions (`motion`), squircle, wave and
//! list-corner geometry (`shape`, `wave`), contrast (`color`) and when icons go
//! bold (`icon`). Every surface (shell, lock, greeter, settings) and every
//! generated theme (GTK CSS, niri rules) reads these types, so they cannot disagree.
//!
//! The crate has zero runtime dependencies and keeps no state: no renderer, no
//! widgets, no Wayland, no clock. Values that move over time (`Animated`) and
//! Wayland region shapes live in the engine.

#![forbid(unsafe_code)]

pub mod color;
pub mod fonts;
pub mod icon;
pub mod material;
pub mod motion;
pub mod shape;
pub mod typography;
pub mod wave;

pub use color::{Color, Scheme, StateLayer, Variant};
pub use icon::{Icon, IconStyle};
pub use material::{Material, MaterialSpec, ShadowToken};
pub use motion::{Easing, Motion, Spring};
pub use shape::{Point, RADII, Radii, SIZE, SPACE, Size};
pub use typography::{Family, TypeStyle, Weight};

/// Per-component sizes in logical px, from `component` in `tokens.json`.
pub use tokens::metric;
/// Fixed colours, from `swatch` in `tokens.json`.
pub use tokens::swatch;

/// The constants generated from `tokens.json`.
mod tokens {
    use crate::color::{Color, Scheme, StateLayer};
    use crate::material::{MaterialSpec, ShadowToken};
    use crate::motion::Spring;
    use crate::shape::{Radii, Size};
    use crate::typography::{Family, TypeStyle, Weight};

    include!(concat!(env!("OUT_DIR"), "/tokens.rs"));
}
