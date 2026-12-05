//! One value moving toward a target under a design [`Motion`].

use std::time::{Duration, Instant};

use triton_design::motion::Motion;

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
        if now < self.start {
            self.motion = motion;
            return;
        }
        let (value, velocity) = self.sample(now);
        self.from = value;
        self.velocity = velocity;
        self.start = now;
        self.motion = motion;
    }

    /// Drop any pending start delay so the motion begins at `now`.
    pub fn clear_delay(&mut self, now: Instant) {
        if now < self.start {
            self.start = now;
        }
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
