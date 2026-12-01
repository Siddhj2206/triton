//! The wave: Triton's identity shape, and the wavy progress indicators.
//!
//! The wave is identity only: the launcher button, avatars, album art, swatches and
//! loading. App and file icons sit in circles. Geometry is returned as points in
//! logical px; a canvas widget strokes or fills them.

use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

use crate::shape::Point;
use crate::{metric, tokens};

/// Lobes on the wave outline.
pub const LOBES: u32 = tokens::WAVE_LOBES;

/// Wavy linear progress after Material 3: amplitude and the two wavelengths in
/// logical px, and the clear space between the wave and the track.
pub const LINEAR_AMPLITUDE: f32 = metric::wave_progress::LINEAR_AMPLITUDE;
pub const LINEAR_WAVELENGTH: f32 = metric::wave_progress::LINEAR_WAVELENGTH;
pub const INDETERMINATE_WAVELENGTH: f32 = metric::wave_progress::INDETERMINATE_WAVELENGTH;
pub const TRACK_GAP: f32 = metric::wave_progress::TRACK_GAP;
/// Wavy circular progress: amplitude at a 34 px diameter. Scales with the diameter.
pub const CIRCULAR_AMPLITUDE_AT_34: f32 = metric::wave_progress::CIRCULAR_AMPLITUDE_AT_34;

/// The wave outline in its 100 × 100 design box, parsed once from the tokens.
fn unit_outline() -> &'static [Point] {
    static OUTLINE: OnceLock<Vec<Point>> = OnceLock::new();
    OUTLINE.get_or_init(|| parse_polyline(tokens::WAVE_PATH))
}

/// Parses the `M x,y L x,y ... Z` polyline the tokens use.
fn parse_polyline(path: &str) -> Vec<Point> {
    path.split(['M', 'L', 'Z'])
        .filter_map(|seg| {
            let (x, y) = seg.trim().split_once(',')?;
            Some(Point::new(x.trim().parse().ok()?, y.trim().parse().ok()?))
        })
        .collect()
}

/// The closed wave outline scaled to a `size` × `size` box at `origin`.
pub fn outline(origin: Point, size: f32) -> Vec<Point> {
    let k = size / 100.0;
    unit_outline()
        .iter()
        .map(|p| Point::new(origin.x + p.x * k, origin.y + p.y * k))
        .collect()
}

/// A sine stroke from `start` running `length` px to the right, centred on
/// `start.y`. `phase` (radians) is the angle at `start`; moving it animates the
/// wave. A zero `amplitude` gives a straight line.
pub fn wavy_line(
    start: Point,
    length: f32,
    amplitude: f32,
    wavelength: f32,
    phase: f32,
) -> Vec<Point> {
    let length = length.max(0.0);
    // Two samples per px is smooth at any scale the shell uses.
    let steps = (length * 2.0).ceil().max(1.0) as usize;
    (0..=steps)
        .map(|i| {
            let x = length * i as f32 / steps as f32;
            let y = amplitude * (TAU * x / wavelength + phase).sin();
            Point::new(start.x + x, start.y + y)
        })
        .collect()
}

/// Wavy circular progress around `center`, starting at 12 o'clock and going
/// clockwise for `progress` of a turn, with [`LOBES`] lobes per full turn.
pub fn wavy_ring(center: Point, diameter: f32, progress: f32, phase: f32) -> Vec<Point> {
    let r = diameter / 2.0;
    let amp = CIRCULAR_AMPLITUDE_AT_34 * diameter / 34.0;
    let sweep = TAU * progress.clamp(0.0, 1.0);
    let steps = (sweep * r).ceil().max(1.0) as usize;
    (0..=steps)
        .map(|i| {
            let a = sweep * i as f32 / steps as f32;
            let rr = r + amp * (LOBES as f32 * a + phase).sin();
            let theta = a - PI / 2.0;
            Point::new(center.x + rr * theta.cos(), center.y + rr * theta.sin())
        })
        .collect()
}
