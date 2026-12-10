//! Triton HIG audit thresholds and physics constants.
//!
//! Single source of truth consumed by token-law tests (`triton-design`) and
//! universal frame checks (`triton-engine::audit`). Zero runtime dependencies.
//!
//! Keep this file limited to universal accessibility and physics laws (see the
//! 4-gate admission rule in `docs/hig/audit.md`).

use std::time::Duration;

use crate::shape::SIZE;

/// Minimum WCAG contrast ratio for foreground text over its container (AA).
pub const MIN_TEXT_CONTRAST: f32 = 4.5;
/// Minimum WCAG contrast ratio for non-text UI controls, borders, and tracks.
pub const MIN_NON_TEXT_CONTRAST: f32 = 3.0;

/// Smallest legible UI font size on desktop, in logical px.
pub const MIN_FONT_SIZE: f32 = 11.0;
/// Minimum OpenType weight (no ultra-thin weights on desktop UI).
pub const MIN_FONT_WEIGHT: u16 = 400;
/// Display/headline sizes at or above this threshold require negative tracking
/// and tight relative line-height (`<= DISPLAY_MAX_LEADING_RATIO`).
pub const DISPLAY_TRACKING_MIN_SIZE: f32 = 18.0;
pub const DISPLAY_MAX_LEADING_RATIO: f32 = 1.25;
/// Small sizes at or below this threshold (and uppercase labels) require
/// positive tracking.
pub const SMALL_TRACKING_MAX_SIZE: f32 = 11.0;
/// Comfortable relative line-height range for body copy.
pub const BODY_LEADING_MIN: f32 = 1.30;
pub const BODY_LEADING_MAX: f32 = 1.50;

/// Motion budget ceilings.
pub const MAX_UI_TWEEN: Duration = Duration::from_millis(300);
pub const MAX_REDUCED_FADE: Duration = Duration::from_millis(150);
pub const PRESS_SCALE_MIN: f32 = 0.95;
pub const PRESS_SCALE_MAX: f32 = 0.98;
pub const SPATIAL_DAMPING_MIN: f32 = 0.78;
pub const SPATIAL_DAMPING_MAX: f32 = 1.0;

/// Minimum pointer hit-target edges for interactive controls.
pub const MIN_HIT_LONG_EDGE: f32 = SIZE.hit_min;
pub const MIN_HIT_SHORT_EDGE: f32 = SIZE.switch.1;

/// Minimum X and Y intersection (in logical px) before two visible text nodes
/// in the same clip context are flagged as overlapping.
pub const TEXT_OVERLAP_MIN_PX: f32 = 4.0;
