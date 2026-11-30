//! The wallpaper picker: a shelf along the bottom, with the desktop itself as
//! the preview and the colours it would give in the corner.

use std::time::{SystemTime, UNIX_EPOCH};

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::wallpapers as m;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, ImageStyle, Key, NodeKey, Rgba, ScrollbarStyle, ViewContext, box_, col, icon,
    image, row, text,
};
use triton_kit::{Button, ButtonSize, ButtonTone, Chip, ChipKind, button, chip, key_hint, panel};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::pictures::PictureKey;
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::wallpaper_library::{Choice, Source, Wallpaper};

#[derive(Debug, Clone, Default)]
pub struct State {
    pub source: Source,
    /// Place on the current source's shelf.
    pub selected: usize,
    /// What was set when the picker opened, to go back to.
    pub before: Choice,
    /// A wallpaper is being tried on the desktop.
    pub previewing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WallpaperMsg {
    Key(KeyPress),
    /// Try this one on; a second time keeps it.
    Pick(usize),
    Show(Source),
    OpenFolder,
}

pub(crate) fn shelf<'a>(view: &State, state: &'a ShellState) -> Vec<&'a Wallpaper> {
    state
        .wallpapers
        .iter()
        .filter(|w| w.source == view.source)
        .collect()
}

impl State {
    /// Start on the wallpaper in use.
    pub(crate) fn reveal(&mut self, state: &ShellState) {
        let in_use = self.before.on(state.target_output_name());
        let found = state.wallpapers.iter().find(|w| Some(&w.path) == in_use);
        self.source = found.map_or_else(Source::default, |w| w.source);
        self.selected = shelf(self, state)
            .iter()
            .position(|w| Some(&w.path) == in_use)
            .unwrap_or(0);
    }

    fn select(&mut self, at: usize, state: &ShellState) -> Vec<Effect> {
        let Some(path) = shelf(self, state).get(at).map(|w| w.path.clone()) else {
            return Vec::new();
        };
        self.selected = at;
        self.previewing = true;
        vec![Effect::PreviewWallpaper(path)]
    }

    fn keep(&mut self, state: &ShellState) -> Vec<Effect> {
        let Some(path) = shelf(self, state)
            .get(self.selected)
            .map(|w| w.path.clone())
        else {
            return Vec::new();
        };
        // Nothing to put back any more.
        self.previewing = false;
        vec![Effect::CommitWallpaper(path), Effect::Close]
    }

    fn show(&mut self, source: Source, state: &ShellState) -> Vec<Effect> {
        if source == self.source {
            return Vec::new();
        }
        self.source = source;
        self.selected = 0;
        self.select(0, state)
    }

    /// Closing without choosing puts the old wallpaper back.
    pub(crate) fn leave(&mut self) -> Vec<Effect> {
        if !std::mem::take(&mut self.previewing) {
            return Vec::new();
        }
        vec![Effect::RestoreWallpaper(self.before.clone())]
    }

    pub(crate) fn update(&mut self, message: WallpaperMsg, state: &ShellState) -> Vec<Effect> {
        let count = shelf(self, state).len();
        match message {
            WallpaperMsg::Key(press) => match press.key {
                Key::Escape => return vec![Effect::Close],
                Key::Enter | Key::Space => return self.keep(state),
                Key::Left if count > 0 => {
                    return self.select((self.selected + count - 1) % count, state);
                }
                Key::Right if count > 0 => {
                    return self.select((self.selected + 1) % count, state);
                }
                Key::Char('r') if count > 1 => {
                    return self.select(another(self.selected, count), state);
                }
                Key::Char('1') => return self.show(Source::Triton, state),
                Key::Char('2') => return self.show(Source::Pictures, state),
                _ => {}
            },
            WallpaperMsg::Pick(at) if at == self.selected && self.previewing => {
                return self.keep(state);
            }
            WallpaperMsg::Pick(at) => return self.select(at, state),
            WallpaperMsg::Show(source) => return self.show(source, state),
            WallpaperMsg::OpenFolder => return vec![Effect::OpenWallpaperFolder, Effect::Close],
        }
        Vec::new()
    }

    /// Every thumbnail of the shelf, the ones nearest the selection first, which
    /// is the order to decode them in.
    pub(crate) fn pictures(&self, state: &ShellState) -> Vec<PictureKey> {
        let mut all: Vec<_> = shelf(self, state).into_iter().enumerate().collect();
        all.sort_by_key(|(at, _)| at.abs_diff(self.selected));
        all.into_iter().map(|(_, w)| w.thumbnail()).collect()
    }

    /// The tile to keep in the middle of the shelf.
    pub(crate) fn selected_key(&self) -> NodeKey {
        tile_key(self.selected)
    }
}

fn tile_key(at: usize) -> NodeKey {
    NodeKey::named(&format!("wallpaper-{at}"))
}

/// Any place but `at`; the clock is random enough for this.
fn another(at: usize, count: usize) -> usize {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as usize);
    (at + 1 + nanos % (count - 1)) % count
}

fn send(message: WallpaperMsg) -> ShellMessage {
    ShellMessage::Wallpapers(message)
}

fn thumbnail(
    wallpaper: &Wallpaper,
    at: usize,
    selected: bool,
    in_use: bool,
    state: &ShellState,
) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    let face = match state.pictures.get(&wallpaper.thumbnail()) {
        Some(id) => image(id, ImageStyle::default())
            .size(m::THUMB_WIDTH, m::THUMB_HEIGHT)
            .rounded(m::THUMB_RADIUS),
        None => box_()
            .size(m::THUMB_WIDTH, m::THUMB_HEIGHT)
            .rounded(m::THUMB_RADIUS)
            .bg(Rgba::from_color(s.surface_container_highest))
            .items_center()
            .justify_center()
            .child(icon(
                Icon::Image,
                IconStyle::Outlined,
                SIZE.icon_l,
                Rgba::from_color(s.on_surface_variant),
            )),
    };
    let mut frame = box_().size(m::THUMB_WIDTH, m::THUMB_HEIGHT).child(face);
    if selected {
        frame = frame.child(
            box_()
                .absolute()
                .inset_xy(0.0, 0.0)
                .size(m::THUMB_WIDTH, m::THUMB_HEIGHT)
                .rounded(m::THUMB_RADIUS)
                .border(m::RING, Rgba::from_color(s.primary)),
        );
    }
    if in_use {
        frame = frame.child(
            box_()
                .absolute()
                .inset_xy(m::THUMB_WIDTH - m::BADGE - m::BADGE_INSET, m::BADGE_INSET)
                .size(m::BADGE, m::BADGE)
                .items_center()
                .justify_center()
                .rounded(m::BADGE * 0.5)
                .wave()
                .bg(Rgba::from_color(s.primary))
                .child(icon(
                    Icon::Check,
                    IconStyle::Outlined,
                    SIZE.icon_s,
                    Rgba::from_color(s.on_primary),
                )),
        );
    }
    let ink = if selected {
        Rgba::from_color(s.on_surface)
    } else {
        Rgba::from_color(s.on_surface_variant)
    };
    col()
        .id(tile_key(at))
        .w(m::THUMB_WIDTH)
        .gap(m::CAPTION_GAP)
        .items_center()
        .on_click(move || send(WallpaperMsg::Pick(at)))
        .child(frame)
        .child(
            row()
                .w(m::THUMB_WIDTH)
                .h(m::CAPTION)
                .justify_center()
                .items_center()
                .child(text(wallpaper.name.clone(), TypeStyle::BODY_S, ink).truncate()),
        )
}

fn source_chip(
    view: &State,
    source: Source,
    glyph: Icon,
    state: &ShellState,
) -> Element<ShellMessage> {
    chip(
        &state.theme,
        Chip {
            key: NodeKey::named(&format!("wallpapers-{}", source.label())),
            label: source.label().to_owned(),
            icon: Some(glyph),
            kind: ChipKind::Filter,
            selected: view.source == source,
            on_click: Some(Box::new(move || send(WallpaperMsg::Show(source)))),
            ..Chip::default()
        },
    )
}

fn dock(
    view: &State,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let inner = width - 2.0 * m::PAD;
    let header = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(
            row()
                .gap(m::SWATCH_GAP)
                .child(source_chip(view, Source::Triton, Icon::Wallpaper, state))
                .child(source_chip(view, Source::Pictures, Icon::Image, state)),
        )
        .child(button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("wallpapers-folder"),
                label: "Wallpapers folder".to_owned(),
                lead_icon: Some(Icon::Folder),
                tone: ButtonTone::Veil,
                size: ButtonSize::S,
                on_click: Some(Box::new(|| send(WallpaperMsg::OpenFolder))),
                ..Button::default()
            },
        ));

    let all = shelf(view, state);
    let in_use = view.before.on(state.target_output_name());
    let height = m::THUMB_HEIGHT + m::CAPTION_GAP + m::CAPTION;
    let shelf_row = if all.is_empty() {
        let message = match view.source {
            Source::Pictures => "No pictures yet. Put images in the Wallpapers folder.",
            Source::Triton => "No wallpapers installed.",
        };
        row()
            .w_full()
            .h(height)
            .items_center()
            .justify_center()
            .child(text(
                message,
                TypeStyle::BODY_M,
                Rgba::from_color(theme.scheme.on_surface_variant),
            ))
    } else {
        // The padding keeps the first and last tile clear of the fade.
        let tiles = row()
            .id(NodeKey::named("wallpapers-shelf"))
            .w_full()
            .h(height)
            .px(m::FADE)
            .gap(m::GAP)
            .children(all.iter().enumerate().map(|(at, w)| {
                let used = Some(&w.path) == in_use;
                thumbnail(w, at, at == view.selected, used, state)
            }));
        let length = all.len() as f32 * (m::THUMB_WIDTH + m::GAP) - m::GAP + 2.0 * m::FADE;
        // A short shelf sits in the middle.
        if length <= inner {
            tiles.justify_center()
        } else {
            tiles
                .scroll_x()
                // The fade says there is more; a thumb would cross the captions.
                .scrollbar_style(ScrollbarStyle {
                    width: 0.0,
                    ..ScrollbarStyle::default()
                })
                .edge_fade(Edges::new(0.0, m::FADE, 0.0, m::FADE))
        }
    };

    let hints = row()
        .w_full()
        .justify_center()
        .gap(m::PAD)
        .child(key_hint(&["←", "→"], "browse", theme))
        .child(key_hint(&["Enter"], "set", theme))
        .child(key_hint(&["R"], "random", theme))
        .child(key_hint(&["Esc"], "put it back", theme));

    panel(Material::Thick, RADII.panel, theme)
        .id(NodeKey::named("wallpapers-dock"))
        .input_opaque()
        .w(width)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .child(header)
        .child(shelf_row)
        .child(hints)
}

/// The colours the desktop has taken from what is being tried.
fn palette(view: &State, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let s = &theme.scheme;
    let name = shelf(view, state)
        .get(view.selected)
        .map_or_else(String::new, |w| w.name.clone());
    let swatches = [
        s.primary,
        s.secondary,
        s.tertiary,
        s.primary_container,
        s.secondary_container,
    ];
    let note = if view.previewing {
        "The desktop keeps these when you set it."
    } else {
        "Browse to try another on your desktop."
    };
    panel(Material::Glass, RADII.panel, theme)
        .id(NodeKey::named("wallpapers-palette"))
        .input_opaque()
        .w(m::PALETTE)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .child(
            row().w_full().child(
                text(
                    format!("Colors from {name}"),
                    TypeStyle::TITLE_M,
                    Rgba::from_color(s.on_surface),
                )
                .truncate(),
            ),
        )
        .child(row().gap(m::SWATCH_GAP).children(swatches.map(|color| {
            box_()
                .size(m::SWATCH, m::SWATCH)
                .rounded(m::SWATCH * 0.5)
                .wave()
                .bg(Rgba::from_color(color))
        })))
        .child(
            text(
                note,
                TypeStyle::BODY_S,
                Rgba::from_color(s.on_surface_variant),
            )
            .text_wrap(),
        )
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
    let dock = dock(view, width - 2.0 * m::MARGIN, state, ctx);
    // Nothing is dimmed: the desktop behind is the preview.
    let element = col()
        .w(width)
        .h(height)
        .p(Edges::all(m::MARGIN))
        .justify_between()
        .items_end()
        .child(palette(view, state))
        .child(dock);
    Card {
        element,
        placement: Placement::Screen,
        backdrop: ShellMessage::DismissPanel,
        on_key: Box::new(|press: &KeyPress| Some(send(WallpaperMsg::Key(press.clone())))),
    }
}
