//! App-owned enter/exit presence for surfaces that outlive their dismissal.
//!
//! Owned here (not on the frame [`triton_engine::Animator`]) so `is_animating`
//! can keep frames flowing and `surfaces()` can keep a surface listed until
//! its exit settles. See `docs/engine-requests.md`.

use std::time::{Duration, Instant};

use triton_design::motion::{Animated, Motion, Spring};
use triton_engine::Element;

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

    pub(crate) fn is_exiting(&self) -> bool {
        self.0.target() < 0.5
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

/// Clear `captures_input` across the whole subtree, so a shaped-input surface
/// reports no input region and clicks pass through to the windows below.
pub(crate) fn input_transparent<M>(mut el: Element<M>) -> Element<M> {
    el.captures_input = false;
    el.children = el.children.into_iter().map(input_transparent).collect();
    el
}
