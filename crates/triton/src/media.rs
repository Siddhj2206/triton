//! What is playing: which player the shell speaks for, where it has got to,
//! and the pill it gets in the middle of the bar.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use triton_engine::ui::ClickHandler;

use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::media as m;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, ImageStyle, NodeKey, Rgba, Spring, ViewContext, box_, icon, image, row, text,
};
use triton_kit::{ButtonSize, ButtonTone, IconButton, MeterMode, icon_button, level_meter};
use triton_services::{MediaAction, MediaPlayer, Repeat};

use crate::keys::KeyPress;
use crate::pictures::PictureKey;
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::surfaces::bar;
use crate::surfaces::panel::centre::CentreView;

/// A paused player leaves the bar after this long, and returns when it plays.
pub const PAUSE_FADE: Duration = Duration::from_mins(2);

/// What the user asked of a player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaMsg {
    /// Show the player in the centre panel, or put it away.
    Open,
    Act(String, MediaAction),
    /// Jump to this many thousandths of the track.
    Seek(String, u16),
    Shuffle(String),
    /// Off, the whole list, one track.
    Repeat(String),
    Volume(String, u8),
    /// Make this player the one the pill speaks for.
    Choose(String),
    /// Keyboard on the music view.
    Key(KeyPress),
}

pub(crate) fn send(message: MediaMsg) -> ClickHandler<ShellMessage> {
    ClickHandler::new(move || ShellMessage::Media(message.clone()))
}

/// The next mode the repeat button switches to.
pub(crate) fn next_repeat(repeat: Repeat) -> Repeat {
    match repeat {
        Repeat::Off => Repeat::All,
        Repeat::All => Repeat::One,
        Repeat::One => Repeat::Off,
    }
}

/// Where a player was, and when it said so.
#[derive(Debug, Clone)]
struct Mark {
    title: String,
    playing: bool,
    position_us: u64,
    at: Instant,
}

#[derive(Debug, Clone, Default)]
pub struct Media {
    chosen: Option<String>,
    marks: HashMap<String, Mark>,
    /// Paused for too long to keep a place on the bar.
    pub faded: bool,
}

impl Media {
    /// The player the shell speaks for: the one that last started or was
    /// picked, else one that is playing, else the first.
    pub fn current<'a>(&self, players: &'a [MediaPlayer]) -> Option<&'a MediaPlayer> {
        players
            .iter()
            .find(|p| Some(&p.id) == self.chosen.as_ref())
            .or_else(|| players.iter().find(|p| p.playing))
            .or_else(|| players.first())
    }

    /// The player to show on the bar, if any.
    pub fn on_bar<'a>(&self, players: &'a [MediaPlayer]) -> Option<&'a MediaPlayer> {
        self.current(players).filter(|_| !self.faded)
    }

    /// Take in what the players now report. One that starts playing takes over.
    pub(crate) fn sync(&mut self, players: &[MediaPlayer], now: Instant) {
        for player in players {
            let mark = self.marks.get(&player.id);
            if player.playing && mark.is_none_or(|m| !m.playing) {
                self.chosen = Some(player.id.clone());
                self.faded = false;
            }
            let moved = mark.is_none_or(|m| {
                m.playing != player.playing
                    || m.position_us != player.position_us
                    || m.title != player.title
            });
            if moved {
                let mark = Mark {
                    title: player.title.clone(),
                    playing: player.playing,
                    position_us: player.position_us,
                    at: now,
                };
                self.marks.insert(player.id.clone(), mark);
            }
        }
        let here: HashSet<&str> = players.iter().map(|p| p.id.as_str()).collect();
        self.marks.retain(|id, _| here.contains(id.as_str()));
        if self.chosen.as_deref().is_some_and(|id| !here.contains(id)) {
            self.chosen = None;
        }
        if players.is_empty() {
            self.faded = false;
        }
    }

    pub(crate) fn choose(&mut self, id: String) {
        self.chosen = Some(id);
        self.faded = false;
    }

    /// Players do not report their position unasked, so it is worked out.
    pub(crate) fn position_us(&self, player: &MediaPlayer, now: Instant) -> u64 {
        let since = self.marks.get(&player.id).filter(|m| m.playing);
        let moved = since.map_or(0, |m| {
            u64::try_from(now.saturating_duration_since(m.at).as_micros()).unwrap_or(u64::MAX)
        });
        let position = player.position_us.saturating_add(moved);
        if player.length_us > 0 {
            position.min(player.length_us)
        } else {
            position
        }
    }
}

/// `1:12`, or `1:02:03` past the hour.
pub(crate) fn clock(microseconds: u64) -> String {
    let s = microseconds / 1_000_000;
    let (h, min, rest) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{min:02}:{rest:02}")
    } else {
        format!("{min}:{rest:02}")
    }
}

pub(crate) fn art_key(player: &MediaPlayer) -> Option<PictureKey> {
    Some(PictureKey::File(player.art_path.as_ref()?.into()))
}

/// The cover in the wave, or a note in it when there is none.
pub(crate) fn art(player: &MediaPlayer, size: f32, state: &ShellState) -> Element<ShellMessage> {
    let loaded = art_key(player).and_then(|key| state.pictures.get(&key));
    let scheme = &state.theme.scheme;
    match loaded {
        Some(id) => image(id, ImageStyle::default())
            .size(size, size)
            .flex_shrink(0.0)
            .wave(),
        None => box_()
            .size(size, size)
            .flex_shrink(0.0)
            .items_center()
            .justify_center()
            .bg(Rgba::from_color(scheme.tertiary_container))
            .wave()
            .child(icon(
                Icon::MusicNote,
                IconStyle::Filled,
                size * 0.5,
                scheme.on_tertiary_container,
            )),
    }
}

fn transport(
    key: &str,
    glyph: Icon,
    tone: ButtonTone,
    message: MediaMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    icon_button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(key),
            icon: glyph,
            toggled: false,
            tone,
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(send(message)),
        },
    )
}

/// A button that is only there while the pill is hovered, widening into place.
/// It carries its own `space` to the play button, so a closed slot takes no
/// room at all.
fn sliding(
    key: &str,
    out: bool,
    button: Element<ShellMessage>,
    space: Edges,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let key = NodeKey::named(key);
    let full = SIZE.control_s + space.left + space.right;
    let width = if out { full } else { 0.0 };
    let width = ctx.anim.spring_px(key, width, Spring::SPATIAL).max(0.0);
    box_()
        .w(width)
        .h(SIZE.control_s)
        .flex_shrink(0.0)
        .clip()
        .child(row().flex_shrink(0.0).p(space).child(button))
}

/// How much of the pill there is room for, most first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PillDetail {
    Full,
    NoArtist,
    /// Art and play only.
    Compact,
}

/// Art, title and artist, then the transport. Previous and next come out when
/// the pointer is over it; the text opens the popover.
pub(crate) fn pill(
    output: &str,
    player: &MediaPlayer,
    detail: PillDetail,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let key = NodeKey::named(&format!("bar-media-{output}"));
    let hovered = ctx.interaction.is_hovered_within(key);
    let mut cover = art(player, m::BAR_ART, state);
    if !player.playing {
        cover = cover.opacity(m::PAUSED);
    }
    // Lit while the centre panel shows the player.
    let lit = bar::centre_shows(state, output, CentreView::Music);
    let (fill, ink, quiet) = if lit {
        let ink = Rgba::from_color(theme.scheme.on_secondary_container);
        (Rgba::from_color(theme.scheme.secondary_container), ink, ink)
    } else {
        (
            Rgba::TRANSPARENT,
            Rgba::from_color(theme.scheme.on_surface),
            Rgba::from_color(theme.scheme.on_surface_variant),
        )
    };
    let mut info = bar::anchors(row(), crate::surfaces::panel::PanelKind::Centre, output)
        .id(NodeKey::named(&format!("bar-media-open-{output}")))
        .bg(fill)
        .h(SIZE.control_s)
        .gap(m::BAR_GAP)
        .p(Edges::new(0.0, m::BAR_GAP, 0.0, 0.0))
        .items_center()
        .rounded(SIZE.control_s * 0.5)
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(send(MediaMsg::Open))
        .child(cover);
    let words = detail != PillDetail::Compact;
    if words {
        info = info.child(
            box_()
                .max_w(m::TITLE_MAX)
                .child(text(player.title.clone(), TypeStyle::LABEL_L, ink).truncate()),
        );
    }
    if detail == PillDetail::Full && !player.artist.is_empty() {
        info = info.child(
            box_()
                .max_w(m::ARTIST_MAX)
                .child(text(player.artist.clone(), TypeStyle::BODY_S, quiet).truncate()),
        );
    }
    if words && player.playing {
        let meter = level_meter(
            NodeKey::named(&format!("bar-media-level-{output}")),
            MeterMode::Playing,
            (m::METER, m::METER),
            theme,
            ctx.anim,
        );
        info = info.child(meter);
    }
    let id = &player.id;
    let mut pill = row().id(key).hoverable().items_center().child(info);
    if words && player.can_previous {
        let button = transport(
            &format!("bar-media-previous-{output}"),
            Icon::SkipPrevious,
            ButtonTone::Veil,
            MediaMsg::Act(id.clone(), MediaAction::Previous),
            state,
            ctx,
        );
        let slot = format!("bar-media-previous-slot-{output}");
        let space = Edges::new(0.0, m::BAR_GAP * 0.5, 0.0, 0.0);
        pill = pill.child(sliding(&slot, hovered, button, space, ctx));
    }
    let glyph = if player.playing {
        Icon::Pause
    } else {
        Icon::PlayArrow
    };
    pill = pill.child(transport(
        &format!("bar-media-play-{output}"),
        glyph,
        ButtonTone::Filled,
        MediaMsg::Act(id.clone(), MediaAction::PlayPause),
        state,
        ctx,
    ));
    if words && player.can_next {
        let button = transport(
            &format!("bar-media-next-{output}"),
            Icon::SkipNext,
            ButtonTone::Veil,
            MediaMsg::Act(id.clone(), MediaAction::Next),
            state,
            ctx,
        );
        let slot = format!("bar-media-next-slot-{output}");
        let space = Edges::new(0.0, 0.0, 0.0, m::BAR_GAP * 0.5);
        pill = pill.child(sliding(&slot, hovered, button, space, ctx));
    }
    pill
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_that_starts_takes_over_and_position_runs_on() {
        let t = Instant::now();
        let mut players = triton_services::fake::state().media;
        let mut media = Media::default();
        media.sync(&players, t);
        assert_eq!(
            media.current(&players).map(|p| p.app.as_str()),
            Some("Amberol")
        );

        let later = t + Duration::from_secs(3);
        assert_eq!(clock(media.position_us(&players[0], later)), "1:15");
        assert_eq!(clock(media.position_us(&players[1], later)), "0:30");

        players[0].playing = false;
        players[1].playing = true;
        media.sync(&players, later);
        players[1].playing = false;
        media.sync(&players, later);
        assert_eq!(
            media.current(&players).map(|p| p.app.as_str()),
            Some("Firefox"),
            "pausing does not hand it back"
        );
    }
}
