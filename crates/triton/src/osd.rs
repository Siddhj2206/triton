//! Morph-in-place Glass OSD: payloads, presence state, surface spec, and view.
//!
//! A single pill on `Layer::Overlay` (`SurfaceSize::StableExtent` + shaped
//! input) mounted on the focused output. Payload switches and level changes
//! morph in place — the surface id never changes, so the compositor keeps the
//! same layer surface and EGL buffer. Hold expiry starts an exit morph; the
//! surface stays mounted until the morph settles, then unmounts cleanly.
//!
//! The pill holds no interactive elements, so `BuiltFrame::input_rects` stays
//! empty and every click and drag passes through to windows underneath.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use triton_design::icon::Icon;
use triton_design::material::{Material, ShadowToken};
use triton_design::metric;
use triton_design::shape::RADII;
use triton_design::typography::TypeStyle;
use triton_engine::{
    DropShadow, Edges, Element, NodeKey, SubtreeTransform, SurfaceAnchor, SurfaceKeyboard,
    SurfaceLayer, SurfaceSize, SurfaceSpec, Theme, ViewContext, box_, row, text,
};
use triton_kit::{Progress, icon_disc_styled, panel, shadow_gutter, wavy_progress};

use crate::presence::{Presence, REAP_INTERVAL, input_transparent};
use crate::state::SurfaceRole;
use crate::timer::TimerTag;

/// Timer tag for the 1.2 s hold deadline (re-armed on every OSD event).
pub const TIMER_OSD_HIDE: u32 = TimerTag::OsdHide.to_u32();

/// Timer tag polled while the exit morph settles before unmounting.
///
/// Springs have no fixed duration, so `on_timer` re-arms this tag until
/// [`OsdState::is_settled`] reports the exit morph is done.
pub const TIMER_OSD_REAP: u32 = TimerTag::OsdReap.to_u32();

/// OSD hold duration after the latest event (`docs/design-spec.md`: 1.2 s).
pub const OSD_HOLD_DURATION: Duration = Duration::from_millis(1200);

/// Re-check cadence while the exit morph is in flight.
pub const OSD_REAP_INTERVAL: Duration = REAP_INTERVAL;

/// Stable max extent for the pill: the layer surface and EGL buffer are
/// allocated once so every payload switch and level change morphs in place.
const OSD_EXTENT_W: u32 = 420;
const OSD_EXTENT_H: u32 = 168;

/// Width of the slot next to the icon disc: level, gap and value, so every
/// payload gives the same pill.
const CONTENT_W: f32 = metric::osd::LEVEL + metric::osd::GAP + metric::osd::VALUE;

/// Typed payload displayed by the morph-in-place OSD pill.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum OsdPayload {
    Volume { level: f32, muted: bool },
    Brightness { level: f32 },
    Mic { muted: bool },
    KeyboardLayout { name: String },
    Workspace { label: String },
    LowBattery { percent: u8 },
}

/// Active OSD state: the payload, the output the pill is bound to, and the
/// presence animation that drives the enter/exit morph.
#[derive(Debug, Clone, PartialEq)]
pub struct OsdState {
    pub payload: OsdPayload,
    /// Compositor output name the pill is bound to.
    pub output: String,
    /// Logical visibility: `true` while shown, `false` while the exit morph is
    /// in flight. The surface stays mounted until reaped.
    pub visible: bool,
    presence: Presence,
}

impl OsdState {
    /// Begin a fresh OSD: mounts at presence 0 and morphs in toward 1.
    pub fn entering(
        payload: OsdPayload,
        output: String,
        reduce_motion: bool,
        now: Instant,
    ) -> Self {
        Self {
            payload,
            output,
            visible: true,
            presence: Presence::entering(reduce_motion, now),
        }
    }

    /// Update the payload in place and morph back to fully shown — used for
    /// repeat events and mid-exit revivals without surface teardown. The
    /// spring keeps its velocity, so interrupted exits never jump.
    pub fn show(&mut self, payload: OsdPayload, output: String, now: Instant) {
        self.payload = payload;
        self.output = output;
        self.visible = true;
        self.presence.show(now);
    }

    /// Begin the exit morph; the surface stays mounted until
    /// [`Self::is_settled`], then is unmounted by the reap timer.
    pub fn dismiss(&mut self, now: Instant) {
        self.visible = false;
        self.presence.dismiss(now);
    }

    /// `true` once the exit morph was requested.
    pub fn is_exiting(&self) -> bool {
        self.presence.is_exiting()
    }

    /// `true` when the presence channel reached its target — safe to unmount
    /// when exiting, done animating when entering.
    pub fn is_settled(&self, now: Instant) -> bool {
        self.presence.is_settled(now)
    }

    /// Swap the morph motion when the global `reduce_motion` flag flips,
    /// without jumping the in-flight value.
    pub fn set_reduce_motion(&mut self, reduce_motion: bool, now: Instant) {
        self.presence.set_reduce_motion(reduce_motion, now);
    }

    /// Current morph progress. The spatial spring may overshoot `1.0`
    /// slightly; callers clamp for opacity and let the overshoot read as the
    /// spring's settle.
    pub fn progress(&self, now: Instant) -> f32 {
        self.presence.progress(now)
    }
}

/// [`SurfaceSpec`] for the OSD pill on `output_name`.
///
/// `StableExtent` + `shaped_input`: the surface is allocated once at max
/// extent and reports input regions only for `captures_input` elements — of
/// which the pill has none, so it is fully pointer-transparent.
pub fn surface_spec(output_name: &str) -> SurfaceSpec {
    SurfaceSpec {
        namespace: SurfaceRole::Osd.namespace().to_owned(),
        layer: SurfaceLayer::Overlay,
        anchor: SurfaceAnchor::BOTTOM,
        margin: (0, 0, 0, 0),
        keyboard: SurfaceKeyboard::None,
        exclusive_zone: 0,
        sizing: SurfaceSize::StableExtent {
            width: OSD_EXTENT_W,
            height: OSD_EXTENT_H,
        },
        shaped_input: true,
        output: Some(output_name.to_owned()),
    }
}

/// Render the OSD pill for `state` at `ctx.now`.
///
/// Composes `triton-kit` components only (`panel`, `icon_disc_styled`,
/// `wavy_progress`, `shadow_gutter`) and mounts no interactive elements, so
/// `input_rects` stays empty while the Glass panel reports `blur_rects`.
pub fn view<M>(
    state: &OsdState,
    theme: &Theme,
    reduce_motion: bool,
    ctx: &mut ViewContext<'_>,
) -> Element<M> {
    let content = payload_content(&state.payload, theme, ctx);

    let progress = state.progress(ctx.now).clamp(0.0, 1.0);
    // reduce_motion: 120 ms opacity fade only. Otherwise a spring morph —
    // scale up and rise while fading in (the progress spring overshoots a
    // touch, which reads as the settle).
    let tf = if reduce_motion {
        SubtreeTransform {
            opacity: progress,
            ..SubtreeTransform::IDENTITY
        }
    } else {
        SubtreeTransform {
            translate_x: 0.0,
            translate_y: (1.0 - progress) * metric::osd::RISE,
            scale: metric::osd::ENTER_SCALE + (1.0 - metric::osd::ENTER_SCALE) * progress,
            opacity: progress,
            ..SubtreeTransform::IDENTITY
        }
    };

    // The shadow gutter is deeper than the gap to the screen edge, so it hangs
    // off the bottom of the surface and the pill itself sits `osd::BOTTOM` up.
    let gutter = DropShadow::from(ShadowToken::FLOATING).gutter();
    let pill = shadow_gutter(
        panel(Material::Glass, RADII.full, theme)
            .h(metric::osd::HEIGHT)
            .p(Edges::new(
                0.0,
                metric::osd::PAD_END,
                0.0,
                metric::osd::PAD_START,
            ))
            .justify_center()
            .child(content),
    )
    .m(Edges::new(
        0.0,
        0.0,
        metric::osd::BOTTOM - gutter.bottom,
        0.0,
    ))
    .transform(tf);

    input_transparent(
        box_()
            .w_full()
            .h_full()
            .items_center()
            .justify_end()
            .child(pill),
    )
}

/// Icon disc + payload slot (progress track or label), uniform across
/// payloads so switches morph inside stable chrome.
fn payload_content<M>(
    payload: &OsdPayload,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<M> {
    let (glyph, slot) = match payload {
        OsdPayload::Volume { level, muted } => (
            if *muted {
                Icon::VolumeOff
            } else {
                Icon::VolumeUp
            },
            Slot::Level {
                level: level.clamp(0.0, 1.0),
                value: if *muted {
                    "Muted".to_owned()
                } else {
                    percent_text(*level)
                },
            },
        ),
        OsdPayload::Brightness { level } => (
            Icon::BrightnessHigh,
            Slot::Level {
                level: level.clamp(0.0, 1.0),
                value: percent_text(*level),
            },
        ),
        OsdPayload::Mic { muted } => (
            if *muted { Icon::MicOff } else { Icon::Mic },
            Slot::Label(if *muted {
                "Microphone muted".to_owned()
            } else {
                "Microphone on".to_owned()
            }),
        ),
        OsdPayload::KeyboardLayout { name } => (Icon::Keyboard, Slot::Label(name.clone())),
        OsdPayload::Workspace { label } => (Icon::GridView, Slot::Label(label.clone())),
        OsdPayload::LowBattery { percent } => (
            Icon::BatteryAlert,
            Slot::Label(format!("Battery {percent}%")),
        ),
    };

    let disc = if matches!(payload, OsdPayload::LowBattery { .. }) {
        icon_disc_styled(
            glyph,
            metric::osd::DISC,
            theme.scheme.error_container,
            theme.scheme.on_error_container,
        )
    } else {
        icon_disc_styled(
            glyph,
            metric::osd::DISC,
            theme.scheme.secondary_container,
            theme.scheme.on_secondary_container,
        )
    };

    let value_style = if matches!(payload, OsdPayload::Volume { muted: true, .. }) {
        TypeStyle::LABEL_L
    } else {
        TypeStyle::NUMERAL
    };

    let slot_el = match slot {
        Slot::Level { level, value } => row()
            .w(CONTENT_W)
            .gap(metric::osd::GAP)
            .items_center()
            .child(wavy_progress(
                NodeKey::named("osd-progress"),
                metric::osd::LEVEL,
                metric::osd::STROKE,
                Progress::Determinate(level),
                theme,
                ctx.anim,
            ))
            .child(row().w(metric::osd::VALUE).justify_end().child(text(
                value,
                value_style,
                theme.scheme.on_surface,
            ))),
        Slot::Label(label) => row().w(CONTENT_W).clip().items_center().child(text(
            label,
            TypeStyle::LABEL_L,
            theme.scheme.on_surface,
        )),
    };

    row()
        .gap(metric::osd::GAP)
        .items_center()
        .child(disc)
        .child(slot_el)
}

fn percent_text(level: f32) -> String {
    format!("{:.0}", level.clamp(0.0, 1.0) * 100.0)
}

enum Slot {
    Level { level: f32, value: String },
    Label(String),
}
