//! Enter and exit motion.
//!
//! A surface that comes and goes is [`triton_engine::SurfaceSpec::lingering`]
//! and takes its progress from [`surface`]. A toast leaves a surface that
//! stays, so the inbox has to know when it has gone: it owns a [`Presence`].

use std::time::{Duration, Instant};

use triton_design::motion::{Animated, Motion, Spring};
use triton_engine::ViewContext;

/// Re-check cadence while an exit morph is in flight.
pub(crate) const REAP_INTERVAL: Duration = Duration::from_millis(100);

/// Settle epsilon for the presence channel (dimensionless `0.0..=1.0`).
const EPSILON: f32 = 0.001;

/// `0.0` (gone) to `1.0` (shown) on the spatial spring, or a 120 ms fade under
/// `reduce_motion`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Presence(Animated);

impl Presence {
    /// Mount at 0 and start toward 1.
    pub(crate) fn entering(reduce_motion: bool, now: Instant) -> Self {
        let mut anim = Animated::new(0.0, motion(reduce_motion), EPSILON, now);
        anim.set_target(1.0, now);
        Self(anim)
    }

    /// Head back to fully shown. Keeps velocity, so an interrupted exit never jumps.
    pub(crate) fn show(&mut self, now: Instant) {
        self.0.set_target(1.0, now);
    }

    pub(crate) fn dismiss(&mut self, now: Instant) {
        self.0.set_target(0.0, now);
    }

    pub(crate) fn is_settled(&self, now: Instant) -> bool {
        self.0.is_settled(now)
    }

    pub(crate) fn set_reduce_motion(&mut self, reduce_motion: bool, now: Instant) {
        self.0.set_motion(motion(reduce_motion), now);
    }

    /// May overshoot 1.0 slightly; clamp for opacity.
    pub(crate) fn progress(&self, now: Instant) -> f32 {
        self.0.value(now)
    }
}

fn motion(reduce_motion: bool) -> Motion {
    Motion::pick(Spring::SPATIAL, reduce_motion)
}

/// How far in a surface is: `0.0` (gone) to `1.0` (shown), over by a little as
/// the spring lands. A lingering surface stays until this has left.
pub(crate) fn surface(ctx: &mut ViewContext<'_>, key: &'static str, shown: bool) -> f32 {
    // Presence keeps the surface; it clamps, so the motion has its own track.
    let _ = ctx
        .anim
        .presence(key, shown, Spring::SPATIAL, Spring::SPATIAL);
    let target = if shown { 1.0 } else { 0.0 };
    ctx.anim.animate_from(key, 0.0_f32, target, Spring::SPATIAL)
}
