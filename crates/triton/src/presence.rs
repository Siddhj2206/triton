//! Enter and exit motion.
//!
//! A surface that comes and goes is [`triton_engine::SurfaceSpec::lingering`]
//! and takes its progress from [`surface`]. A toast leaves a surface that
//! stays, so the inbox has to know when it has gone: it owns a [`Presence`].
//! Items of a stack that move when another comes or goes take [`reflow`].

use std::time::{Duration, Instant};

use triton_design::motion::Motion;
use triton_engine::anim::Animated;
use triton_engine::{NodeKey, Spring, Transition, ViewContext};

/// Re-check cadence while an exit morph is in flight.
pub(crate) const REAP_INTERVAL: Duration = Duration::from_millis(100);

/// Settle epsilon for the presence channel (dimensionless `0.0..=1.0`).
const EPSILON: f32 = 0.001;

/// `0.0` (gone) to `1.0` (shown), eased out, or a 120 ms fade under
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

    pub(crate) fn progress(&self, now: Instant) -> f32 {
        self.0.value(now)
    }
}

fn motion(reduce_motion: bool) -> Motion {
    Motion::ENTER.or_reduced(reduce_motion)
}

/// How far in a surface is: `0.0` (gone) to `1.0` (shown). A lingering surface
/// stays until this has left.
pub(crate) fn surface(ctx: &mut ViewContext<'_>, key: &'static str, shown: bool) -> f32 {
    surface_with(ctx, key, shown, Motion::ENTER.into(), Motion::EXIT.into())
}

/// [`surface`] with its own way in and out.
pub(crate) fn surface_with(
    ctx: &mut ViewContext<'_>,
    key: &'static str,
    shown: bool,
    enter: Transition,
    exit: Transition,
) -> f32 {
    ctx.anim.presence(key, shown, enter, exit).value
}

/// How far an item laid out at `y` in a stack is drawn from there, so that it
/// springs from its last place instead of jumping when an item above it comes
/// or goes. An item seen for the first time starts in place.
pub(crate) fn reflow(ctx: &mut ViewContext<'_>, key: NodeKey, y: f32) -> f32 {
    ctx.anim.spring_px(key, y, Spring::SPATIAL) - y
}
