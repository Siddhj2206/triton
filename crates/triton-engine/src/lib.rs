//! `triton-engine`: Triton's owned Wayland + GLES3 UI toolkit.
//!
//! Architecture:
//! - `platform`: SCTK 0.21 + calloop + dynamic EGL/`wl_egl` multi-surface layer-shell host.
//! - `gpu`: GLES3 (`glow`) SDF uber-quad renderer (smooth corners, per-corner radii,
//!   inner borders, Glass 1px top highlight, soft drop shadows, scissor clipping, premultiplied alpha)
//!   plus instanced glyph rendering and `EGL_BUFFER_AGE_KHR` partial damage.
//! - `text`: `cosmic-text` + `swash` shaping and resettable/LRU shelf glyph atlas.
//! - [`ui`]: 100% safe declarative element builder API (`col`, `row`, `box_`, `text`, `icon`,
//!   `image`, `path`) backed by a retained Taffy layout tree, automatic (rotation-aware)
//!   hit-testing, hover/press/drag/focus/scroll, blur-region reporting, and a subtree transform
//!   stack (translate, scale, rotate, opacity).
//! - [`anim`]: springs, cubic-Bézier tweens, delays/stagger, presence, keyframes, clocks and
//!   shakes over any [`Animatable`] value.
//! - [`vector`]: Bézier [`Path`]s (SVG data, trim, morph, motion along a path) and
//!   linear / radial / conic [`Gradient`]s, rasterized into cached coverage masks.
//!
//! `unsafe` is FFI only, each module allowing it on its own: `platform/egl.rs` and
//! `platform/wl_egl.rs` (EGL and `wl_egl_window`), `platform/memory.rs` (glibc's allocator knobs), `gpu/mod.rs` and `gpu/offscreen.rs`
//! (GL calls, and the instance structs handed to GL as bytes), and `text/mod.rs` and
//! `text/ramp.rs` (atlas texture uploads). Everything else is safe.
//!
//! `platform`, `gpu`, `text`, `damage` and `timer` are private: the runtime is
//! reached through [`run`] and [`ShellApp`], text through [`TextEngine`], and
//! what a frame draws through [`draw`], for tests.
//!
//! **Start with `crates/triton-engine/GUIDE.md`** (compiled as doctests) for usage.
//!
//! Styled Material 3 Futura components live in `triton-kit`, keeping `triton-engine`
//! strictly shell-agnostic.
//!
//! ## Subtree transform design
//! Animated panels apply a hierarchical [`style::SubtreeTransform`] (translate + scale + rotate + opacity)
//! directly during quad/glyph emission, with glyph rasterization scale quantized to `0.125` steps
//! and positions computed at true floating-point scale. This keeps SDF corners, borders, and text
//! razor-sharp at arbitrary fractional display scales (e.g. 1.75×) without allocating per-panel
//! offscreen FBOs or thrashing the glyph atlas, while the resettable shelf atlas guarantees bounded
//! VRAM across long-running sessions.

// Compile and run every example in the engine guide as a doctest so the
// guide can never drift from the API.
#[cfg(doctest)]
#[doc = include_str!("../GUIDE.md")]
pub struct EngineGuide;

pub mod anim;
pub mod audit;
mod damage;
pub mod draw;
pub mod error;
mod gpu;
pub mod headless;
pub mod image;
mod platform;
pub mod style;
mod text;
mod timer;
pub mod ui;
pub mod vector;

pub use anim::{Animatable, Animator, Direction, Keyframes, Presence, Repeat, Transition};
pub use error::EngineError;
pub use headless::{
    CompositeLayer, HeadlessRenderer, HeadlessSession, Script, ScriptEvent, ScriptEventKind,
    ScriptOutcome, ScriptTarget, composite_surfaces, encode_png, place_surface, write_png,
};
pub use image::{ImageData, ImageFit, ImageId, ImageStore, ImageStyle};
pub use platform::memory::{trim_allocator, tune_allocator};
pub use platform::{
    AppCommand, EventReceiver, EventSender, OutputInfo, Placement, SessionLockEvent, ShellApp,
    SurfaceAnchor, SurfaceKeyboard, SurfaceKind, SurfaceLayer, SurfaceMargin, SurfaceMetrics,
    SurfaceSize, SurfaceSpec, ViewContext, WindowSpec, event_channel, run, run_with_events,
};
pub use style::{Corners, DropShadow, Edges, FontSpec, Rect, Rgba, SubtreeTransform};
pub use text::TextEngine;
pub use triton_design::motion::{Easing, Motion, Spring};
pub use ui::{
    BlurRect, BuiltFrame, Chord, DragEvent, DragPhase, Element, InputEvent, InteractionState, Key,
    LayoutTree, Modifiers, NodeFlags, NodeInfo, NodeKey, NodeKind, PathContent, PointerButton,
    ScrollAlign, ScrollDelta, ScrollUpdate, ScrollbarStyle, TextAlign, TextOverflow, box_, col,
    icon, image, measure_tree, path, polyline, row, text,
};
pub use vector::{
    ColorStop, FillRule, Gradient, GradientShape, LineCap, LineJoin, Paint, Path, Stroke,
};
