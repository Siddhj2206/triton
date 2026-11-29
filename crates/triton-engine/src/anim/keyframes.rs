//! Clock-driven keyframe sequences.

use std::time::Duration;

use triton_design::motion::Easing;

use super::value::Animatable;

/// How many times a [`Keyframes`] sequence plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Once,
    Times(u32),
    Forever,
}

/// Playback direction of each iteration (CSS `animation-direction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Normal,
    Reverse,
    /// Even iterations play forward, odd ones backward (ping-pong).
    Alternate,
}

/// A timed sequence of values, played by [`super::Animator::keyframes`].
///
/// Offsets are normalized `0.0..=1.0` positions in one iteration; each stop's
/// easing shapes the segment that *ends* at that stop.
///
/// ```
/// use std::time::Duration;
/// use triton_engine::anim::{Keyframes, Repeat, Direction};
/// use triton_engine::Easing;
///
/// // A heartbeat: grow, settle, rest, forever.
/// let pulse = Keyframes::new(Duration::from_millis(900), 1.0_f32)
///     .at(0.15, 1.18, Easing::EASE_OUT)
///     .at(0.35, 1.0, Easing::STANDARD)
///     .at(1.0, 1.0, Easing::Linear)
///     .repeat(Repeat::Forever);
/// assert_eq!(pulse.sample(Duration::ZERO), 1.0);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Keyframes<T> {
    stops: Vec<(f32, T, Easing)>,
    duration: Duration,
    delay: Duration,
    repeat: Repeat,
    direction: Direction,
}

impl<T: Animatable> Keyframes<T> {
    /// A sequence of one iteration lasting `duration`, starting at `initial`.
    pub fn new(duration: Duration, initial: T) -> Self {
        Self {
            stops: vec![(0.0, initial, Easing::Linear)],
            duration,
            delay: Duration::ZERO,
            repeat: Repeat::Once,
            direction: Direction::Normal,
        }
    }

    /// Add a stop at normalized `offset` reached with `easing`. Stops must be
    /// added in increasing offset order; out-of-order offsets are clamped.
    #[must_use]
    pub fn at(mut self, offset: f32, value: T, easing: Easing) -> Self {
        let last = self.stops.last().map_or(0.0, |s| s.0);
        self.stops.push((offset.clamp(last, 1.0), value, easing));
        self
    }

    #[must_use]
    pub fn repeat(mut self, repeat: Repeat) -> Self {
        self.repeat = repeat;
        self
    }

    #[must_use]
    pub fn direction(mut self, direction: Direction) -> Self {
        self.direction = direction;
        self
    }

    /// Hold the first value for `delay` before the first iteration starts.
    #[must_use]
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// Total running time, or `None` for [`Repeat::Forever`].
    pub fn total(&self) -> Option<Duration> {
        let iterations = match self.repeat {
            Repeat::Once => 1,
            Repeat::Times(n) => n.max(1),
            Repeat::Forever => return None,
        };
        Some(self.delay + self.duration * iterations)
    }

    /// Whether the sequence has finished at `elapsed` since it started.
    pub fn is_finished(&self, elapsed: Duration) -> bool {
        self.total().is_some_and(|t| elapsed >= t)
    }

    /// The value at `elapsed` since the sequence started.
    pub fn sample(&self, elapsed: Duration) -> T {
        let first = self.stops[0].1;
        if elapsed < self.delay {
            return self.sample_iteration(0, 0.0);
        }
        let d = self.duration.as_secs_f32();
        if d <= 0.0 {
            return self.stops.last().map_or(first, |s| s.1);
        }
        let t = elapsed.saturating_sub(self.delay).as_secs_f32() / d;
        let (iteration, local) = match self.repeat {
            Repeat::Forever => (t.floor() as u32, t.fract()),
            Repeat::Once | Repeat::Times(_) => {
                let n = match self.repeat {
                    Repeat::Times(n) => n.max(1),
                    _ => 1,
                };
                if t >= n as f32 {
                    (n - 1, 1.0)
                } else {
                    (t.floor() as u32, t.fract())
                }
            }
        };
        self.sample_iteration(iteration, local)
    }

    /// The value at the end of the sequence (what reduced motion shows).
    pub fn end_value(&self) -> T {
        match self.repeat {
            Repeat::Forever => self.sample_iteration(0, 0.0),
            _ => self.sample(self.total().unwrap_or_default()),
        }
    }

    fn sample_iteration(&self, iteration: u32, local: f32) -> T {
        let forward = match self.direction {
            Direction::Normal => true,
            Direction::Reverse => false,
            Direction::Alternate => iteration.is_multiple_of(2),
        };
        let p = if forward { local } else { 1.0 - local };
        self.value_at(p)
    }

    fn value_at(&self, p: f32) -> T {
        let mut prev = &self.stops[0];
        for stop in &self.stops[1..] {
            if p <= stop.0 {
                let span = stop.0 - prev.0;
                let u = if span > 0.0 { (p - prev.0) / span } else { 1.0 };
                return T::lerp(prev.1, stop.1, stop.2.eval(u));
            }
            prev = stop;
        }
        prev.1
    }
}
