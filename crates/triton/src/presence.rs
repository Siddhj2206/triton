//! Enter and exit motion.
//!
//! A surface that comes and goes is [`triton_engine::SurfaceSpec::lingering`]
//! and takes its progress from [`surface`]. A toast leaves a surface that
//! stays, so the inbox has to know when it has gone: it owns a [`Presence`].

use std::time::{Duration, Instant};

use triton_design::motion::Motion;
use triton_engine::anim::PresenceTrack;
use triton_engine::{Transition, ViewContext};

/// Re-check cadence while an exit morph is in flight.
pub(crate) const REAP_INTERVAL: Duration = Duration::from_millis(100);

/// `0.0` (gone) to `1.0` (shown), eased out, or a 120 ms fade under
/// `reduce_motion`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Presence(PresenceTrack);

impl Presence {
    /// Mount at 0 and start toward 1.
    pub(crate) fn entering(reduce_motion: bool, now: Instant) -> Self {
        let mut anim = PresenceTrack::new(false, motion(reduce_motion), now);
        anim.set_visible(true, now);
        Self(anim)
    }

    /// Head back to fully shown. Keeps velocity, so an interrupted exit never jumps.
    pub(crate) fn show(&mut self, now: Instant) {
        self.0.set_visible(true, now);
    }

    pub(crate) fn dismiss(&mut self, now: Instant) {
        self.0.set_visible(false, now);
    }

    pub(crate) fn is_settled(&self, now: Instant) -> bool {
        self.0.is_settled(now)
    }

    pub(crate) fn set_reduce_motion(&mut self, reduce_motion: bool, now: Instant) {
        self.0.set_motion(motion(reduce_motion), now);
    }

    pub(crate) fn progress(&self, now: Instant) -> f32 {
        self.0.sample(now).progress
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
