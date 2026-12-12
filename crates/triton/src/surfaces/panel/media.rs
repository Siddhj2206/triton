//! The centre panel's music view: one player in full, and the others to switch
//! to.

use crate::metric;
use crate::metric::media as m;
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, FontSpec, Key, NodeKey, Rgba, ViewContext, box_, col, icon, row, text,
};
use triton_kit::StateLayerExt;
use triton_kit::{
    ButtonSize, ButtonTone, IconButton, ListFill, ScrollAreaOptions, ScrollExtent, SliderSurface,
    icon_button, list_group, list_row, list_row_text, scroll_area, slider, wavy_slider,
};
use triton_services::{MediaAction, MediaPlayer, Repeat};

use crate::keys::KeyPress;
use crate::media::{self, MediaMsg, send};
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// Volume step for the arrow keys, in percent.
const VOLUME_STEP: u8 = 5;

/// What a key means while the popover has the keyboard.
pub(crate) fn key_message(press: &KeyPress, player: &MediaPlayer) -> Option<MediaMsg> {
    let id = || player.id.clone();
    let volume = |up: bool| {
        player.volume.map(|v| {
            let next = if up {
                v.saturating_add(VOLUME_STEP).min(100)
            } else {
                v.saturating_sub(VOLUME_STEP)
            };
            MediaMsg::Volume(id(), next)
        })
    };
    match press.key {
        Key::Space => Some(MediaMsg::Act(id(), MediaAction::PlayPause)),
        Key::Left if player.can_previous => Some(MediaMsg::Act(id(), MediaAction::Previous)),
        Key::Right if player.can_next => Some(MediaMsg::Act(id(), MediaAction::Next)),
        Key::Up => volume(true),
        Key::Down => volume(false),
        _ => None,
    }
}

/// The music view's two columns: the cover `cover` wide, and everything about
/// what plays in a column `width` wide.
pub(super) fn view(
    cover: f32,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> (Element<ShellMessage>, Element<ShellMessage>) {
    let Some(player) = state.media.current(&state.system.media) else {
        return (box_(), box_());
    };
    let left = col()
        .h_full()
        .justify_center()
        .child(media::art(player, cover, state));
    let mut body = col().h_full().child(header(player, state));
    if player.length_us > 0 {
        body = body.child(
            box_()
                .p(Edges::new(m::GAP, 0.0, 0.0, 0.0))
                .child(progress(player, width, state, ctx)),
        );
    }
    body = body.child(
        box_()
            .p(Edges::new(m::GAP * 0.5, 0.0, 0.0, 0.0))
            .child(transport(player, state, ctx)),
    );
    if let Some(volume) = player.volume {
        body = body.child(
            box_()
                .p(Edges::new(m::GAP, 0.0, 0.0, 0.0))
                .child(volume_row(player, volume, width, state, ctx)),
        );
    }
    if state.system.media.len() > 1 {
        // At the foot, and scrolling when there are more than fit.
        let rows = players(player, state, ctx).flex_shrink(0.0);
        let list = scroll_area(
            triton_kit::ScrollArea {
                key: NodeKey::named("media-players"),
                extent: ScrollExtent::AtMost(m::LIST_MAX),
                options: ScrollAreaOptions::default(),
            },
            &state.theme,
            ctx.widgets(),
            [rows],
        );
        body = body.child(box_().flex_1()).child(list);
    }
    (left, body)
}

fn line(value: String, style: TypeStyle, color: Rgba) -> Element<ShellMessage> {
    text(value, style, color).truncate()
}

fn header(player: &MediaPlayer, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let on = theme.scheme.on_surface;
    let quiet = theme.scheme.on_surface_variant;
    let by: Vec<&str> = [player.artist.as_str(), player.album.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    let mut names = col().child(line(player.title.clone(), TypeStyle::HEADLINE_M, on));
    if !by.is_empty() {
        names = names.child(line(by.join(" · "), TypeStyle::BODY_M, on));
    }
    names.child(line(player.app.clone(), TypeStyle::BODY_S, quiet))
}

/// The wavy bar, which seeks when the player can, over the two times.
fn progress(
    player: &MediaPlayer,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let quiet = theme.scheme.on_surface_variant;
    let position = state.media.position_us(player, ctx.now);
    let fraction = (position as f64 / player.length_us.max(1) as f64) as f32;
    let seek = NodeKey::named("media-seek");
    // Still while paused, and while the handle is held.
    let waving = player.playing && !ctx.interaction.is_pressed(seek);
    let wave = wavy_slider(
        triton_kit::WavySlider {
            key: NodeKey::named("media-wave"),
            width,
            stroke: metric::toast::PROGRESS_STROKE,
            value: fraction,
            waving,
        },
        theme,
        ctx.anim,
    );
    let mut bar = box_()
        .id(seek)
        .w(width)
        .h(SIZE.icon_m)
        .justify_center()
        .child(wave);
    if player.can_seek {
        let id = player.id.clone();
        bar = bar.on_drag_gesture(move |event| {
            matches!(
                event.phase,
                triton_engine::DragPhase::Start | triton_engine::DragPhase::Move
            )
            .then(|| {
                let (x, rect) = (event.pos.0, event.rect);
                let at = ((x - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0);
                ShellMessage::Media(MediaMsg::Seek(id.clone(), (at * 1000.0).round() as u16))
            })
        });
    }
    col().child(bar).child(
        row()
            .w_full()
            .justify_between()
            // Even figures, so the running time does not wobble each second.
            .child(text(
                media::clock(position),
                FontSpec::from(TypeStyle::BODY_S).tabular(),
                quiet,
            ))
            .child(text(
                media::clock(player.length_us),
                FontSpec::from(TypeStyle::BODY_S).tabular(),
                quiet,
            )),
    )
}

#[derive(Clone, Copy)]
struct Control {
    key: &'static str,
    glyph: Icon,
    toggled: bool,
}

fn control(
    control: Control,
    message: MediaMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    icon_button(
        &state.theme,
        ctx.widgets(),
        IconButton {
            key: NodeKey::named(control.key),
            icon: control.glyph,
            toggled: control.toggled,
            tone: if control.toggled {
                ButtonTone::Tonal
            } else {
                ButtonTone::Veil
            },
            size: ButtonSize::M,
            disabled: false,
            on_click: Some(send(message)),
        },
    )
}

/// Play, as a wave bigger than its neighbours.
fn play_button(player: &MediaPlayer, state: &ShellState) -> Element<ShellMessage> {
    let scheme = &state.theme.scheme;
    let fill = scheme.primary;
    let ink = scheme.on_primary;
    let glyph = if player.playing {
        Icon::Pause
    } else {
        Icon::PlayArrow
    };
    box_()
        .id(NodeKey::named("media-play"))
        .size(m::PLAY, m::PLAY)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .bg(fill)
        .state_layers(fill, ink)
        .wave()
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(send(MediaMsg::Act(
            player.id.clone(),
            MediaAction::PlayPause,
        )))
        .child(icon(glyph, IconStyle::Filled, SIZE.icon_l, ink))
}

fn transport(
    player: &MediaPlayer,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let id = || player.id.clone();
    let mut controls = row().w_full().gap(m::GAP).items_center().justify_center();
    if let Some(shuffle) = player.shuffle {
        let spec = Control {
            key: "media-shuffle",
            glyph: Icon::Shuffle,
            toggled: shuffle,
        };
        controls = controls.child(control(spec, MediaMsg::Shuffle(id()), state, ctx));
    }
    if player.can_previous {
        let spec = Control {
            key: "media-previous",
            glyph: Icon::SkipPrevious,
            toggled: false,
        };
        let message = MediaMsg::Act(id(), MediaAction::Previous);
        controls = controls.child(control(spec, message, state, ctx));
    }
    controls = controls.child(play_button(player, state));
    if player.can_next {
        let spec = Control {
            key: "media-next",
            glyph: Icon::SkipNext,
            toggled: false,
        };
        let message = MediaMsg::Act(id(), MediaAction::Next);
        controls = controls.child(control(spec, message, state, ctx));
    }
    if let Some(repeat) = player.repeat {
        let spec = Control {
            key: "media-repeat",
            glyph: if repeat == Repeat::One {
                Icon::RepeatOne
            } else {
                Icon::Repeat
            },
            toggled: repeat != Repeat::Off,
        };
        controls = controls.child(control(spec, MediaMsg::Repeat(id()), state, ctx));
    }
    controls
}

fn volume_row(
    player: &MediaPlayer,
    volume: u8,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let id = player.id.clone();
    row()
        .gap(m::GAP)
        .items_center()
        .child(icon(
            Icon::VolumeUp,
            IconStyle::Outlined,
            SIZE.icon_m,
            theme.scheme.on_surface,
        ))
        .child(slider(
            triton_kit::Slider::new(
                NodeKey::named("media-volume"),
                f32::from(volume) / 100.0,
                width - SIZE.icon_m - m::GAP,
            )
            .surface(SliderSurface::OnGlass),
            theme,
            ctx.widgets(),
            move |value| {
                let percent = (value.clamp(0.0, 1.0) * 100.0).round() as u8;
                ShellMessage::Media(MediaMsg::Volume(id.clone(), percent))
            },
        ))
}

/// Every player, to pick which one the pill speaks for.
fn players(
    current: &MediaPlayer,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let rows: Vec<Element<ShellMessage>> = state
        .system
        .media
        .iter()
        .map(|player| {
            let selected = player.id == current.id;
            let sub: Vec<&str> = [player.artist.as_str(), player.app.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect();
            let glyph = if player.playing {
                Icon::Pause
            } else {
                Icon::PlayArrow
            };
            let toggle = icon_button(
                theme,
                ctx.widgets(),
                IconButton::new(format!("media-row-play-{}", player.id), glyph)
                    .tone(ButtonTone::Text)
                    .size(ButtonSize::M)
                    .on_click(send(MediaMsg::Act(
                        player.id.clone(),
                        MediaAction::PlayPause,
                    ))),
            );
            list_row(
                triton_kit::ListRow {
                    key: Some(NodeKey::named(&format!("media-row-{}", player.id))),
                    selected,
                    on_click: Some(send(MediaMsg::Choose(player.id.clone()))),
                    below: None,
                },
                theme,
                [
                    media::art(player, m::BAR_ART, state),
                    box_().flex_1().min_w(0.0).child(list_row_text(
                        &player.title,
                        Some(&sub.join(" · ")),
                        selected,
                        theme,
                    )),
                    toggle,
                ],
            )
        })
        .collect();
    list_group(ListFill::Veil, theme, rows)
}
