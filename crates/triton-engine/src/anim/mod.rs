//! First-class per-surface animation registry keyed by [`NodeKey`].
//!
//! [`Animator`] drives any [`Animatable`] value (scalars, colors, corner radii,
//! rects, points, transforms, or your own types) with springs or eased tweens,
//! plus enter/exit [`Presence`], [`Keyframes`] sequences, looping clocks and
//! damped shakes. Entries not touched for more than 2 frames are pruned, so
//! unmounted elements never leak.
//!
//! Time is always passed explicitly via [`Animator::begin_frame`], keeping
//! every animation deterministic and testable without sleeping. Under
//! `reduce_motion` every transition becomes a 120 ms fade, delays are dropped,
//! looping motion freezes and finite keyframes jump to their end.
//!
//! ```
//! use std::time::{Duration, Instant};
//! use triton_engine::{Animator, Easing, Rgba, Spring, Transition};
//!
//! let mut anim = Animator::new();
//! let t0 = Instant::now();
//! anim.begin_frame(t0, false);
//! // Springs for interactive state…
//! let width = anim.animate("pill/width", 120.0_f32, Spring::SPATIAL);
//! // …eased tweens with a stagger delay for choreography.
//! let tint = anim.animate(
//!     ("row-tint", 3),
//!     Rgba::WHITE,
//!     Transition::tween(Duration::from_millis(240), Easing::STANDARD).stagger(3, Duration::from_millis(30)),
//! );
//! anim.end_frame();
//! assert_eq!(width, 120.0);
//! # let _ = tint;
//! ```

#![forbid(unsafe_code)]

mod animated;
mod keyframes;
mod value;

use std::any::TypeId;
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use triton_design::motion::{Easing, Motion, Spring};

pub use animated::Animated;
pub use keyframes::{Direction, Keyframes, Repeat};
pub use value::{Animatable, MAX_CHANNELS};

use crate::style::{Corners, Rect, Rgba};
use crate::ui::NodeKey;

const DEFAULT_SCALAR_EPSILON: f32 = 0.01;
const PIXEL_EPSILON: f32 = 0.5;
const PRESENCE_EPSILON: f32 = 0.005;
const SHAKE_DURATION: Duration = Duration::from_millis(300);
const SHAKE_CYCLES: f32 = 3.0;
const SHAKE_DECAY: f32 = 12.0;
const PRUNE_AFTER_FRAMES: u64 = 2;

/// How a value travels to a new target: a [`Motion`] (spring, tween or fade)
/// plus an optional start delay.
///
/// `Spring`, `Motion` and `Easing`-free shorthands convert via `From`, so most
/// call sites just pass `Spring::SPATIAL`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transition {
    pub motion: Motion,
    pub delay: Duration,
}

impl Transition {
    /// A physically based spring (the default for interactive state).
    pub const fn spring(spring: Spring) -> Self {
        Self {
            motion: Motion::Spring(spring),
            delay: Duration::ZERO,
        }
    }

    /// A fixed-length transition shaped by `easing`.
    pub const fn tween(duration: Duration, easing: Easing) -> Self {
        Self {
            motion: Motion::Tween { duration, easing },
            delay: Duration::ZERO,
        }
    }

    /// Jump to the target with no animation.
    pub const INSTANT: Self = Self {
        motion: Motion::Fade(Duration::ZERO),
        delay: Duration::ZERO,
    };

    /// Wait `delay` (from the moment the target changes) before moving.
    #[must_use]
    pub const fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// Add `index * step` to the delay: item `index` of a staggered list.
    #[must_use]
    pub fn stagger(mut self, index: usize, step: Duration) -> Self {
        self.delay += step * u32::try_from(index).unwrap_or(u32::MAX);
        self
    }

    fn resolve(self, reduce_motion: bool) -> Self {
        if reduce_motion {
            Self {
                motion: self.motion.or_reduced(true),
                delay: Duration::ZERO,
            }
        } else {
            self
        }
    }
}

impl From<Spring> for Transition {
    fn from(spring: Spring) -> Self {
        Self::spring(spring)
    }
}

impl From<Motion> for Transition {
    fn from(motion: Motion) -> Self {
        Self {
            motion,
            delay: Duration::ZERO,
        }
    }
}

/// Mount/unmount animation state returned by [`Animator::presence`].
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Presence {
    /// Whether the subtree should remain mounted in the element tree.
    pub mounted: bool,
    /// Normalized enter/exit progress in `0.0..=1.0`. Use it for opacity.
    pub progress: f32,
    /// The spring's own value, which a bouncy spring carries past `1.0` (and
    /// below `0.0`) on the way in or out. Use it for rise and scale, where the
    /// overshoot is the point.
    pub value: f32,
}

#[derive(Debug, Clone)]
struct Track {
    channels: Vec<Animated>,
    transition: Transition,
    last_seen: u64,
}

#[derive(Debug, Clone, Copy)]
struct PresenceState {
    anim: Animated,
    visible: bool,
    transition: Transition,
    last_seen: u64,
}

impl PresenceState {
    fn is_mounted(&self, now: Instant) -> bool {
        self.visible
            || self.anim.value(now).clamp(0.0, 1.0) > PRESENCE_EPSILON
            || !self.anim.is_settled(now)
    }
}

#[derive(Debug, Clone, Copy)]
struct ShakeState {
    start: Instant,
    amplitude_px: f32,
    last_seen: u64,
}

impl ShakeState {
    fn offset(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= SHAKE_DURATION {
            return 0.0;
        }
        let t = elapsed.as_secs_f32();
        let dur = SHAKE_DURATION.as_secs_f32();
        let decay = (-SHAKE_DECAY * t).exp();
        let wave = (TAU * SHAKE_CYCLES * (t / dur)).sin();
        self.amplitude_px * decay * wave
    }

    fn is_active(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) < SHAKE_DURATION && self.amplitude_px.abs() > 0.01
    }
}

/// Start time and restart trigger of a keyframe sequence or looping clock.
#[derive(Debug, Clone, Copy)]
struct Timeline {
    start: Instant,
    trigger: u64,
    /// `None` = runs forever; `Some(end)` = finished at `end`.
    end: Option<Instant>,
    last_seen: u64,
}

/// Smooth continuous-or-one-shot cyclic phase (`0.0..1.0`) that coasts to the
/// next integer cycle boundary when `active` ends, instead of snapping to 0.
#[derive(Debug, Clone, Copy)]
struct PhaseState {
    /// Monotonic cycle counter (`0.0` at rest; `fract()` is the phase).
    cycles: f32,
    last_t: Instant,
    active: bool,
    settle: Option<Animated>,
    last_seen: u64,
}

impl PhaseState {
    fn is_active(&self, now: Instant) -> bool {
        self.active || self.settle.as_ref().is_some_and(|a| !a.is_settled(now))
    }
}

/// Engine-owned per-surface animation registry.
#[derive(Debug)]
pub struct Animator {
    now: Instant,
    epoch: Option<Instant>,
    reduce_motion: bool,
    continuous_active: bool,
    generation: u64,
    tracks: HashMap<(NodeKey, TypeId), Track>,
    presences: HashMap<NodeKey, PresenceState>,
    shakes: HashMap<NodeKey, ShakeState>,
    timelines: HashMap<NodeKey, Timeline>,
    phases: HashMap<NodeKey, PhaseState>,
}

impl Default for Animator {
    fn default() -> Self {
        Self::new()
    }
}

impl Animator {
    /// Create an empty animation registry.
    pub fn new() -> Self {
        Self {
            now: Instant::now(),
            epoch: None,
            reduce_motion: false,
            continuous_active: false,
            generation: 0,
            tracks: HashMap::new(),
            presences: HashMap::new(),
            shakes: HashMap::new(),
            timelines: HashMap::new(),
            phases: HashMap::new(),
        }
    }

    /// Start a frame at `now` with the active `reduce_motion` preference.
    pub fn begin_frame(&mut self, now: Instant, reduce_motion: bool) {
        self.now = now;
        self.epoch.get_or_insert(now);
        self.reduce_motion = reduce_motion;
        self.continuous_active = false;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Prune keys that have not been touched for more than 2 frames.
    pub fn end_frame(&mut self) {
        let generation = self.generation;
        let fresh = |last_seen: u64| generation.wrapping_sub(last_seen) <= PRUNE_AFTER_FRAMES;
        self.tracks.retain(|_, e| fresh(e.last_seen));
        self.presences.retain(|_, e| fresh(e.last_seen));
        self.shakes.retain(|_, e| fresh(e.last_seen));
        self.timelines.retain(|_, e| fresh(e.last_seen));
        self.phases.retain(|_, e| fresh(e.last_seen));
    }

    /// Current frame timestamp set by [`Self::begin_frame`].
    pub fn now(&self) -> Instant {
        self.now
    }

    /// Current reduced-motion flag set by [`Self::begin_frame`].
    pub fn reduce_motion(&self) -> bool {
        self.reduce_motion
    }

    /// Seconds elapsed since this animator's first [`Self::begin_frame`] call.
    ///
    /// Anchored to the caller-provided timestamp (never wall-clock `Instant::now`),
    /// so clock-driven indicators advance deterministically in headless tests.
    pub fn elapsed_secs(&self) -> f32 {
        self.epoch
            .map_or(0.0, |e| self.now.saturating_duration_since(e).as_secs_f32())
    }

    /// Register continuous clock-driven motion for this frame (e.g. indeterminate
    /// wavy progress or a live audio level meter).
    ///
    /// Causes [`Self::is_animating`] to return `true` for this frame unless
    /// `reduce_motion` is enabled; automatically resets on the next [`Self::begin_frame`].
    pub fn request_continuous_frame(&mut self) {
        if !self.reduce_motion {
            self.continuous_active = true;
        }
    }

    // ── generic values ──────────────────────────────────────────────────────

    /// Animate any [`Animatable`] value toward `target`.
    ///
    /// The first time `key` is seen the value starts at rest *at* `target` (no
    /// jump from zero); use [`Self::animate_from`] for an entrance. Retargeting
    /// mid-flight keeps each channel's velocity. Keys are namespaced per value
    /// type, so `animate::<f32>("x", ..)` and `animate::<Rgba>("x", ..)` never
    /// collide.
    pub fn animate<T: Animatable>(
        &mut self,
        key: impl Into<NodeKey>,
        target: T,
        transition: impl Into<Transition>,
    ) -> T {
        self.drive(key.into(), None, target, transition.into(), None)
    }

    /// Like [`Self::animate`], but a first-seen key starts at `from` and
    /// immediately animates to `target` (entrance animations).
    pub fn animate_from<T: Animatable>(
        &mut self,
        key: impl Into<NodeKey>,
        from: T,
        target: T,
        transition: impl Into<Transition>,
    ) -> T {
        self.drive(key.into(), Some(from), target, transition.into(), None)
    }

    /// Jump `key` to `value` with no animation (e.g. after a drag ends).
    pub fn snap<T: Animatable>(&mut self, key: impl Into<NodeKey>, value: T) -> T {
        let key = key.into();
        let generation = self.generation;
        let now = self.now;
        let mut ch = [0.0; MAX_CHANNELS];
        value.write(&mut ch);
        if let Some(track) = self.tracks.get_mut(&(key, TypeId::of::<T>())) {
            track.last_seen = generation;
            for (i, a) in track.channels.iter_mut().enumerate() {
                a.snap(ch[i], now);
            }
        }
        value
    }

    /// Current per-channel velocity of `key` (units per second), if tracked.
    pub fn velocity<T: Animatable>(&self, key: impl Into<NodeKey>) -> Option<T> {
        let track = self.tracks.get(&(key.into(), TypeId::of::<T>()))?;
        let mut ch = [0.0; MAX_CHANNELS];
        for (i, a) in track.channels.iter().enumerate() {
            ch[i] = a.velocity(self.now);
        }
        Some(T::read(&ch[..T::CHANNELS]))
    }

    /// Whether `key` is still moving this frame.
    pub fn is_moving<T: Animatable>(&self, key: impl Into<NodeKey>) -> bool {
        self.tracks
            .get(&(key.into(), TypeId::of::<T>()))
            .is_some_and(|t| t.channels.iter().any(|c| !c.is_settled(self.now)))
    }

    fn drive<T: Animatable>(
        &mut self,
        key: NodeKey,
        from: Option<T>,
        target: T,
        transition: Transition,
        epsilon: Option<f32>,
    ) -> T {
        let tr = transition.resolve(self.reduce_motion);
        let now = self.now;
        let generation = self.generation;
        let mut goal = [0.0; MAX_CHANNELS];
        target.write(&mut goal);

        let track = self
            .tracks
            .entry((key, TypeId::of::<T>()))
            .or_insert_with(|| {
                let mut start = goal;
                if let Some(from) = from {
                    from.write(&mut start);
                }
                let channels = (0..T::CHANNELS)
                    .map(|i| {
                        let eps = epsilon.unwrap_or_else(|| T::epsilon(i));
                        Animated::new(start[i], tr.motion, eps, now)
                    })
                    .collect();
                Track {
                    channels,
                    transition: tr,
                    last_seen: generation,
                }
            });
        track.last_seen = generation;
        if track.transition.motion != tr.motion {
            for ch in &mut track.channels {
                ch.set_motion(tr.motion, now);
            }
        }
        if self.reduce_motion {
            for ch in &mut track.channels {
                ch.clear_delay(now);
            }
        }
        track.transition = tr;
        let mut out = [0.0; MAX_CHANNELS];
        for (i, ch) in track.channels.iter_mut().enumerate() {
            ch.set_target_delayed(goal[i], now, tr.delay);
            out[i] = ch.value(now);
        }
        T::read(&out[..T::CHANNELS])
    }

    // ── typed shorthands (kept for call-site clarity) ───────────────────────

    /// Animate a scalar value with default epsilon (`0.01`).
    ///
    /// First-seen keys start at rest at `target` (no jump from zero).
    pub fn spring(&mut self, key: impl Into<NodeKey>, target: f32, spring: Spring) -> f32 {
        self.drive(
            key.into(),
            None,
            target,
            spring.into(),
            Some(DEFAULT_SCALAR_EPSILON),
        )
    }

    /// Animate a pixel-valued scalar with pixel settle epsilon (`0.5`).
    pub fn spring_px(&mut self, key: impl Into<NodeKey>, target: f32, spring: Spring) -> f32 {
        self.drive(key.into(), None, target, spring.into(), Some(PIXEL_EPSILON))
    }

    /// Animate a scalar value with an explicit settle `epsilon`.
    pub fn spring_with_epsilon(
        &mut self,
        key: impl Into<NodeKey>,
        target: f32,
        spring: Spring,
        epsilon: f32,
    ) -> f32 {
        self.drive(key.into(), None, target, spring.into(), Some(epsilon))
    }

    /// Seed or retarget a scalar spring from `initial_value` with an explicit
    /// `velocity` (units per second), e.g. on a pointer fling release.
    pub fn spring_with_velocity(
        &mut self,
        key: impl Into<NodeKey>,
        initial_value: f32,
        target: f32,
        velocity: f32,
        spring: Spring,
        epsilon: f32,
    ) -> f32 {
        let key = key.into();
        let motion = Motion::pick(spring, self.reduce_motion);
        let now = self.now;
        let mut anim = Animated::new(initial_value, motion, epsilon, now);
        anim.set_target(target, now);
        let v = if self.reduce_motion { 0.0 } else { velocity };
        anim.restart_from(initial_value, v, now);
        self.tracks.insert(
            (key, TypeId::of::<f32>()),
            Track {
                channels: vec![anim],
                transition: Transition::from(motion),
                last_seen: self.generation,
            },
        );
        initial_value
    }

    /// Animate an [`Rgba`] color across all 4 channels (epsilon `0.002`).
    pub fn color(&mut self, key: impl Into<NodeKey>, target: Rgba, spring: Spring) -> Rgba {
        self.animate(key, target, spring)
    }

    /// Animate per-corner radii [`Corners`] across all 4 corners (epsilon `0.25`).
    pub fn corners(&mut self, key: impl Into<NodeKey>, target: Corners, spring: Spring) -> Corners {
        self.animate(key, target, spring)
    }

    /// Animate a layout [`Rect`] (`x`, `y`, `w`, `h`) with pixel epsilon (`0.5`).
    pub fn layout_rect(&mut self, key: impl Into<NodeKey>, target: Rect, spring: Spring) -> Rect {
        self.animate(key, target, spring)
    }

    // ── presence, keyframes, clocks, shakes ─────────────────────────────────

    /// Track mount/unmount presence with distinct `enter` and `exit` transitions.
    ///
    /// - If `visible == true` on first sight, animates from `0.0 -> 1.0` so entering
    ///   elements animate in smoothly.
    /// - If `visible == false` on first sight, starts unmounted at `0.0`.
    /// - During exit, `mounted` remains `true` until `progress <= 0.005` and the
    ///   transition has settled.
    pub fn presence(
        &mut self,
        key: impl Into<NodeKey>,
        visible: bool,
        enter: impl Into<Transition>,
        exit: impl Into<Transition>,
    ) -> Presence {
        let key = key.into();
        let tr = if visible { enter.into() } else { exit.into() }.resolve(self.reduce_motion);
        let now = self.now;
        let generation = self.generation;
        let target = if visible { 1.0 } else { 0.0 };

        let entry = self.presences.entry(key).or_insert_with(|| {
            let mut anim = Animated::new(0.0, tr.motion, PRESENCE_EPSILON, now);
            if visible {
                anim.set_target_delayed(1.0, now, tr.delay);
            }
            PresenceState {
                anim,
                visible,
                transition: tr,
                last_seen: generation,
            }
        });
        entry.last_seen = generation;
        if entry.transition.motion != tr.motion {
            entry.anim.set_motion(tr.motion, now);
        }
        if self.reduce_motion {
            entry.anim.clear_delay(now);
        }
        entry.transition = tr;
        if entry.visible != visible {
            entry.visible = visible;
            entry.anim.set_target_delayed(target, now, tr.delay);
        }

        let value = entry.anim.value(now);
        let progress = value.clamp(0.0, 1.0);
        let mounted = entry.is_mounted(now);
        Presence {
            mounted,
            progress,
            value,
        }
    }

    /// Play `keyframes` under `key`, starting the first time `key` is seen.
    ///
    /// Infinite sequences keep requesting frames; finite ones stop once done
    /// and then hold their final value. Under reduced motion the end value (or
    /// the first value of a looping sequence) is shown with no motion.
    pub fn keyframes<T: Animatable>(
        &mut self,
        key: impl Into<NodeKey>,
        keyframes: &Keyframes<T>,
    ) -> T {
        self.keyframes_with_trigger(key, keyframes, 0)
    }

    /// Like [`Self::keyframes`], but restarts from the beginning whenever
    /// `trigger` changes (e.g. pass a counter bumped on every notification).
    pub fn keyframes_with_trigger<T: Animatable>(
        &mut self,
        key: impl Into<NodeKey>,
        keyframes: &Keyframes<T>,
        trigger: u64,
    ) -> T {
        if self.reduce_motion {
            self.touch_timeline(key.into(), trigger, Some(Duration::ZERO));
            return keyframes.end_value();
        }
        let tl = self.touch_timeline(key.into(), trigger, keyframes.total());
        let elapsed = self.now.saturating_duration_since(tl.start);
        keyframes.sample(elapsed)
    }

    /// A looping phase in `0.0..1.0` that completes every `period`, starting
    /// the first time `key` is seen. Drives spinners, shimmer and wave phases.
    /// Returns `0.0` (and requests no frames) under reduced motion.
    pub fn clock(&mut self, key: impl Into<NodeKey>, period: Duration) -> f32 {
        if self.reduce_motion || period.is_zero() {
            self.touch_timeline(key.into(), 0, Some(Duration::ZERO));
            return 0.0;
        }
        let tl = self.touch_timeline(key.into(), 0, None);
        let t = self.now.saturating_duration_since(tl.start).as_secs_f32();
        (t / period.as_secs_f32()).fract()
    }

    fn touch_timeline(&mut self, key: NodeKey, trigger: u64, total: Option<Duration>) -> Timeline {
        let now = self.now;
        let generation = self.generation;
        let new = || Timeline {
            start: now,
            trigger,
            end: total.map(|t| now + t),
            last_seen: generation,
        };
        let tl = self.timelines.entry(key).or_insert_with(new);
        if tl.trigger != trigger {
            *tl = new();
        }
        tl.end = total.map(|t| tl.start + t);
        tl.last_seen = generation;
        *tl
    }

    /// Trigger a damped ~300 ms horizontal shake animation on `key`.
    ///
    /// Has no effect when `reduce_motion` is enabled.
    pub fn trigger_shake(&mut self, key: impl Into<NodeKey>, amplitude_px: f32) {
        if self.reduce_motion {
            return;
        }
        self.shakes.insert(
            key.into(),
            ShakeState {
                start: self.now,
                amplitude_px,
                last_seen: self.generation,
            },
        );
    }

    /// Sample the current horizontal shake offset in logical pixels for `key`.
    ///
    /// Returns `0.0` when idle, settled, or when `reduce_motion` is enabled.
    pub fn shake_offset(&mut self, key: impl Into<NodeKey>) -> f32 {
        if self.reduce_motion {
            return 0.0;
        }
        let Some(entry) = self.shakes.get_mut(&key.into()) else {
            return 0.0;
        };
        entry.last_seen = self.generation;
        entry.offset(self.now)
    }

    // ── general impulses and cyclic phases ──────────────────────────────────

    /// Inject a per-channel velocity `impulse` into any [`Animatable`] track,
    /// springing back to `rest` on `spring`.
    ///
    /// Sample the track with [`Self::animate`] using the same `key`, `rest`,
    /// and `spring`. If the track is already moving, the impulse adds to its
    /// current velocity so repeated triggers stay continuous. No-op under
    /// `reduce_motion`.
    pub fn impulse<T: Animatable>(
        &mut self,
        key: impl Into<NodeKey>,
        rest: T,
        velocity: T,
        spring: Spring,
    ) {
        if self.reduce_motion {
            return;
        }
        let key = key.into();
        let now = self.now;
        let generation = self.generation;
        let tr = Transition::spring(spring);
        let mut goal = [0.0; MAX_CHANNELS];
        let mut vel = [0.0; MAX_CHANNELS];
        rest.write(&mut goal);
        velocity.write(&mut vel);

        let track = self
            .tracks
            .entry((key, TypeId::of::<T>()))
            .or_insert_with(|| {
                let channels = (0..T::CHANNELS)
                    .map(|i| Animated::new(goal[i], tr.motion, T::epsilon(i), now))
                    .collect();
                Track {
                    channels,
                    transition: tr,
                    last_seen: generation,
                }
            });
        track.last_seen = generation;
        track.transition = tr;
        for (i, ch) in track.channels.iter_mut().enumerate() {
            let cur_pos = ch.value(now);
            let cur_vel = ch.velocity(now);
            ch.set_motion(tr.motion, now);
            ch.set_target(goal[i], now);
            ch.restart_from(cur_pos, cur_vel + vel[i], now);
        }
    }

    /// Continuous cyclic phase in `0.0..1.0` while `active` is `true`, coasting
    /// smoothly on `settle` to the next integer cycle boundary (`0.0`) when
    /// `active` becomes `false` instead of snapping back.
    ///
    /// Drives any cyclic motion (rotation via `phase * TAU`, wave ripples,
    /// breathing pulses). Settles to 0 fps when idle, and returns `0.0` under
    /// `reduce_motion`.
    pub fn phase(
        &mut self,
        key: impl Into<NodeKey>,
        active: bool,
        period: Duration,
        settle: Spring,
    ) -> f32 {
        let key = key.into();
        if self.reduce_motion || period.is_zero() {
            if let Some(p) = self.phases.get_mut(&key) {
                p.active = false;
                p.settle = None;
                p.cycles = 0.0;
                p.last_seen = self.generation;
            }
            return 0.0;
        }
        let now = self.now;
        let generation = self.generation;
        let rate = 1.0 / period.as_secs_f32();
        let state = self.phases.entry(key).or_insert_with(|| PhaseState {
            cycles: 0.0,
            last_t: now,
            active,
            settle: None,
            last_seen: generation,
        });
        state.last_seen = generation;

        if active {
            if let Some(s) = state.settle.take() {
                state.cycles = s.value(now);
            }
            let dt = now
                .saturating_duration_since(state.last_t)
                .as_secs_f32()
                .min(0.1);
            state.cycles += rate * dt;
            state.active = true;
            state.last_t = now;
            return state.cycles.rem_euclid(1.0);
        }

        if state.active {
            state.active = false;
            let rem = state.cycles.rem_euclid(1.0);
            if rem > 0.003 && (1.0 - rem) > 0.003 {
                let target = state.cycles + (1.0 - rem);
                let mut anim = Animated::new(state.cycles, Motion::Spring(settle), 0.001, now);
                anim.set_target(target, now);
                anim.restart_from(state.cycles, rate, now);
                state.settle = Some(anim);
            } else {
                state.cycles = 0.0;
                state.settle = None;
            }
        }

        state.last_t = now;
        if let Some(anim) = state.settle {
            if anim.is_settled(now) {
                state.cycles = 0.0;
                state.settle = None;
                return 0.0;
            }
            state.cycles = anim.value(now);
            return state.cycles.rem_euclid(1.0);
        }
        0.0
    }

    /// Advance a [`Self::phase`] key by one full cycle (`+1.0`) on `settle`,
    /// preserving any in-flight velocity so repeated triggers stay continuous.
    /// No-op under `reduce_motion`.
    pub fn advance_cycle(&mut self, key: impl Into<NodeKey>, settle: Spring) {
        if self.reduce_motion {
            return;
        }
        let key = key.into();
        let now = self.now;
        let generation = self.generation;
        let state = self.phases.entry(key).or_insert_with(|| PhaseState {
            cycles: 0.0,
            last_t: now,
            active: false,
            settle: None,
            last_seen: generation,
        });
        state.last_seen = generation;
        state.last_t = now;

        let (cur, vel) = match state.settle {
            Some(a) => (a.value(now), a.velocity(now)),
            None => (state.cycles, 0.0),
        };
        let next = cur.floor() + 1.0;
        let target = if next - cur < 0.05 { next + 1.0 } else { next };
        let mut anim = Animated::new(cur, Motion::Spring(settle), 0.001, now);
        anim.set_target(target, now);
        anim.restart_from(cur, vel, now);
        state.cycles = cur;
        state.settle = Some(anim);
    }

    /// Whether any [`Self::presence`] seen in the last frame is still mounted:
    /// shown, or exiting and not yet settled at `0`. A surface removed with
    /// [`crate::SurfaceSpec::linger`] stays until this turns `false`.
    pub fn has_mounted_presence(&self) -> bool {
        let now = self.now;
        self.presences
            .values()
            .any(|p| p.last_seen == self.generation && p.is_mounted(now))
    }

    /// Return `true` if any value, presence, keyframe sequence, clock, shake
    /// or continuous-frame request is still active at `self.now`.
    pub fn is_animating(&self) -> bool {
        let now = self.now;
        self.tracks
            .values()
            .any(|t| t.channels.iter().any(|c| !c.is_settled(now)))
            || self.presences.values().any(|e| !e.anim.is_settled(now))
            || self
                .timelines
                .values()
                .any(|t| t.last_seen == self.generation && t.end.is_none_or(|end| now < end))
            || (!self.reduce_motion && self.continuous_active)
            || (!self.reduce_motion && self.shakes.values().any(|e| e.is_active(now)))
            || (!self.reduce_motion && self.phases.values().any(|e| e.is_active(now)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::SubtreeTransform;

    fn step(anim: &mut Animator, t: Instant, reduce_motion: bool) {
        anim.begin_frame(t, reduce_motion);
    }

    #[test]
    fn spring_starts_at_target_and_retargets_smoothly() {
        let t0 = Instant::now();
        let mut anim = Animator::new();

        // First sight: starts at rest at target (no jump from 0).
        step(&mut anim, t0, false);
        let v0 = anim.spring("pill", 100.0, Spring::SPATIAL);
        anim.end_frame();
        assert!((v0 - 100.0).abs() < 1e-4);
        assert!(!anim.is_animating());

        // Retarget to 200.0.
        let t1 = t0 + Duration::from_millis(16);
        step(&mut anim, t1, false);
        let v1 = anim.spring("pill", 200.0, Spring::SPATIAL);
        anim.end_frame();
        assert!((v1 - 100.0).abs() < 1e-3);
        assert!(anim.is_animating());

        // Mid-flight sample moves toward 200.0.
        let t2 = t1 + Duration::from_millis(80);
        step(&mut anim, t2, false);
        let v2 = anim.spring("pill", 200.0, Spring::SPATIAL);
        anim.end_frame();
        assert!(
            v2 > 110.0 && v2 < 220.0,
            "expected mid-flight value, got {v2}"
        );
        assert!(anim.is_animating());

        // Retarget mid-flight back to 50.0: should not teleport.
        let t3 = t2 + Duration::from_millis(16);
        step(&mut anim, t3, false);
        let v3 = anim.spring("pill", 50.0, Spring::SPATIAL);
        anim.end_frame();
        assert!(
            (v3 - v2).abs() < 40.0,
            "retarget should preserve continuity: v2={v2}, v3={v3}"
        );
        assert!(anim.is_animating());

        // Eventually settles at 50.0 and stops animating.
        let t_done = t3 + Duration::from_secs(3);
        step(&mut anim, t_done, false);
        let v_done = anim.spring("pill", 50.0, Spring::SPATIAL);
        anim.end_frame();
        assert!(
            (v_done - 50.0).abs() < 0.05,
            "expected settled ~50, got {v_done}"
        );
        assert!(!anim.is_animating());
    }

    #[test]
    fn spring_with_velocity_launches_immediately() {
        let t0 = Instant::now();
        let mut anim = Animator::new();

        step(&mut anim, t0, false);
        let v0 = anim.spring_with_velocity("drag", 10.0, 10.0, 500.0, Spring::SPATIAL, 0.5);
        anim.end_frame();
        assert!((v0 - 10.0).abs() < 0.5);
        assert!(anim.is_animating());

        // Positive velocity pushes the spring past 10.0 before settling back.
        let t1 = t0 + Duration::from_millis(30);
        step(&mut anim, t1, false);
        let v1 = anim.spring_px("drag", 10.0, Spring::SPATIAL);
        anim.end_frame();
        assert!(v1 > 12.0, "expected velocity impulse > 12, got {v1}");
    }

    #[test]
    fn color_and_corners_interpolate_and_settle() {
        let t0 = Instant::now();
        let mut anim = Animator::new();
        let c_start = Rgba::new(0.1, 0.2, 0.3, 1.0);
        let c_end = Rgba::new(0.9, 0.8, 0.7, 0.5);
        let r_start = Corners::all(8.0);
        let r_end = Corners::each(28.0, 28.0, 12.0, 12.0);

        step(&mut anim, t0, false);
        assert_eq!(anim.color("bg", c_start, Spring::EFFECTS), c_start);
        assert_eq!(anim.corners("rad", r_start, Spring::SPATIAL), r_start);
        anim.end_frame();
        assert!(!anim.is_animating());

        let t1 = t0 + Duration::from_millis(16);
        step(&mut anim, t1, false);
        let _ = anim.color("bg", c_end, Spring::EFFECTS);
        let _ = anim.corners("rad", r_end, Spring::SPATIAL);
        anim.end_frame();
        assert!(anim.is_animating());

        let t_mid = t1 + Duration::from_millis(60);
        step(&mut anim, t_mid, false);
        let c_mid = anim.color("bg", c_end, Spring::EFFECTS);
        let r_mid = anim.corners("rad", r_end, Spring::SPATIAL);
        anim.end_frame();
        assert!(c_mid.r > 0.2 && c_mid.r < 0.85, "c_mid.r={}", c_mid.r);
        assert!(
            r_mid.0[0] > 10.0 && r_mid.0[0] < 32.0,
            "r_mid={:?}",
            r_mid.0
        );

        let t_done = t_mid + Duration::from_secs(3);
        step(&mut anim, t_done, false);
        let c_done = anim.color("bg", c_end, Spring::EFFECTS);
        let r_done = anim.corners("rad", r_end, Spring::SPATIAL);
        anim.end_frame();
        assert!((c_done.r - c_end.r).abs() < 0.01);
        assert!((c_done.a - c_end.a).abs() < 0.01);
        assert!((r_done.0[0] - 28.0).abs() < 0.3);
        assert!((r_done.0[2] - 12.0).abs() < 0.3);
        assert!(!anim.is_animating());
    }

    #[test]
    fn layout_rect_interpolates_and_settles() {
        let t0 = Instant::now();
        let mut anim = Animator::new();
        let a = Rect::new(0.0, 0.0, 100.0, 40.0);
        let b = Rect::new(50.0, 20.0, 200.0, 80.0);

        step(&mut anim, t0, false);
        assert_eq!(anim.layout_rect("card", a, Spring::SPATIAL), a);
        anim.end_frame();
        assert!(!anim.is_animating());

        let t1 = t0 + Duration::from_millis(16);
        step(&mut anim, t1, false);
        let _ = anim.layout_rect("card", b, Spring::SPATIAL);
        anim.end_frame();
        assert!(anim.is_animating());

        let t_done = t1 + Duration::from_secs(3);
        step(&mut anim, t_done, false);
        let done = anim.layout_rect("card", b, Spring::SPATIAL);
        anim.end_frame();
        assert!((done.x - b.x).abs() < 0.5);
        assert!((done.w - b.w).abs() < 0.5);
        assert!(!anim.is_animating());
    }

    #[test]
    fn presence_value_keeps_the_overshoot_that_progress_clamps() {
        let t0 = Instant::now();
        let mut anim = Animator::new();
        let mut peak = 0.0_f32;
        for ms in (0..1500).step_by(8) {
            step(&mut anim, t0 + Duration::from_millis(ms), false);
            let bouncy = Spring {
                stiffness: 400.0,
                damping_ratio: 0.6,
            };
            let p = anim.presence("sheet", true, bouncy, bouncy);
            anim.end_frame();
            assert!((0.0..=1.0).contains(&p.progress));
            assert_eq!(p.progress, p.value.clamp(0.0, 1.0));
            peak = peak.max(p.value);
        }
        assert!(
            peak > 1.0,
            "a bouncy spring should overshoot, peaked at {peak}"
        );
    }

    #[test]
    fn presence_animates_in_and_stays_mounted_during_exit() {
        let t0 = Instant::now();
        let mut anim = Animator::new();

        // First sight with visible=true starts at 0.0 and animates toward 1.0.
        step(&mut anim, t0, false);
        let p0 = anim.presence("toast", true, Spring::SPATIAL, Spring::EFFECTS_FAST);
        anim.end_frame();
        assert!(p0.mounted);
        assert!(
            p0.progress < 0.05,
            "enter should start near 0, got {}",
            p0.progress
        );
        assert!(anim.is_animating());

        // Mid-enter: mounted and progressing toward 1.0.
        let t_mid = t0 + Duration::from_millis(100);
        step(&mut anim, t_mid, false);
        let p_mid = anim.presence("toast", true, Spring::SPATIAL, Spring::EFFECTS_FAST);
        anim.end_frame();
        assert!(p_mid.mounted);
        assert!(p_mid.progress > 0.2);

        // Settled enter.
        let t_open = t0 + Duration::from_secs(3);
        step(&mut anim, t_open, false);
        let p_open = anim.presence("toast", true, Spring::SPATIAL, Spring::EFFECTS_FAST);
        anim.end_frame();
        assert!(p_open.mounted);
        assert!((p_open.progress - 1.0).abs() < 0.01);
        assert!(!anim.is_animating());

        // Begin exit: stays mounted while animating back to 0.0.
        let t_exit = t_open + Duration::from_millis(16);
        step(&mut anim, t_exit, false);
        let p_exit0 = anim.presence("toast", false, Spring::SPATIAL, Spring::EFFECTS_FAST);
        anim.end_frame();
        assert!(p_exit0.mounted);
        assert!(p_exit0.progress > 0.9);
        assert!(anim.is_animating());

        // Mid-exit: still mounted with intermediate progress.
        let t_exit_mid = t_exit + Duration::from_millis(60);
        step(&mut anim, t_exit_mid, false);
        let p_exit_mid = anim.presence("toast", false, Spring::SPATIAL, Spring::EFFECTS_FAST);
        anim.end_frame();
        assert!(p_exit_mid.mounted);
        assert!(p_exit_mid.progress > 0.01 && p_exit_mid.progress < 0.95);

        // Settled exit: unmounts cleanly.
        let t_gone = t_exit + Duration::from_secs(3);
        step(&mut anim, t_gone, false);
        let p_gone = anim.presence("toast", false, Spring::SPATIAL, Spring::EFFECTS_FAST);
        anim.end_frame();
        assert!(!p_gone.mounted);
        assert!(p_gone.progress <= PRESENCE_EPSILON);
        assert!(!anim.is_animating());
    }

    #[test]
    fn shake_oscillates_decays_and_respects_reduce_motion() {
        let t0 = Instant::now();
        let mut anim = Animator::new();

        step(&mut anim, t0, false);
        anim.trigger_shake("pw", 12.0);
        assert!(anim.is_animating());
        anim.end_frame();

        // Quarter-cycle (~25ms) should produce positive offset; ~75ms negative.
        let t_pos = t0 + Duration::from_millis(25);
        step(&mut anim, t_pos, false);
        let off_pos = anim.shake_offset("pw");
        anim.end_frame();
        assert!(
            off_pos > 1.0,
            "expected positive shake offset, got {off_pos}"
        );
        assert!(anim.is_animating());

        let t_neg = t0 + Duration::from_millis(75);
        step(&mut anim, t_neg, false);
        let off_neg = anim.shake_offset("pw");
        anim.end_frame();
        assert!(
            off_neg < -0.5,
            "expected negative shake offset, got {off_neg}"
        );

        // After 300ms it decays to 0.0 and stops animating.
        let t_done = t0 + Duration::from_millis(310);
        step(&mut anim, t_done, false);
        let off_done = anim.shake_offset("pw");
        anim.end_frame();
        assert!((off_done - 0.0).abs() < 1e-6);
        assert!(!anim.is_animating());

        // Under reduce_motion, shake is disabled.
        let t_rm = t_done + Duration::from_millis(16);
        step(&mut anim, t_rm, true);
        anim.trigger_shake("pw2", 12.0);
        assert!((anim.shake_offset("pw2") - 0.0).abs() < 1e-6);
        assert!(!anim.is_animating());
        anim.end_frame();
    }

    #[test]
    fn reduce_motion_uses_120ms_fade() {
        let t0 = Instant::now();
        let mut anim = Animator::new();

        step(&mut anim, t0, true);
        let _ = anim.spring("fade", 0.0, Spring::SPATIAL_SLOW);
        anim.end_frame();

        let t1 = t0 + Duration::from_millis(10);
        step(&mut anim, t1, true);
        let _ = anim.spring("fade", 100.0, Spring::SPATIAL_SLOW);
        anim.end_frame();
        assert!(anim.is_animating());

        // Halfway through 120ms fade -> ~50.0.
        let t_half = t1 + Duration::from_millis(60);
        step(&mut anim, t_half, true);
        let v_half = anim.spring("fade", 100.0, Spring::SPATIAL_SLOW);
        anim.end_frame();
        assert!(
            (v_half - 50.0).abs() < 1.0,
            "expected ~50 at 60ms, got {v_half}"
        );
        assert!(anim.is_animating());

        // At 120ms fade is completely settled.
        let t_done = t1 + Duration::from_millis(120);
        step(&mut anim, t_done, true);
        let v_done = anim.spring("fade", 100.0, Spring::SPATIAL_SLOW);
        anim.end_frame();
        assert!((v_done - 100.0).abs() < 1e-4);
        assert!(!anim.is_animating());
    }

    #[test]
    fn pruning_removes_untouched_keys_after_two_frames() {
        let t0 = Instant::now();
        let mut anim = Animator::new();

        // Frame 1: create an actively animating key.
        step(&mut anim, t0, false);
        let _ = anim.spring("ephemeral", 0.0, Spring::SPATIAL);
        anim.end_frame();

        let t1 = t0 + Duration::from_millis(16);
        step(&mut anim, t1, false);
        let _ = anim.spring("ephemeral", 100.0, Spring::SPATIAL);
        anim.end_frame();
        assert!(anim.is_animating());

        // Frames 2 & 3 (1 and 2 frames untouched): still retained.
        for i in 1..=2 {
            step(&mut anim, t1 + Duration::from_millis(16 * i), false);
            anim.end_frame();
            assert!(
                anim.is_animating(),
                "key should still be retained after {i} untouched frame(s)"
            );
        }

        // Frame 4 (3 frames untouched, > 2): pruned cleanly.
        step(&mut anim, t1 + Duration::from_millis(16 * 3), false);
        anim.end_frame();
        assert!(
            !anim.is_animating(),
            "key should be pruned after >2 untouched frames"
        );
    }

    #[test]
    fn continuous_frame_and_elapsed_secs_are_deterministic() {
        let t0 = Instant::now();
        let mut anim = Animator::new();

        step(&mut anim, t0, false);
        assert!(anim.elapsed_secs().abs() < 1e-6);
        assert!(!anim.is_animating());

        anim.request_continuous_frame();
        assert!(anim.is_animating());

        // Next frame without request clears continuous_active; elapsed advances cleanly.
        let t1 = t0 + Duration::from_millis(250);
        step(&mut anim, t1, false);
        assert!((anim.elapsed_secs() - 0.25).abs() < 1e-4);
        assert!(!anim.is_animating());

        // Under reduce_motion, request_continuous_frame does not keep rendering.
        step(&mut anim, t1 + Duration::from_millis(16), true);
        anim.request_continuous_frame();
        assert!(!anim.is_animating());
    }

    #[test]
    fn generic_values_tween_with_delay_and_stagger() {
        let t0 = Instant::now();
        let mut anim = Animator::new();
        let tr = Transition::tween(Duration::from_millis(100), Easing::Linear);
        step(&mut anim, t0, false);
        for i in 0..3 {
            let _ = anim.animate(
                ("item", i),
                0.0_f32,
                tr.stagger(i, Duration::from_millis(50)),
            );
        }
        anim.end_frame();

        step(&mut anim, t0, false);
        for i in 0..3 {
            let _ = anim.animate(
                ("item", i),
                100.0_f32,
                tr.stagger(i, Duration::from_millis(50)),
            );
        }
        anim.end_frame();

        // At 75 ms: item 0 is 75% there, item 1 (50 ms delay) 25%, item 2 still waiting.
        step(&mut anim, t0 + Duration::from_millis(75), false);
        let v: Vec<f32> = (0..3)
            .map(|i| {
                anim.animate(
                    ("item", i),
                    100.0_f32,
                    tr.stagger(i, Duration::from_millis(50)),
                )
            })
            .collect();
        anim.end_frame();
        assert!((v[0] - 75.0).abs() < 0.5, "{v:?}");
        assert!((v[1] - 25.0).abs() < 0.5, "{v:?}");
        assert_eq!(v[2], 0.0);
        assert!(anim.is_animating());

        step(&mut anim, t0 + Duration::from_millis(400), false);
        for i in 0..3 {
            let done = anim.animate(
                ("item", i),
                100.0_f32,
                tr.stagger(i, Duration::from_millis(50)),
            );
            assert_eq!(done, 100.0);
        }
        anim.end_frame();
        assert!(!anim.is_animating());
    }

    #[test]
    fn animate_from_enters_and_types_do_not_collide() {
        let t0 = Instant::now();
        let mut anim = Animator::new();
        step(&mut anim, t0, false);
        let tf = anim.animate_from(
            "card",
            SubtreeTransform::translation(0.0, 40.0).with_opacity(0.0),
            SubtreeTransform::IDENTITY,
            Spring::SPATIAL,
        );
        let c = anim.animate("card", Rgba::WHITE, Spring::EFFECTS);
        anim.end_frame();
        assert_eq!(tf.translate_y, 40.0);
        assert_eq!(c, Rgba::WHITE);

        step(&mut anim, t0 + Duration::from_millis(120), false);
        let tf = anim.animate("card", SubtreeTransform::IDENTITY, Spring::SPATIAL);
        anim.end_frame();
        assert!(tf.translate_y < 40.0 && tf.opacity > 0.0, "{tf:?}");
    }

    #[test]
    fn keyframes_play_loop_and_respect_reduce_motion() {
        let t0 = Instant::now();
        let kf = Keyframes::new(Duration::from_millis(100), 0.0_f32)
            .at(0.5, 10.0, Easing::Linear)
            .at(1.0, 0.0, Easing::Linear)
            .repeat(Repeat::Times(2));
        let mut anim = Animator::new();
        step(&mut anim, t0, false);
        assert_eq!(anim.keyframes("blink", &kf), 0.0);
        anim.end_frame();
        step(&mut anim, t0 + Duration::from_millis(150), false);
        assert!((anim.keyframes("blink", &kf) - 10.0).abs() < 1e-3);
        assert!(anim.is_animating());
        anim.end_frame();
        step(&mut anim, t0 + Duration::from_millis(250), false);
        assert_eq!(anim.keyframes("blink", &kf), 0.0);
        assert!(!anim.is_animating());
        anim.end_frame();

        // Restart on a new trigger.
        step(&mut anim, t0 + Duration::from_millis(300), false);
        let _ = anim.keyframes_with_trigger("blink", &kf, 1);
        anim.end_frame();
        step(&mut anim, t0 + Duration::from_millis(350), false);
        assert!((anim.keyframes_with_trigger("blink", &kf, 1) - 10.0).abs() < 1e-3);
        anim.end_frame();

        // Alternate direction plays the second iteration backwards.
        let ramp = Keyframes::new(Duration::from_millis(100), 0.0_f32)
            .at(1.0, 1.0, Easing::Linear)
            .repeat(Repeat::Forever)
            .direction(Direction::Alternate);
        assert!((ramp.sample(Duration::from_millis(125)) - 0.75).abs() < 1e-3);

        let mut reduced = Animator::new();
        step(&mut reduced, t0, true);
        assert_eq!(reduced.keyframes("blink", &kf), 0.0);
        assert_eq!(reduced.clock("spin", Duration::from_secs(1)), 0.0);
        assert!(!reduced.is_animating());
    }

    #[test]
    fn clock_loops_and_keeps_frames_coming() {
        let t0 = Instant::now();
        let mut anim = Animator::new();
        step(&mut anim, t0, false);
        assert_eq!(anim.clock("spin", Duration::from_millis(800)), 0.0);
        assert!(anim.is_animating());
        anim.end_frame();
        step(&mut anim, t0 + Duration::from_millis(1000), false);
        assert!((anim.clock("spin", Duration::from_millis(800)) - 0.25).abs() < 1e-4);
        anim.end_frame();
        // Untouched clocks stop requesting frames once pruned.
        for i in 0..4 {
            step(&mut anim, t0 + Duration::from_millis(1100 + i * 16), false);
            anim.end_frame();
        }
        assert!(!anim.is_animating());
    }

    #[test]
    fn presence_stays_mounted_until_exit_settles() {
        let t0 = Instant::now();
        let mut anim = Animator::new();
        let bouncy = Spring::SPATIAL;

        step(&mut anim, t0, false);
        let p = anim.presence("card", true, Transition::INSTANT, bouncy);
        assert!(p.mounted);
        anim.end_frame();

        // Start exiting with a bouncy spring: when value first crosses <= 0.005
        // it still has velocity and is not settled, so it must stay mounted.
        step(&mut anim, t0 + Duration::from_millis(16), false);
        let _ = anim.presence("card", false, Transition::INSTANT, bouncy);
        anim.end_frame();

        let mut saw_low_unsettled = false;
        for ms in (32..2000).step_by(8) {
            step(&mut anim, t0 + Duration::from_millis(ms), false);
            let p = anim.presence("card", false, Transition::INSTANT, bouncy);
            if p.progress <= PRESENCE_EPSILON && anim.is_animating() {
                assert!(
                    p.mounted && anim.has_mounted_presence(),
                    "must remain mounted while exit spring is unsettled at {ms}ms"
                );
                saw_low_unsettled = true;
            }
            anim.end_frame();
        }
        assert!(
            saw_low_unsettled,
            "expected spring to cross <= 0.005 before settling"
        );

        step(&mut anim, t0 + Duration::from_secs(3), false);
        let done = anim.presence("card", false, Transition::INSTANT, bouncy);
        assert!(!done.mounted);
        assert!(!anim.has_mounted_presence());
    }

    #[test]
    fn set_motion_preserves_pending_delay() {
        let t0 = Instant::now();
        let mut val = Animated::new(0.0, Motion::Fade(Duration::from_millis(100)), 0.01, t0);
        val.set_target_delayed(1.0, t0, Duration::from_millis(200));

        // Changing motion mid-delay must not erase the remaining delay.
        val.set_motion(
            Motion::Fade(Duration::from_millis(120)),
            t0 + Duration::from_millis(50),
        );
        assert_eq!(val.value(t0 + Duration::from_millis(150)), 0.0);
        assert!(val.value(t0 + Duration::from_millis(260)) > 0.0);

        // Toggling reduce_motion mid-delay drops the pending delay immediately.
        let mut anim = Animator::new();
        let delayed = Transition::tween(Duration::from_millis(100), Easing::Linear)
            .delay(Duration::from_millis(200));
        step(&mut anim, t0, false);
        assert_eq!(anim.animate_from("fade", 0.0_f32, 1.0_f32, delayed), 0.0);
        anim.end_frame();

        step(&mut anim, t0 + Duration::from_millis(20), true);
        let _ = anim.animate("fade", 1.0_f32, delayed);
        anim.end_frame();

        step(&mut anim, t0 + Duration::from_millis(80), true);
        let mid = anim.animate("fade", 1.0_f32, delayed);
        assert!(
            mid > 0.2,
            "reduced motion must drop pending delay, got {mid}"
        );
    }

    #[test]
    fn phase_coasts_to_cycle_boundary_and_settles_idle() {
        let t0 = Instant::now();
        let mut anim = Animator::new();
        let period = Duration::from_millis(800);

        // Idle at first sight -> 0.0 and not animating.
        step(&mut anim, t0, false);
        assert_eq!(anim.phase("cycle", false, period, Spring::SPATIAL), 0.0);
        anim.end_frame();
        assert!(!anim.is_animating());

        // Advance actively for 200ms (quarter cycle = 0.25).
        step(&mut anim, t0 + Duration::from_millis(16), false);
        let _ = anim.phase("cycle", true, period, Spring::SPATIAL);
        anim.end_frame();
        assert!(anim.is_animating());

        let t_mid = t0 + Duration::from_millis(216);
        step(&mut anim, t_mid, false);
        let mid = anim.phase("cycle", true, period, Spring::SPATIAL);
        anim.end_frame();
        assert!(mid > 0.1 && mid < 0.5, "expected partial cycle, got {mid}");

        // Stop active phase: must NOT snap to 0; must coast forward toward 1.0.
        let t_stop = t_mid + Duration::from_millis(16);
        step(&mut anim, t_stop, false);
        let coast0 = anim.phase("cycle", false, period, Spring::SPATIAL);
        anim.end_frame();
        assert!(
            coast0 > 0.1,
            "stopping active phase should not snap to 0, got {coast0}"
        );
        assert!(anim.is_animating());

        // Eventually completes the cycle and settles at 0fps.
        let t_done = t_stop + Duration::from_secs(3);
        step(&mut anim, t_done, false);
        let done = anim.phase("cycle", false, period, Spring::SPATIAL);
        anim.end_frame();
        assert_eq!(done, 0.0);
        assert!(!anim.is_animating());
    }

    #[test]
    fn generic_impulse_and_advance_cycle_settle_and_respect_reduce_motion() {
        let t0 = Instant::now();
        let mut anim = Animator::new();

        step(&mut anim, t0, false);
        anim.advance_cycle("cycle", Spring::SPATIAL);
        anim.impulse("scale", 1.0_f32, 4.5_f32, Spring::SPATIAL_EXPRESSIVE_FAST);
        anim.impulse(
            "offset",
            (0.0_f32, 0.0_f32),
            (180.0_f32, 0.0_f32),
            Spring::SPATIAL_FAST,
        );
        anim.end_frame();
        assert!(anim.is_animating());

        step(&mut anim, t0 + Duration::from_millis(24), false);
        let p = anim.phase("cycle", false, Duration::from_millis(800), Spring::SPATIAL);
        let s = anim.animate("scale", 1.0_f32, Spring::SPATIAL_EXPRESSIVE_FAST);
        let (dx, dy) = anim.animate("offset", (0.0_f32, 0.0_f32), Spring::SPATIAL_FAST);
        anim.end_frame();
        assert!(p > 0.02, "expected cycle to advance, got {p}");
        assert!(s > 1.03, "expected scalar impulse > 1.03, got {s}");
        assert!(dx > 0.5 && dy.abs() < 0.1, "dx={dx}, dy={dy}");

        // Settles cleanly at rest.
        step(&mut anim, t0 + Duration::from_secs(3), false);
        assert_eq!(
            anim.phase("cycle", false, Duration::from_millis(800), Spring::SPATIAL),
            0.0
        );
        assert!(
            (anim.animate("scale", 1.0_f32, Spring::SPATIAL_EXPRESSIVE_FAST) - 1.0).abs() < 0.01
        );
        let (dx_done, dy_done) = anim.animate("offset", (0.0_f32, 0.0_f32), Spring::SPATIAL_FAST);
        assert!(dx_done.abs() < 0.5 && dy_done.abs() < 0.5);
        anim.end_frame();
        assert!(!anim.is_animating());

        // Reduced motion: impulses and cycle advances are no-ops.
        let mut reduced = Animator::new();
        step(&mut reduced, t0, true);
        reduced.advance_cycle("cycle", Spring::SPATIAL);
        reduced.impulse("scale", 1.0_f32, 4.5_f32, Spring::SPATIAL_EXPRESSIVE_FAST);
        assert_eq!(
            reduced.phase("cycle", true, Duration::from_millis(800), Spring::SPATIAL),
            0.0
        );
        assert_eq!(
            reduced.animate("scale", 1.0_f32, Spring::SPATIAL_EXPRESSIVE_FAST),
            1.0
        );
        reduced.end_frame();
        assert!(!reduced.is_animating());
    }
}
