//! Material 3 Futura, Triton's design language, as code.
//!
//! Sizes, colours, type, materials and springs are plain constants in `tokens`
//! (private; the public types re-export them). The rest is the design's rules as pure, tested code: the easing curves
//! and the standard enter, exit and reduced motions (`motion`), squircle, wave and
//! list-corner geometry (`shape`, `wave`), contrast (`color`) and when icons go
//! bold (`icon`). Every surface (shell, lock, greeter, settings) and every
//! generated theme (GTK CSS, niri rules) reads these types, so they cannot disagree.
//!
//! The crate has zero runtime dependencies and keeps no state: no renderer, no
//! widgets, no Wayland, no clock. Values that move over time (`Animated`) and
//! Wayland region shapes live in the engine.

#![forbid(unsafe_code)]

pub mod audit;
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

/// Fixed colours that do not follow the scheme.
pub use tokens::swatch;

mod tokens;
