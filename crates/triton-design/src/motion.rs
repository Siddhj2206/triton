//! Springs, not durations. Spatial springs may overshoot a little; effects springs
//! never do. Reduce motion swaps both for 120 ms fades.
//!
//! Interactive state changes are springs. [`Easing`] curves and
//! [`Motion::Tween`] exist for clock-driven motion that has a natural length:
//! keyframe sequences, looping indicators, and choreographed entrances.
//!
//! Time is always an argument: nothing here reads the clock, so every curve is
//! deterministic and testable.

use std::time::{Duration, Instant};

use crate::tokens;

/// How large a button is while pressed: the touch is felt, not watched.
pub const PRESS_SCALE: f32 = crate::metric::press::SCALE;

/// A damped spring with unit mass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub stiffness: f32,
    /// 1.0 is critically damped (no overshoot); below 1.0 overshoots.
    pub damping_ratio: f32,
}

impl Spring {
    /// Position, size and shape: bar islands dropping in, panels opening.
    pub const SPATIAL_FAST: Spring = tokens::SPRING_SPATIAL_FAST;
    pub const SPATIAL: Spring = tokens::SPRING_SPATIAL_DEFAULT;
    pub const SPATIAL_SLOW: Spring = tokens::SPRING_SPATIAL_SLOW;
    /// Color and opacity.
    pub const EFFECTS_FAST: Spring = tokens::SPRING_EFFECTS_FAST;
    pub const EFFECTS: Spring = tokens::SPRING_EFFECTS_DEFAULT;
    pub const EFFECTS_SLOW: Spring = tokens::SPRING_EFFECTS_SLOW;

    /// Displacement from the target and velocity after `t` seconds, starting from
    /// displacement `x0` and velocity `v0`. Closed form, so it is exact for any `t`.
    pub fn solve(self, x0: f32, v0: f32, t: f32) -> (f32, f32) {
        let w0 = self.stiffness.max(0.0).sqrt();
        let z = self.damping_ratio.max(0.0);
        if (z - 1.0).abs() < 1e-4 {
            // Critically damped.
            let b = v0 + w0 * x0;
            let e = (-w0 * t).exp();
            let x = e * (x0 + b * t);
            (x, e * b - w0 * x)
        } else if z < 1.0 {
            let wd = w0 * (1.0 - z * z).sqrt();
            let a = z * w0;
            let b = (v0 + a * x0) / wd;
            let (s, c) = (wd * t).sin_cos();
            let e = (-a * t).exp();
            let x = e * (x0 * c + b * s);
            (x, -a * x + e * wd * (b * c - x0 * s))
        } else {
            let root = (z * z - 1.0).sqrt();
            let (r1, r2) = (-w0 * (z - root), -w0 * (z + root));
            let c1 = (v0 - r2 * x0) / (r1 - r2);
            let c2 = x0 - c1;
            let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
            (c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
        }
    }
}

/// A timing curve mapping normalized time `0..=1` to normalized progress.
///
/// Cubic Béziers follow CSS `cubic-bezier(x1, y1, x2, y2)` semantics (end points
/// pinned at `(0, 0)` and `(1, 1)`); `y` may leave `0..=1` for anticipation and
/// overshoot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Easing {
    Linear,
    CubicBezier(f32, f32, f32, f32),
    /// Material 3 "emphasized": a two-segment curve with a long, soft landing.
    Emphasized,
    /// `n` equal jumps, CSS `steps(n, end)`.
    Steps(u16),
}

impl Easing {
    /// The curve for things entering and leaving.
    pub const OUT_STRONG: Easing = Easing::CubicBezier(0.23, 1.0, 0.32, 1.0);
    pub const EASE: Easing = Easing::CubicBezier(0.25, 0.1, 0.25, 1.0);
    pub const EASE_IN: Easing = Easing::CubicBezier(0.42, 0.0, 1.0, 1.0);
    pub const EASE_OUT: Easing = Easing::CubicBezier(0.0, 0.0, 0.58, 1.0);
    pub const EASE_IN_OUT: Easing = Easing::CubicBezier(0.42, 0.0, 0.58, 1.0);
    /// Material 3 standard easing.
    pub const STANDARD: Easing = Easing::CubicBezier(0.2, 0.0, 0.0, 1.0);
    pub const STANDARD_DECELERATE: Easing = Easing::CubicBezier(0.0, 0.0, 0.0, 1.0);
    pub const STANDARD_ACCELERATE: Easing = Easing::CubicBezier(0.3, 0.0, 1.0, 1.0);
    pub const EMPHASIZED_DECELERATE: Easing = Easing::CubicBezier(0.05, 0.7, 0.1, 1.0);
    pub const EMPHASIZED_ACCELERATE: Easing = Easing::CubicBezier(0.3, 0.0, 0.8, 0.15);

    /// Progress at normalized time `t` (clamped to `0..=1`).
    pub fn eval(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::CubicBezier(x1, y1, x2, y2) => {
                cubic_y_at_x([0.0, 0.0], [x1, y1], [x2, y2], [1.0, 1.0], t)
            }
            Easing::Emphasized => {
                // M3 emphasized path: M0,0 C.05,0 .133333,.06 .166666,.4
                //                          C.208333,.82 .25,1 1,1
                const SPLIT: [f32; 2] = [0.166_666, 0.4];
                if t <= SPLIT[0] {
                    cubic_y_at_x([0.0, 0.0], [0.05, 0.0], [0.133_333, 0.06], SPLIT, t)
                } else {
                    cubic_y_at_x(SPLIT, [0.208_333, 0.82], [0.25, 1.0], [1.0, 1.0], t)
                }
            }
            Easing::Steps(n) => {
                let n = f32::from(n.max(1));
                (t * n).floor().min(n) / n
            }
        }
    }

    /// `d(progress)/d(t)` at normalized time `t` (central difference).
    pub fn slope(self, t: f32) -> f32 {
        const H: f32 = 1e-3;
        if matches!(self, Easing::Steps(_)) {
            return 0.0;
        }
        let (a, b) = ((t - H).max(0.0), (t + H).min(1.0));
        if b <= a {
            return 0.0;
        }
        (self.eval(b) - self.eval(a)) / (b - a)
    }
}

/// `y` of the cubic Bézier `p0..p3` where its (monotonic) `x` equals `x`.
fn cubic_y_at_x(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], x: f32) -> f32 {
    let bez = |t: f32, i: usize| {
        let m = 1.0 - t;
        m * m * m * p0[i] + 3.0 * m * m * t * p1[i] + 3.0 * m * t * t * p2[i] + t * t * t * p3[i]
    };
    let dx = |t: f32| {
        let m = 1.0 - t;
        3.0 * m * m * (p1[0] - p0[0])
            + 6.0 * m * t * (p2[0] - p1[0])
            + 3.0 * t * t * (p3[0] - p2[0])
    };
    if x <= p0[0] {
        return p0[1];
    }
    if x >= p3[0] {
        return p3[1];
    }
    // Newton-Raphson from a linear guess, then bisection as a safety net.
    let mut t = (x - p0[0]) / (p3[0] - p0[0]);
    for _ in 0..8 {
        let err = bez(t, 0) - x;
        if err.abs() < 1e-6 {
            return bez(t, 1);
        }
        let d = dx(t);
        if d.abs() < 1e-6 {
            break;
        }
        t = (t - err / d).clamp(0.0, 1.0);
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    t = 0.5;
    for _ in 0..32 {
        let v = bez(t, 0);
        if (v - x).abs() < 1e-6 {
            break;
        }
        if v < x {
            lo = t;
        } else {
            hi = t;
        }
        t = f32::midpoint(lo, hi);
    }
    bez(t, 1)
}

/// How a value moves to its target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Motion {
    Spring(Spring),
    /// Linear over a fixed time. What every spring becomes under reduce motion.
    Fade(Duration),
    /// A fixed-length eased transition.
    Tween {
        duration: Duration,
        easing: Easing,
    },
}

impl Motion {
    pub const REDUCED: Motion = Motion::Fade(Duration::from_millis(120));

    /// A surface arriving under the pointer: quick off the mark.
    pub const ENTER: Motion = Motion::Tween {
        duration: Duration::from_millis(160),
        easing: Easing::OUT_STRONG,
    };
    /// The same surface leaving, quicker than it came.
    pub const EXIT: Motion = Motion::Tween {
        duration: Duration::from_millis(110),
        easing: Easing::OUT_STRONG,
    };

    /// A surface a key brought up: still seen to arrive, never waited for.
    pub const KEY_ENTER: Motion = Motion::Tween {
        duration: Duration::from_millis(110),
        easing: Easing::OUT_STRONG,
    };
    pub const KEY_EXIT: Motion = Motion::Tween {
        duration: Duration::from_millis(80),
        easing: Easing::OUT_STRONG,
    };

    /// `spring`, or the 120 ms fade when the user asked for reduced motion.
    pub const fn pick(spring: Spring, reduce_motion: bool) -> Motion {
        if reduce_motion {
            Motion::REDUCED
        } else {
            Motion::Spring(spring)
        }
    }

    /// This motion, or the 120 ms fade when the user asked for reduced motion.
    #[must_use]
    pub const fn or_reduced(self, reduce_motion: bool) -> Motion {
        if reduce_motion { Motion::REDUCED } else { self }
    }
}

/// A value that moves toward a target. Retargeting mid-flight keeps the velocity, so
/// interrupted animations never jump.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Animated {
    motion: Motion,
    from: f32,
    target: f32,
    velocity: f32,
    start: Instant,
    /// Below this distance and speed (value units, per second) it is settled.
    epsilon: f32,
}

impl Animated {
    /// A value at rest. `epsilon` is the settle threshold in value units: 0.5 for
    /// pixels, 0.001 for opacity.
    pub fn new(value: f32, motion: Motion, epsilon: f32, now: Instant) -> Animated {
        Animated {
            motion,
            from: value,
            target: value,
            velocity: 0.0,
            start: now,
            epsilon,
        }
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    /// Move toward `target` from wherever the value is at `now`, keeping its speed.
    pub fn set_target(&mut self, target: f32, now: Instant) {
        if (target - self.target).abs() < f32::EPSILON {
            return;
        }
        let (value, velocity) = self.sample(now);
        self.from = value;
        self.velocity = velocity;
        self.target = target;
        self.start = now;
    }

    /// Like [`Self::set_target`], but hold the current value for `delay` before
    /// moving. A delayed start begins from rest (stagger choreography), so the
    /// value never drifts while it waits.
    pub fn set_target_delayed(&mut self, target: f32, now: Instant, delay: Duration) {
        if delay.is_zero() {
            self.set_target(target, now);
            return;
        }
        if (target - self.target).abs() < f32::EPSILON {
            return;
        }
        self.from = self.sample(now).0;
        self.velocity = 0.0;
        self.target = target;
        self.start = now + delay;
    }

    /// Restart from `value` at rest toward the current target, at `now`.
    pub fn restart_from(&mut self, value: f32, velocity: f32, now: Instant) {
        self.from = value;
        self.velocity = velocity;
        self.start = now;
    }

    /// The motion driving this value.
    pub fn motion(&self) -> Motion {
        self.motion
    }

    /// Jump to `value` with no animation.
    pub fn snap(&mut self, value: f32, now: Instant) {
        *self = Animated::new(value, self.motion, self.epsilon, now);
    }

    /// Change the motion (for example when reduce motion is toggled) without a jump.
    pub fn set_motion(&mut self, motion: Motion, now: Instant) {
        let (value, velocity) = self.sample(now);
        self.from = value;
        self.velocity = velocity;
        self.start = now;
        self.motion = motion;
    }

    pub fn value(&self, now: Instant) -> f32 {
        self.sample(now).0
    }

    pub fn velocity(&self, now: Instant) -> f32 {
        self.sample(now).1
    }

    /// Settled values need no more frames: the shell stops redrawing.
    pub fn is_settled(&self, now: Instant) -> bool {
        let (value, velocity) = self.sample(now);
        (value - self.target).abs() < self.epsilon && velocity.abs() < self.epsilon * 10.0
    }

    fn sample(&self, now: Instant) -> (f32, f32) {
        let t = now.saturating_duration_since(self.start).as_secs_f32();
        match self.motion {
            Motion::Spring(spring) => {
                let (x, v) = spring.solve(self.from - self.target, self.velocity, t);
                (self.target + x, v)
            }
            Motion::Fade(duration) => {
                let d = duration.as_secs_f32();
                if d <= 0.0 || t >= d {
                    (self.target, 0.0)
                } else {
                    let rate = (self.target - self.from) / d;
                    (self.from + rate * t, rate)
                }
            }
            Motion::Tween { duration, easing } => {
                let d = duration.as_secs_f32();
                if d <= 0.0 || t >= d {
                    (self.target, 0.0)
                } else {
                    let u = t / d;
                    let span = self.target - self.from;
                    (
                        self.from + span * easing.eval(u),
                        span * easing.slope(u) / d,
                    )
                }
            }
        }
    }
}
