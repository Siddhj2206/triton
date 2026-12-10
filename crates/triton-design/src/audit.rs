//! Material 3 Futura audit thresholds and policy constants.
//!
//! Single source of truth consumed by Tier 1 token tests (`triton-design`) and
//! Tier 2 frame analyzers (`triton-engine::audit`, `triton` surface audits).
//! Zero runtime dependencies.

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

/// Connected button group (`segmented`) selection ceilings.
pub const MAX_SEGMENTED_OPTIONS: usize = 5;
pub const MIN_SEGMENT_WIDTH: f32 = 44.0;

/// Minimum pointer hit-target edges for interactive controls.
pub const MIN_HIT_LONG_EDGE: f32 = SIZE.hit_min;
pub const MIN_HIT_SHORT_EDGE: f32 = SIZE.switch.1;

/// Horizontal gap ceiling when detecting loose horizontal rows of selection
/// chips that should be a connected button group.
pub const CHIP_RUN_MAX_GAP: f32 = 16.0;

/// Thresholds for detecting unwrapped long text inside a tall clipped container
/// (e.g. a preview stage or card body missing `.text_wrap()`).
pub const UNWRAPPED_TEXT_MIN_CHARS: usize = 90;
pub const SINGLE_LINE_MAX_HEIGHT: f32 = 24.0;
pub const TALL_CONTAINER_MIN_HEIGHT: f32 = 120.0;
pub const TALL_CONTAINER_MIN_WIDTH: f32 = 180.0;

/// Minimum X and Y intersection (in logical px) before two visible text nodes
/// in the same clip context are flagged as overlapping.
pub const TEXT_OVERLAP_MIN_PX: f32 = 4.0;
