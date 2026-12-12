//! Progress and level indicators: [`wavy_progress`] (linear determinate +
//! indeterminate waiting), [`wavy_ring`] (circular countdown drain), and
//! [`level_meter`] (3-bar audio equalizer).
//!
//! All strokes are round-capped SDF capsules via [`triton_engine::polyline`]
//! over the `triton_design::wave` geometry; every animated quantity derives
//! from the [`Animator`] clock or an `Animator` spring, so `reduce_motion`
//! degrades to the standard 120ms fades and static indicators globally.

use std::f32::consts::{FRAC_PI_2, TAU};

use crate::Theme;
use crate::metric;
use triton_design::motion::Spring;
use triton_design::shape::Point;
use triton_design::wave::{
    self, CIRCULAR_AMPLITUDE_AT_34, INDETERMINATE_WAVELENGTH, LINEAR_AMPLITUDE, LINEAR_WAVELENGTH,
    TRACK_GAP,
};
use triton_engine::anim::Animator;
use triton_engine::style::{Rgba, SubtreeTransform};
use triton_engine::ui::{Element, NodeKey, box_, polyline, row};

/// The wave travels one wavelength a second (rad/s).
const PHASE_SPEED: f32 = TAU;
/// Indeterminate window: 35% of the track, crossing it every 1.6s.
const INDETERMINATE_WINDOW: f32 = 0.35;
const INDETERMINATE_PERIOD: f32 = 1.6;

/// Fill mode for [`wavy_progress`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    /// Determinate fill `0.0..=1.0`. The wave lies flat up to a tenth and
    /// from 95%.
    Determinate(f32),
    /// Waiting: a wavy window travels the track while work is pending
    /// (static gentle centered wave under `reduce_motion`).
    Indeterminate,
}

/// The two colours of an indicator and the box it is stroked in.
#[derive(Clone, Copy)]
struct Line {
    width: f32,
    height: f32,
    stroke: f32,
    active: Rgba,
    track: Rgba,
}

impl Line {
    fn new(width: f32, stroke: f32, height: f32, theme: &Theme) -> Self {
        Self {
            width,
            height: height.max(LINEAR_AMPLITUDE.mul_add(2.0, stroke + 2.0)),
            stroke,
            active: Rgba::from_color(theme.scheme.primary),
            track: Rgba::from_color(theme.scheme.secondary_container),
        }
    }

    fn root<M>(self) -> Element<M> {
        box_().w(self.width).h(self.height).clip()
    }

    fn stroked<M>(self, points: Vec<Point>, color: Rgba) -> Element<M> {
        polyline(points, self.stroke, color)
            .size(self.width, self.height)
            .absolute()
            .inset_xy(0.0, 0.0)
    }

    /// A flat run whose round ends reach exactly `from` and `to`.
    fn flat<M>(self, from: f32, to: f32, color: Rgba) -> Option<Element<M>> {
        let (a, b) = self.centres(from, to)?;
        let cy = self.height * 0.5;
        let mut points = vec![Point::new(a, cy)];
        if b > a {
            points.push(Point::new(b, cy));
        }
        Some(self.stroked(points, color))
    }

    /// The same for the active part, as a wave.
    fn wave<M>(
        self,
        from: f32,
        to: f32,
        amplitude: f32,
        wavelength: f32,
        phase: f32,
    ) -> Option<Element<M>> {
        if amplitude <= 0.01 {
            return self.flat(from, to, self.active);
        }
        let (a, b) = self.centres(from, to)?;
        // The phase is tied to the box, so a moving start does not slide the wave.
        let points = wave::wavy_line(
            Point::new(a, self.height * 0.5),
            b - a,
            amplitude,
            wavelength,
            phase + TAU * a / wavelength,
        );
        Some(self.stroked(points, self.active))
    }

    /// Stroke centres for a run showing between `from` and `to`: a dot when it
    /// is shorter than the stroke, nothing when there is no run.
    fn centres(self, from: f32, to: f32) -> Option<(f32, f32)> {
        (to - from > f32::EPSILON).then(|| {
            let a = from + self.stroke * 0.5;
            (a, (to - self.stroke * 0.5).max(a))
        })
    }

    /// The track from `from` to the end, with the dot that marks where it ends.
    fn rest<M>(self, from: f32, root: Element<M>) -> Element<M> {
        let end = self.width;
        if end - from < self.stroke {
            return root;
        }
        let root = root.child_opt(self.flat(from, end, self.track));
        let stop = end - from > self.stroke + TRACK_GAP;
        root.child_opt(
            stop.then(|| self.flat(end - self.stroke, end, self.active))
                .flatten(),
        )
    }
}

/// The wave's angle now, still under `reduce_motion`.
fn phase(anim: &Animator) -> f32 {
    if anim.reduce_motion() {
        0.0
    } else {
        anim.elapsed_secs() * PHASE_SPEED
    }
}

/// Spring the wave amplitude up or down. Does not request continuous frames on
/// its own: determinate bars and paused sliders hold a sculptural static wave
/// at rest (0fps), and only active playback or indeterminate loading drives a
/// continuous clock.
fn amplitude(key: NodeKey, visible: bool, anim: &mut Animator) -> f32 {
    let share = anim.spring(
        key.child("amplitude"),
        if visible { 1.0 } else { 0.0 },
        Spring::EFFECTS,
    );
    LINEAR_AMPLITUDE * share.clamp(0.0, 1.0)
}

/// Phase tied to a normalized `0.0..=1.0` value so the wave ripples smoothly
/// while the value changes and rests cleanly at 0fps once settled.
fn value_phase(value: f32, anim: &Animator) -> f32 {
    if anim.reduce_motion() {
        0.0
    } else {
        value * TAU * 2.0
    }
}

/// Material 3's wavy linear progress: the done part is a travelling wave in
/// `primary`, then a clear gap, then the flat `secondary_container` track with a
/// stop dot at its end. The two never overlap.
///
/// Determinate progress is spring-smoothed through `anim` (`key`-derived
/// channel). [`Progress::Indeterminate`] travels a 35% window along the track,
/// or holds a still centred wave under `reduce_motion`.
pub fn wavy_progress<M>(
    key: impl Into<NodeKey>,
    width: f32,
    stroke: f32,
    progress: Progress,
    theme: &Theme,
    anim: &mut Animator,
) -> Element<M> {
    let key = key.into();
    let line = Line::new(width, stroke, 0.0, theme);
    match progress {
        Progress::Determinate(target) => {
            let p = anim
                .spring(
                    key.child("progress"),
                    target.clamp(0.0, 1.0),
                    Spring::EFFECTS,
                )
                .clamp(0.0, 1.0);
            let waving = target > 0.1 && target < 0.95;
            let amp = amplitude(key, waving, anim);
            let head = width * p;
            let angle = value_phase(p, anim);
            let root = line
                .root()
                .child_opt(line.wave(0.0, head, amp, LINEAR_WAVELENGTH, angle));
            if p >= 1.0 - f32::EPSILON {
                root
            } else {
                // The gap opens with the first of the progress.
                let from = if head > 0.0 {
                    head.max(stroke) + head.min(TRACK_GAP)
                } else {
                    0.0
                };
                line.rest(from, root)
            }
        }
        Progress::Indeterminate => {
            anim.request_continuous_frame();
            let window = width * INDETERMINATE_WINDOW;
            let x = if anim.reduce_motion() {
                (width - window) * 0.5
            } else {
                let frac = (anim.elapsed_secs() / INDETERMINATE_PERIOD).fract();
                (width + window).mul_add(frac, -window)
            };
            let (from, to) = (x.max(0.0), (x + window).min(width));
            line.root()
                .child_opt(line.flat(0.0, from - TRACK_GAP, line.track))
                .child_opt(line.wave(
                    from,
                    to,
                    LINEAR_AMPLITUDE,
                    INDETERMINATE_WAVELENGTH,
                    phase(anim),
                ))
                .child_opt(line.flat(to + TRACK_GAP, width, line.track))
        }
    }
}

/// The wavy slider, for a position that can be dragged: the wave, a gap, an
/// upright handle, a gap and the flat track.
///
/// Material 3 Futura wave rule: the wave stays as a sculptural static wave at
/// rest (0fps) when `waving` is false (paused or held) and ripples with `value`
/// while scrubbed; when `waving` is true (actively playing media), it travels
/// smoothly along the track.
pub fn wavy_slider<M>(
    key: impl Into<NodeKey>,
    width: f32,
    stroke: f32,
    value: f32,
    waving: bool,
    theme: &Theme,
    anim: &mut Animator,
) -> Element<M> {
    let key = key.into();
    let tall = stroke * 4.0;
    let line = Line::new(width, stroke, tall, theme);
    let clamped = value.clamp(0.0, 1.0);
    let amp = amplitude(key, clamped > 0.02, anim);
    let angle = if waving && !anim.reduce_motion() {
        anim.request_continuous_frame();
        phase(anim)
    } else {
        value_phase(clamped, anim)
    };
    let handle = stroke;
    let x = (width * clamped - handle * 0.5).clamp(0.0, (width - handle).max(0.0));
    let root = line
        .root()
        .child_opt(line.wave(0.0, x - TRACK_GAP, amp, LINEAR_WAVELENGTH, angle));
    line.rest(x + handle + TRACK_GAP, root).child(
        box_()
            .size(handle, tall)
            .pill(handle)
            .bg(line.active)
            .absolute()
            .inset_xy(x, (line.height - tall) * 0.5),
    )
}

/// Points of a flat arc from `from` to `to` (radians clockwise from 12
/// o'clock): one segment a pixel.
fn arc_points(center: Point, r: f32, from: f32, to: f32) -> Vec<Point> {
    let segs = ((to - from) * r).ceil().max(1.0) as usize;
    (0..=segs)
        .map(|i| {
            let a = from + (to - from) * i as f32 / segs as f32 - FRAC_PI_2;
            Point::new(center.x + r * a.cos(), center.y + r * a.sin())
        })
        .collect()
}

/// Wavy circular countdown drain (`triton-design` `wave::wavy_ring`):
/// `progress` of a turn remains, sweeping clockwise from 12 o'clock — the
/// Power/Record/Clipboard sensitive-TTL indicator. Lobes ripple while the
/// ring is non-trivial and freeze under `reduce_motion`. The track covers only
/// the rest of the turn, a gap away from the wave at both ends.
///
/// `diameter` is the element box; the wave radius is shrunk so lobes and the
/// `stroke` cap stay inside it.
pub fn wavy_ring<M>(
    diameter: f32,
    stroke: f32,
    progress: f32,
    theme: &Theme,
    anim: &mut Animator,
) -> Element<M> {
    let center = Point::new(diameter * 0.5, diameter * 0.5);
    // wave_r + amp + stroke/2 <= diameter/2, amp = 1.1px at a 34px diameter.
    let wave_r =
        (diameter - stroke).max(0.0) * 0.5 / CIRCULAR_AMPLITUDE_AT_34.mul_add(2.0 / 17.0, 1.0);
    // Lobes ripple while the ring is non-trivial.
    if !anim.reduce_motion() && progress > f32::EPSILON && progress < 1.0 {
        anim.request_continuous_frame();
    }
    let stroked = |points, color| {
        polyline(points, stroke, color)
            .size(diameter, diameter)
            .absolute()
            .inset_xy(0.0, 0.0)
    };
    let sweep = TAU * progress.clamp(0.0, 1.0);
    // Round ends eat half a stroke each from the space between two centres.
    let gap = (TRACK_GAP + stroke) / wave_r.max(1.0);
    let (from, to) = if progress > f32::EPSILON {
        (sweep + gap, TAU - gap)
    } else {
        (0.0, TAU)
    };

    let mut root = box_().size(diameter, diameter).clip();
    if progress < 1.0 && to > from {
        root = root.child(stroked(
            arc_points(center, wave_r, from, to),
            Rgba::from_color(theme.scheme.secondary_container),
        ));
    }
    if progress > f32::EPSILON {
        root = root.child(stroked(
            wave::wavy_ring(center, wave_r * 2.0, progress, phase(anim)),
            Rgba::from_color(theme.scheme.primary),
        ));
    }
    root
}

/// Drive mode for [`level_meter`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MeterMode {
    /// Spring toward the given `0.0..=1.0` levels per bar (e.g. real capture
    /// or playback volume fed in per frame).
    Levels([f32; 3]),
    /// Free-running playback animation from the animator clock (media is
    /// playing but no per-sample levels are wired); holds three static
    /// gentle bars under `reduce_motion`.
    Playing,
}

/// 3-bar animated audio equalizer: rounded vertical `primary` bars anchored
/// to the bottom edge, heights spring-smoothed through `anim` per bar
/// (`key`-derived channels) — for the media pill's live-level indicator.
pub fn level_meter<M>(
    key: impl Into<NodeKey>,
    mode: MeterMode,
    size: (f32, f32),
    theme: &Theme,
    anim: &mut Animator,
) -> Element<M> {
    let key = key.into();
    let (w, h) = size;
    let gap = 3.0;
    let bar_w = ((w - 2.0 * gap) / 3.0).max(2.0);
    let targets = match mode {
        MeterMode::Levels(levels) => levels.map(|v| v.clamp(0.0, 1.0)),
        MeterMode::Playing if anim.reduce_motion() => [0.4, 0.65, 0.5],
        MeterMode::Playing => {
            anim.request_continuous_frame();
            let t = anim.elapsed_secs();
            [0.3, 1.0, 2.0]
                .map(|i| 0.3 + 0.55 * (0.5 + 0.5 * (t * (2.4 + i * 1.1) + i * 2.1).sin()))
        }
    };

    let fill = Rgba::from_color(theme.scheme.primary);
    row()
        .w(w)
        .h(h)
        .gap(gap)
        .items_end()
        .children(targets.iter().enumerate().map(|(i, &target)| {
            let target_h = (h * target).clamp(h * 0.15, h);
            let bh = anim.spring_px(key.child(("level bar", i)), target_h, Spring::EFFECTS);
            box_().w(bar_w).h(h).clip().child(
                box_()
                    .w(bar_w)
                    .h(h)
                    .pill(bar_w)
                    .bg(fill)
                    .transform(SubtreeTransform::translation(0.0, h - bh)),
            )
        }))
}

/// A [`wavy_ring`] that turns while something is on its way: `field.busy_share`
/// of the ring, `field.busy_turns` turns a second. Asks for frames as it turns.
pub(crate) fn turning_ring<M>(diameter: f32, theme: &Theme, anim: &mut Animator) -> Element<M> {
    // The partial ring already requests frames while motion is enabled.
    let turn = if anim.reduce_motion() {
        0.0
    } else {
        anim.elapsed_secs() * TAU * metric::field::BUSY_TURNS
    };
    wavy_ring(
        diameter,
        metric::field::BUSY_STROKE,
        metric::field::BUSY_SHARE,
        theme,
        anim,
    )
    .transform(SubtreeTransform::rotation(turn % TAU))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn busy_ring_stays_still_on_unrelated_repaints_under_reduced_motion() {
        let mut anim = Animator::new();
        let start = Instant::now();
        let theme = Theme::dark();
        anim.begin_frame(start, false);
        let _ = turning_ring::<()>(24.0, &theme, &mut anim);
        assert!(anim.is_animating());
        anim.end_frame();
        for ms in [125, 375] {
            anim.begin_frame(start + Duration::from_millis(ms), true);
            let ring = turning_ring::<()>(24.0, &theme, &mut anim);
            assert!(ring.visual.transform.rotate.abs() < f32::EPSILON);
            assert!(!anim.is_animating());
            anim.end_frame();
        }
    }
}
