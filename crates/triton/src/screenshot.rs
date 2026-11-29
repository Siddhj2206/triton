//! What was just captured, and what to do with it. niri takes the picture with
//! its own screenshot UI; this is the card that follows.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use triton_design::icon::Icon;
use triton_design::material::{Material, ShadowToken};
use triton_design::metric;
use triton_design::metric::screenshot as m;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, ImageFit, ImageStyle, NodeKey, Rgba, SubtreeTransform, SurfaceAnchor,
    SurfaceKeyboard, SurfaceLayer, SurfaceSize, SurfaceSpec, ViewContext, box_, col, image, row,
    text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, IconButton, button, chip, icon_button,
};

use crate::pictures::PictureKey;
use crate::presence::{Presence, input_transparent};
use crate::shell::ShellMessage;
use crate::state::{BackendMode, ShellState, SurfaceRole};

/// How long the card stays, not counting time under the pointer.
pub const SCREENSHOT_HOLD: Duration = Duration::from_secs(5);

/// Room around the card for its shadow.
const GUTTER: f32 = 48.0;
/// Tall enough for the card with a thumbnail.
const EXTENT_H: u32 = 360;
/// How far the card rises as it arrives.
const RISE: f32 = 48.0;

/// What the user did with the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShotMsg {
    Open,
    ShowFolder,
    Delete,
    Close,
}

/// Size of a saved capture, read after the fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShotDetails {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

impl ShotDetails {
    /// Blocking: run it off the UI thread.
    pub(crate) fn read(path: &Path) -> Option<Self> {
        let (width, height) = ::image::ImageReader::open(path)
            .ok()?
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        let bytes = std::fs::metadata(path).ok()?.len();
        Some(Self {
            width,
            height,
            bytes,
        })
    }

    fn line(self) -> String {
        let size = if self.bytes >= 1_000_000 {
            format!("{:.1} MB", self.bytes as f64 / 1e6)
        } else {
            format!("{} kB", self.bytes.div_ceil(1000))
        };
        format!("{} × {} · {size}", self.width, self.height)
    }
}

/// The card on screen.
#[derive(Debug, Clone)]
pub struct Shot {
    /// `None` when niri only copied the picture.
    pub path: Option<PathBuf>,
    pub output: String,
    pub details: Option<ShotDetails>,
    title: String,
    pub(crate) presence: Presence,
    ends: Instant,
    held_since: Option<Instant>,
}

impl Shot {
    pub(crate) fn new(
        path: Option<PathBuf>,
        output: String,
        clock: &str,
        reduce_motion: bool,
        now: Instant,
    ) -> Self {
        Self {
            path,
            output,
            details: None,
            title: format!("Screenshot {clock}"),
            presence: Presence::entering(reduce_motion, now),
            ends: now + SCREENSHOT_HOLD,
            held_since: None,
        }
    }

    pub(crate) fn hold(&mut self, now: Instant) {
        self.held_since.get_or_insert(now);
    }

    pub(crate) fn release(&mut self, now: Instant) {
        if let Some(since) = self.held_since.take() {
            self.ends += now.saturating_duration_since(since);
        }
    }

    pub(crate) fn is_animating(&self, now: Instant) -> bool {
        !self.presence.is_settled(now) || (self.held_since.is_none() && !self.presence.is_exiting())
    }

    /// The part of the hold still to run, `1.0` to `0.0`.
    fn left(&self, now: Instant) -> f32 {
        let at = self.held_since.unwrap_or(now);
        let left = self.ends.saturating_duration_since(at);
        (left.as_secs_f32() / SCREENSHOT_HOLD.as_secs_f32()).clamp(0.0, 1.0)
    }

    /// The card's picture. The fake backend reads no files and draws one.
    pub(crate) fn picture(&self, real: bool) -> Option<PictureKey> {
        let path = self.path.clone()?;
        Some(if real {
            PictureKey::Shot(path)
        } else {
            PictureKey::Sample(4)
        })
    }
}

/// Bottom left; only the card takes the pointer.
pub fn surface_spec(output: &str) -> SurfaceSpec {
    SurfaceSpec {
        namespace: SurfaceRole::Screenshot.namespace().to_owned(),
        layer: SurfaceLayer::Overlay,
        anchor: SurfaceAnchor::BOTTOM | SurfaceAnchor::LEFT,
        margin: (0, 0, 0, 0),
        keyboard: SurfaceKeyboard::None,
        exclusive_zone: 0,
        sizing: SurfaceSize::StableExtent {
            width: (m::WIDTH + metric::bar::SIDE + GUTTER) as u32,
            height: EXTENT_H,
        },
        shaped_input: true,
        output: Some(output.to_owned()),
        ..SurfaceSpec::default()
    }
}

const CARD: &str = "shot";

fn key(part: &str) -> NodeKey {
    NodeKey::named(&format!("{CARD}-{part}"))
}

fn send(message: ShotMsg) -> Box<dyn Fn() -> ShellMessage> {
    Box::new(move || ShellMessage::Screenshot(message))
}

fn round(
    which: &str,
    icon: Icon,
    size: ButtonSize,
    message: ShotMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    icon_button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: key(which),
            icon,
            toggled: false,
            tone: ButtonTone::Veil,
            size,
            disabled: false,
            on_click: Some(send(message)),
        },
    )
}

/// The name and size, with "Copied" or, under the pointer, a close button.
fn heading(shot: &Shot, state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    let muted = Rgba::from_color(s.on_surface_variant);
    let line = match (&shot.path, shot.details) {
        (None, _) => Some("Not saved to a file".to_owned()),
        (Some(_), details) => details.map(ShotDetails::line),
    };
    let names = col()
        .flex_grow(1.0)
        .min_w(0.0)
        .clip()
        .child(text(
            shot.title.clone(),
            TypeStyle::LABEL_L,
            Rgba::from_color(s.on_surface),
        ))
        .child_opt(line.map(|line| text(line, TypeStyle::MONO, muted)));
    let trailing = if ctx.interaction.is_hovered_within(key("card")) {
        round(
            "close",
            Icon::Close,
            ButtonSize::S,
            ShotMsg::Close,
            state,
            ctx,
        )
    } else {
        chip(
            &state.theme,
            Chip {
                key: key("copied"),
                label: "Copied".to_owned(),
                icon: Some(Icon::Check),
                kind: ChipKind::Tag,
                selected: true,
                ..Chip::default()
            },
        )
    };
    row()
        .w_full()
        .items_center()
        .gap(m::GAP)
        .px(m::TEXT_INSET)
        .child(names)
        .child(trailing)
}

fn actions(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let open = button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: key("open"),
            label: "Open".to_owned(),
            lead_icon: Some(Icon::OpenInNew),
            on_click: Some(send(ShotMsg::Open)),
            ..Button::default()
        },
    )
    .flex_grow(1.0);
    row()
        .w_full()
        .gap(m::GAP)
        .child(open)
        .child(round(
            "folder",
            Icon::FolderOpen,
            ButtonSize::M,
            ShotMsg::ShowFolder,
            state,
            ctx,
        ))
        .child(round(
            "delete",
            Icon::Delete,
            ButtonSize::M,
            ShotMsg::Delete,
            state,
            ctx,
        ))
}

/// How long is left, as a flat line.
fn countdown(left: f32, state: &ShellState) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    let width = m::WIDTH - 2.0 * m::PAD - 2.0 * m::TEXT_INSET;
    row().w_full().px(m::TEXT_INSET).child(
        row()
            .size(width, m::PROGRESS)
            .rounded(m::PROGRESS / 2.0)
            .bg(Rgba::from_color(s.secondary_container))
            .child(
                box_()
                    .size(width * left, m::PROGRESS)
                    .rounded(m::PROGRESS / 2.0)
                    .bg(Rgba::from_color(s.primary)),
            ),
    )
}

pub fn view(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let Some(shot) = &state.screenshot else {
        return box_();
    };
    let s = &state.theme.scheme;
    let inner = m::WIDTH - 2.0 * m::PAD;
    let real = state.backend == BackendMode::RealServices;
    let picture = shot.picture(real).map(|picture| {
        let frame = box_()
            .size(inner, m::THUMB)
            .rounded(m::THUMB_RADIUS)
            .bg(Rgba::from_color(s.surface_container_highest))
            .clip();
        match state.pictures.get(&picture) {
            Some(id) => frame.child(
                image(
                    id,
                    ImageStyle {
                        fit: ImageFit::Contain,
                        ..ImageStyle::default()
                    },
                )
                .size(inner, m::THUMB)
                .rounded(m::THUMB_RADIUS),
            ),
            None => frame,
        }
    });
    let saved = shot.path.is_some();
    let mut card = col()
        .id(key("card"))
        .hoverable()
        .w(m::WIDTH)
        .p(m::PAD)
        .gap(m::GAP)
        .rounded(m::RADIUS)
        .material(Material::Glass, &state.theme)
        .shadow(ShadowToken::FLOATING)
        .child_opt(picture)
        .child(heading(shot, state, ctx));
    if saved {
        card = card.child(actions(state, ctx));
    }
    card = card.child(countdown(shot.left(ctx.now), state));

    let progress = shot.presence.progress(ctx.now);
    let rise = if state.reduce_motion {
        0.0
    } else {
        (1.0 - progress) * RISE
    };
    let card = card.transform(SubtreeTransform {
        translate_y: rise,
        opacity: progress.clamp(0.0, 1.0),
        ..SubtreeTransform::IDENTITY
    });
    let card = if shot.presence.is_exiting() {
        input_transparent(card)
    } else {
        card
    };
    col()
        .w_full()
        .h_full()
        .justify_end()
        .p(Edges::new(0.0, 0.0, metric::bar::SIDE, metric::bar::SIDE))
        .child(card)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_line_reads_in_kilobytes_or_megabytes() {
        let at = |bytes| ShotDetails {
            width: 700,
            height: 480,
            bytes,
        };
        assert_eq!(at(640_000).line(), "700 × 480 · 640 kB");
        assert_eq!(at(2_400_000).line(), "700 × 480 · 2.4 MB");
    }
}
