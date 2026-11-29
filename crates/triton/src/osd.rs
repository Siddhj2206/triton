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
use triton_design::color::Color;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::metric;
use triton_design::motion::Spring;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    DropShadow, Edges, Element, FontSpec, ImageId, ImageStyle, NodeKey, Rgba, SubtreeTransform,
    SurfaceAnchor, SurfaceKeyboard, SurfaceLayer, SurfaceSize, SurfaceSpec, Theme, ViewContext,
    box_, col, icon, image, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, Progress, button, panel, shadow_gutter, wavy_progress,
};

use crate::presence::{Presence, REAP_INTERVAL, input_transparent};
use crate::shell::ShellMessage;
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

/// Hold for the one OSD with a button.
pub const OSD_ACTION_HOLD: Duration = Duration::from_secs(6);

/// Re-check cadence while the exit morph is in flight.
pub const OSD_REAP_INTERVAL: Duration = REAP_INTERVAL;

/// Stable max extent for the pill: the layer surface and EGL buffer are
/// allocated once so every payload switch and level change morphs in place.
const OSD_EXTENT_W: u32 = 420;
const OSD_EXTENT_H: u32 = 168;

/// Typed payload displayed by the morph-in-place OSD pill.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum OsdPayload {
    Volume {
        level: f32,
        muted: bool,
    },
    Brightness {
        level: f32,
    },
    Mic {
        muted: bool,
    },
    KeyboardLayout {
        name: String,
    },
    Workspace {
        label: String,
    },
    LowBattery {
        percent: u8,
        /// Time to empty, when the battery says.
        #[serde(default)]
        minutes: Option<u32>,
    },
    /// What a media key left playing.
    Track {
        title: String,
        artist: String,
        playing: bool,
    },
}

/// The last battery level warned about stays until the charger is in.
const EMPTY_BATTERY: u8 = 5;

impl OsdPayload {
    /// How long this stays up; `None` until something dismisses it.
    pub fn hold(&self) -> Option<Duration> {
        match self {
            Self::Mic { muted: true } => None,
            Self::LowBattery { percent, .. } if *percent <= EMPTY_BATTERY => None,
            Self::LowBattery { .. } => Some(OSD_ACTION_HOLD),
            _ => Some(OSD_HOLD_DURATION),
        }
    }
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
/// extent and reports input regions only for `captures_input` elements. Only
/// the battery warning has one, its button; everything else lets the pointer
/// through.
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
        ..SurfaceSpec::default()
    }
}

/// Render the OSD pill for `state` at `ctx.now`. `saver` offers the power
/// saver button on the battery warning.
pub fn view(
    state: &OsdState,
    theme: &Theme,
    reduce_motion: bool,
    saver: bool,
    art: Option<ImageId>,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let Content {
        element,
        width,
        start,
        end,
        interactive,
    } = payload_content(&state.payload, theme, saver, art, ctx);
    // One pill: it reshapes in place when the payload changes.
    let width = ctx.anim.spring_px(
        NodeKey::named("osd-width"),
        start + width + end,
        Spring::SPATIAL_FAST,
    );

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
            .w(width)
            .h(metric::osd::HEIGHT)
            .p(Edges::new(0.0, 0.0, 0.0, start))
            .justify_center()
            .clip()
            .child(element),
    )
    .m(Edges::new(
        0.0,
        0.0,
        metric::osd::BOTTOM - gutter.bottom,
        0.0,
    ))
    .transform(tf);

    // A column, so the pill is centred across and sits at the bottom.
    let root = col()
        .w_full()
        .h_full()
        .items_center()
        .justify_end()
        .child(pill);
    if interactive {
        root
    } else {
        input_transparent(root)
    }
}

/// The space that centres something `size` high in the pill: round things sit
/// as far from the end of the pill as from its top and bottom.
const fn inset(size: f32) -> f32 {
    (metric::osd::HEIGHT - size) * 0.5
}

/// What the pill holds. `start` and `end` are the space before and after it.
struct Content {
    element: Element<ShellMessage>,
    width: f32,
    start: f32,
    end: f32,
    interactive: bool,
}

/// The disc before the content: a quiet circle, or a warm wave when something
/// is off or wrong.
fn disc(glyph: Icon, tone: Disc, theme: &Theme) -> Element<ShellMessage> {
    let s = &theme.scheme;
    let (fill, ink) = match tone {
        Disc::Quiet => (theme.veil(), Rgba::from_color(s.on_surface)),
        Disc::Off => (
            Rgba::from_color(s.tertiary_container),
            Rgba::from_color(s.on_tertiary_container),
        ),
        Disc::Warning => (
            Rgba::from_color(s.error_container),
            Rgba::from_color(s.on_error_container),
        ),
    };
    let size = metric::osd::DISC;
    let shape = box_()
        .size(size, size)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .bg(fill);
    let shape = if tone == Disc::Quiet {
        shape.rounded(size * 0.5).smoothing(0.0)
    } else {
        shape.wave()
    };
    shape.child(icon(glyph, IconStyle::Filled, SIZE.icon_m, ink))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Disc {
    Quiet,
    Off,
    Warning,
}

/// The disc, then `body`, spaced as one row `width` wide beside the disc.
fn beside(disc: Element<ShellMessage>, body: Element<ShellMessage>, width: f32) -> Content {
    let element = row()
        .gap(metric::osd::GAP)
        .items_center()
        .child(disc)
        .child(body);
    Content {
        element,
        width: metric::osd::DISC + metric::osd::GAP + width,
        start: metric::osd::PAD_START,
        end: metric::osd::PAD_END,
        interactive: false,
    }
}

fn level_content(glyph: Icon, level: f32, theme: &Theme, ctx: &mut ViewContext<'_>) -> Content {
    let level = level.clamp(0.0, 1.0);
    // Room for the widest reading, so the pill holds still while it changes.
    // Centred in it, a shorter one keeps even space on both sides.
    let value = measure("100", TypeStyle::NUMERAL, ctx);
    let body = row()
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
        .child(row().w(value).justify_center().child(text(
            format!("{:.0}", level * 100.0),
            TypeStyle::NUMERAL,
            theme.scheme.on_surface,
        )));
    // The number sits between equal gaps: after the level and before the end.
    Content {
        end: metric::osd::GAP,
        ..beside(
            disc(glyph, Disc::Quiet, theme),
            body,
            metric::osd::LEVEL + metric::osd::GAP + value,
        )
    }
}

fn measure(value: &str, style: TypeStyle, ctx: &mut ViewContext<'_>) -> f32 {
    ctx.text
        .measure_caret_x(value, value.len(), &FontSpec::from(style))
        .ceil()
}

/// Muted: the wave goes flat and empty.
fn muted_content(theme: &Theme, ctx: &mut ViewContext<'_>) -> Content {
    let label = "Muted";
    let wide = measure(label, TypeStyle::LABEL_L, ctx);
    let track = box_()
        .size(metric::osd::LEVEL, metric::osd::STROKE)
        .rounded(metric::osd::STROKE * 0.5)
        .smoothing(0.0)
        .bg(theme.veil());
    let body = row()
        .gap(metric::osd::GAP)
        .items_center()
        .child(track)
        .child(text(label, TypeStyle::LABEL_L, theme.scheme.on_surface));
    beside(
        disc(Icon::VolumeOff, Disc::Off, theme),
        body,
        metric::osd::LEVEL + metric::osd::GAP + wide,
    )
}

/// One or two lines of text, no wider than `TEXT_MAX`.
fn lines(
    title: String,
    title_style: TypeStyle,
    detail: Option<String>,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> (Element<ShellMessage>, f32) {
    let mut width = measure(&title, title_style, ctx);
    let mut column = col().child(text(title, title_style, theme.scheme.on_surface));
    if let Some(detail) = detail {
        width = width.max(measure(&detail, TypeStyle::BODY_S, ctx));
        column = column.child(text(
            detail,
            TypeStyle::BODY_S,
            theme.scheme.on_surface_variant,
        ));
    }
    let width = width.min(metric::osd::TEXT_MAX);
    (column.w(width).clip(), width)
}

/// `German` is `GE`; a variant in brackets, as in `English (US)`, wins.
fn layout_code(name: &str) -> String {
    let bracketed = name
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(code, _)| code)
        .filter(|code| code.len() <= 3);
    bracketed
        .unwrap_or(name)
        .chars()
        .take(if bracketed.is_some() { 3 } else { 2 })
        .flat_map(char::to_uppercase)
        .collect()
}

/// Three waves, the current workspace in the middle.
fn workspace_content(label: &str, theme: &Theme) -> Content {
    let wave = |size: f32, fill: Color| {
        box_()
            .size(size, size)
            .items_center()
            .justify_center()
            .wave()
            .bg(Rgba::from_color(fill))
    };
    let side = || {
        wave(
            metric::osd::RING_SIDE,
            theme.scheme.surface_container_highest,
        )
    };
    let current = wave(metric::osd::RING_DISC, theme.scheme.primary).child(text(
        label.to_owned(),
        TypeStyle::NUMERAL,
        theme.scheme.on_primary,
    ));
    let element = row()
        .gap(metric::osd::RING_GAP)
        .items_center()
        .child(side())
        .child(current)
        .child(side());
    let side = inset(metric::osd::RING_SIDE);
    Content {
        element,
        width: metric::osd::RING_DISC + 2.0 * (metric::osd::RING_SIDE + metric::osd::RING_GAP),
        start: side,
        end: side,
        interactive: false,
    }
}

fn battery_content(
    percent: u8,
    minutes: Option<u32>,
    saver: bool,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Content {
    let (text_lines, text_width) = lines(
        format!("Battery {percent}%"),
        TypeStyle::LABEL_L,
        minutes.map(time_left),
        theme,
        ctx,
    );
    let warning = disc(Icon::BatteryAlert, Disc::Warning, theme);
    if !saver {
        return beside(warning, text_lines, text_width);
    }
    let label = "Saver";
    let button_width = measure(label, TypeStyle::LABEL_L, ctx) + 2.0 * metric::button::PAD_S;
    let press = button(
        theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("osd-saver"),
            label: label.to_owned(),
            lead_icon: None,
            tone: ButtonTone::Filled,
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(Box::new(|| ShellMessage::PowerSaver)),
        },
    )
    .w(button_width);
    let body = row()
        .gap(metric::osd::GAP)
        .items_center()
        .child(text_lines)
        .child(press);
    Content {
        end: inset(SIZE.control_s),
        interactive: true,
        ..beside(warning, body, text_width + metric::osd::GAP + button_width)
    }
}

fn time_left(minutes: u32) -> String {
    match (minutes + 30) / 60 {
        _ if minutes < 60 => format!("About {minutes} minutes left"),
        1 => "About 1 hour left".to_owned(),
        hours => format!("About {hours} hours left"),
    }
}

fn volume_glyph(level: f32) -> Icon {
    match level {
        l if l <= 0.0 => Icon::VolumeMute,
        l if l < 0.5 => Icon::VolumeDown,
        _ => Icon::VolumeUp,
    }
}

fn brightness_glyph(level: f32) -> Icon {
    match level {
        l if l < 0.34 => Icon::BrightnessLow,
        l if l < 0.67 => Icon::BrightnessMedium,
        _ => Icon::BrightnessHigh,
    }
}

/// What the pill holds, how wide that is, and whether it takes the pointer.
fn payload_content(
    payload: &OsdPayload,
    theme: &Theme,
    saver: bool,
    art: Option<ImageId>,
    ctx: &mut ViewContext<'_>,
) -> Content {
    match payload {
        OsdPayload::Volume { muted: true, .. } => muted_content(theme, ctx),
        OsdPayload::Volume { level, .. } => level_content(volume_glyph(*level), *level, theme, ctx),
        OsdPayload::Brightness { level } => {
            level_content(brightness_glyph(*level), *level, theme, ctx)
        }
        OsdPayload::Mic { muted } => {
            let (glyph, tone, label) = if *muted {
                (Icon::MicOff, Disc::Warning, "Microphone off")
            } else {
                (Icon::Mic, Disc::Quiet, "Microphone on")
            };
            let (body, width) = lines(label.to_owned(), TypeStyle::LABEL_L, None, theme, ctx);
            beside(disc(glyph, tone, theme), body, width)
        }
        OsdPayload::KeyboardLayout { name } => {
            let (body, width) = lines(
                layout_code(name),
                TypeStyle::TITLE_L,
                Some(name.clone()),
                theme,
                ctx,
            );
            beside(disc(Icon::Keyboard, Disc::Quiet, theme), body, width)
        }
        OsdPayload::Workspace { label } => workspace_content(label, theme),
        OsdPayload::LowBattery { percent, minutes } => {
            battery_content(*percent, *minutes, saver, theme, ctx)
        }
        OsdPayload::Track {
            title,
            artist,
            playing,
        } => track_content(title, artist, *playing, art, theme, ctx),
    }
}

/// The cover, what it is, and whether it is playing.
fn track_content(
    title: &str,
    artist: &str,
    playing: bool,
    art: Option<ImageId>,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Content {
    let size = metric::osd::DISC;
    let cover = match art {
        Some(id) => image(id, ImageStyle::default())
            .size(size, size)
            .flex_shrink(0.0)
            .wave(),
        None => disc(Icon::MusicNote, Disc::Off, theme),
    };
    let artist = (!artist.is_empty()).then(|| artist.to_owned());
    let (body, width) = lines(title.to_owned(), TypeStyle::LABEL_L, artist, theme, ctx);
    let glyph = if playing {
        Icon::PlayArrow
    } else {
        Icon::Pause
    };
    let body = row()
        .gap(metric::osd::GAP)
        .items_center()
        .child(body)
        .child(icon(
            glyph,
            IconStyle::Filled,
            SIZE.icon_m,
            Rgba::from_color(theme.scheme.on_surface),
        ));
    Content {
        // The glyph has air inside its box, which makes up the difference.
        end: metric::osd::GAP,
        ..beside(cover, body, width + metric::osd::GAP + SIZE.icon_m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_warnings_outstay_the_usual_hold() {
        assert_eq!(OsdPayload::Mic { muted: true }.hold(), None);
        let battery = |percent| OsdPayload::LowBattery {
            percent,
            minutes: None,
        };
        assert_eq!(battery(18).hold(), Some(OSD_ACTION_HOLD));
        assert_eq!(battery(5).hold(), None);
        assert_eq!(
            OsdPayload::Mic { muted: false }.hold(),
            Some(OSD_HOLD_DURATION)
        );
    }

    #[test]
    fn layouts_and_times_read_short() {
        assert_eq!(layout_code("English (US)"), "US");
        assert_eq!(layout_code("English (Dvorak)"), "EN");
        assert_eq!(layout_code("German"), "GE");
        assert_eq!(time_left(40), "About 40 minutes left");
        assert_eq!(time_left(70), "About 1 hour left");
        assert_eq!(time_left(100), "About 2 hours left");
    }
}
