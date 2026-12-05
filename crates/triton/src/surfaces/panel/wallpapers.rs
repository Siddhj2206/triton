//! The wallpaper picker: a shelf along the bottom, with the desktop itself as
//! the preview and the colours it would give in the corner.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use triton_engine::ui::ClickHandler;

use crate::metric;
use crate::metric::wallpapers as m;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, ImageStyle, Key, NodeKey, Rgba, ScrollbarStyle, ViewContext, box_, col, icon,
    image, row, text,
};
use triton_kit::{
    ButtonSize, ButtonTone, CapPart, IconButton, KeyHint, hint_strip, icon_button, panel,
};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::pictures::PictureKey;
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::theme::wallpaper_library::{Choice, Wallpaper};

#[derive(Debug, Clone, Default)]
pub struct State {
    /// Place on the shelf: the folders first, then the pictures.
    pub selected: usize,
    /// What was set when the picker opened, to go back to.
    pub before: Choice,
    /// The wallpaper being tried on the desktop.
    pub tried: Option<PathBuf>,
    /// How many folders deep the picker has gone from where it opened.
    pub depth: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WallpaperMsg {
    Key(KeyPress),
    /// A picture is tried on, and kept the second time; a folder is opened.
    Pick(usize),
    /// Go to the folder this one is in.
    Up,
}

/// One tile of the shelf.
#[derive(Debug, Clone, Copy)]
enum Entry<'a> {
    Folder(&'a Path),
    Picture(&'a Wallpaper),
}

fn entry(state: &ShellState, at: usize) -> Option<Entry<'_>> {
    let listed = &state.wallpapers;
    match listed.folders.get(at) {
        Some(folder) => Some(Entry::Folder(folder)),
        None => listed
            .images
            .get(at - listed.folders.len())
            .map(Entry::Picture),
    }
}

fn count(state: &ShellState) -> usize {
    state.wallpapers.folders.len() + state.wallpapers.images.len()
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| "/".to_owned(), |n| n.to_string_lossy().into_owned())
}

impl State {
    /// Start on the wallpaper in use, or else the first picture.
    /// The picker as it opens: what is set now, to go back to, and the
    /// selection on the wallpaper in use.
    pub(crate) fn opened(state: &ShellState) -> Self {
        let mut view = Self {
            before: Choice {
                per_output: state.wallpaper.per_output.clone(),
                default_path: state.wallpaper.default_path.clone(),
            },
            ..Self::default()
        };
        view.reveal(&state.wallpapers, state.target_output_name());
        view
    }

    pub(crate) fn reveal(
        &mut self,
        wallpapers: &crate::theme::wallpaper_library::Folder,
        output: Option<&str>,
    ) {
        let in_use = self.tried.as_ref().or_else(|| self.before.on(output));
        let folders = wallpapers.folders.len();
        let found = wallpapers
            .images
            .iter()
            .position(|w| Some(&w.path) == in_use);
        self.selected = match found {
            Some(at) => folders + at,
            None if wallpapers.images.is_empty() => 0,
            None => folders,
        };
    }

    fn select(&mut self, at: usize, state: &ShellState) -> Vec<Effect> {
        match entry(state, at) {
            Some(Entry::Folder(_)) => {
                self.selected = at;
                Vec::new()
            }
            Some(Entry::Picture(wallpaper)) => {
                self.selected = at;
                self.tried = Some(wallpaper.path.clone());
                vec![Effect::PreviewWallpaper(wallpaper.path.clone())]
            }
            None => Vec::new(),
        }
    }

    /// Open the selected folder, or keep the selected picture.
    fn accept(&mut self, state: &ShellState) -> Vec<Effect> {
        match entry(state, self.selected) {
            Some(Entry::Folder(folder)) => {
                self.depth += 1;
                vec![Effect::BrowseWallpapers(folder.to_path_buf())]
            }
            Some(Entry::Picture(wallpaper)) => {
                // Nothing to put back any more.
                self.tried = None;
                vec![
                    Effect::CommitWallpaper(wallpaper.path.clone()),
                    Effect::Close,
                ]
            }
            None => Vec::new(),
        }
    }

    fn up(&mut self, state: &ShellState) -> Vec<Effect> {
        self.depth = self.depth.saturating_sub(1);
        state
            .wallpapers
            .path
            .parent()
            .map(|parent| Effect::BrowseWallpapers(parent.to_path_buf()))
            .into_iter()
            .collect()
    }

    /// Closing without choosing puts the old wallpaper back.
    pub(crate) fn leave(&mut self) -> Vec<Effect> {
        if self.tried.take().is_none() {
            return Vec::new();
        }
        vec![Effect::RestoreWallpaper(self.before.clone())]
    }

    pub(crate) fn update(&mut self, message: WallpaperMsg, state: &ShellState) -> Vec<Effect> {
        let count = count(state);
        match message {
            WallpaperMsg::Key(press) => match press.key {
                Key::Enter | Key::Space => return self.accept(state),
                Key::BackSpace => return self.up(state),
                Key::Left if count > 0 => {
                    return self.select((self.selected + count - 1) % count, state);
                }
                Key::Right if count > 0 => {
                    return self.select((self.selected + 1) % count, state);
                }
                Key::Char('r') if state.wallpapers.images.len() > 1 => {
                    let folders = state.wallpapers.folders.len();
                    let at = self.selected.saturating_sub(folders);
                    let next = another(at, state.wallpapers.images.len());
                    return self.select(folders + next, state);
                }
                _ => {}
            },
            WallpaperMsg::Pick(at) => {
                let again = match entry(state, at) {
                    Some(Entry::Folder(_)) => true,
                    Some(Entry::Picture(w)) => self.tried.as_ref() == Some(&w.path),
                    None => false,
                };
                if again {
                    self.selected = at;
                    return self.accept(state);
                }
                return self.select(at, state);
            }
            WallpaperMsg::Up => return self.up(state),
        }
        Vec::new()
    }

    /// Thumbnails nearest the selection, bounded so huge wallpaper folders do
    /// not decode and upload hundreds of offscreen tiles at once.
    pub(crate) fn pictures(&self, state: &ShellState) -> Vec<PictureKey> {
        const WINDOW: usize = 48;
        let folders = state.wallpapers.folders.len();
        let mut all: Vec<_> = state.wallpapers.images.iter().enumerate().collect();
        all.sort_by_key(|(at, _)| (folders + at).abs_diff(self.selected));
        all.into_iter()
            .take(WINDOW)
            .map(|(_, w)| w.thumbnail())
            .collect()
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
    shown: Entry<'_>,
    at: usize,
    selected: bool,
    in_use: bool,
    state: &ShellState,
) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    let picture = match shown {
        Entry::Picture(wallpaper) => state.pictures.get(&wallpaper.thumbnail()),
        Entry::Folder(_) => None,
    };
    let (glyph, name) = match shown {
        Entry::Folder(folder) => (Icon::Folder, name_of(folder)),
        Entry::Picture(wallpaper) => (Icon::Image, wallpaper.name.clone()),
    };
    let face = match picture {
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
                glyph,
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
                .border(metric::selection::RING, Rgba::from_color(s.primary)),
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
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(move || send(WallpaperMsg::Pick(at)))
        .child(frame)
        .child(
            row()
                .w(m::THUMB_WIDTH)
                .h(m::CAPTION)
                .justify_center()
                .items_center()
                .child(text(name, TypeStyle::BODY_S, ink).truncate()),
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
    let listed = &state.wallpapers;
    let up = icon_button(
        theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named("wallpapers-up"),
            icon: Icon::ArrowBack,
            toggled: false,
            tone: ButtonTone::Veil,
            size: ButtonSize::S,
            disabled: listed.path.parent().is_none(),
            on_click: Some(ClickHandler::new(|| send(WallpaperMsg::Up))),
        },
    );
    let header = row()
        .w_full()
        .items_center()
        .gap(m::SWATCH_GAP)
        .child(up)
        .child(
            row().flex_grow(1.0).min_w(0.0).child(
                text(
                    name_of(&listed.path),
                    TypeStyle::TITLE_M,
                    Rgba::from_color(theme.scheme.on_surface),
                )
                .truncate(),
            ),
        );

    let in_use = view.before.on(state.target_output_name());
    let height = m::THUMB_HEIGHT + m::CAPTION_GAP + m::CAPTION;
    let count = count(state);
    let shelf_row = if count == 0 {
        row().w_full().h(height).child(triton_kit::empty_state(
            Some(Icon::Wallpaper),
            "No pictures here",
            None,
            theme,
        ))
    } else {
        // The padding keeps the first and last tile clear of the fade.
        let tiles = row()
            .id(NodeKey::named("wallpapers-shelf"))
            .w_full()
            .h(height)
            .px(m::FADE)
            .gap(m::GAP)
            .children((0..count).filter_map(|at| {
                let shown = entry(state, at)?;
                let used = matches!(shown, Entry::Picture(w) if Some(&w.path) == in_use);
                Some(thumbnail(shown, at, at == view.selected, used, state))
            }));
        let length = count as f32 * (m::THUMB_WIDTH + m::GAP) - m::GAP + 2.0 * m::FADE;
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

    panel(Material::Thick, RADII.xl, theme)
        .id(NodeKey::named("wallpapers-dock"))
        .input_opaque()
        .w(width)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .child(header)
        .child(shelf_row)
}

/// The colours the desktop has taken from what is being tried.
fn palette(view: &State, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let s = &theme.scheme;
    let name = view
        .tried
        .as_deref()
        .or_else(|| {
            view.before
                .on(state.target_output_name())
                .map(PathBuf::as_path)
        })
        .and_then(Path::file_stem)
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let swatches = [
        s.primary,
        s.secondary,
        s.tertiary,
        s.primary_container,
        s.secondary_container,
    ];
    let note = if view.tried.is_some() {
        "The desktop keeps these when you set it."
    } else {
        "Browse to try another on your desktop."
    };
    // The dock's material, so the picker is one thing.
    panel(Material::Thick, RADII.panel, theme)
        .id(NodeKey::named("wallpapers-palette"))
        .input_opaque()
        .w(m::PALETTE)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .child(
            row().w_full().child(
                text(
                    if name.is_empty() {
                        "Colors".to_owned()
                    } else {
                        format!("Colors from {name}")
                    },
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

/// What the keys do from where the picker is.
pub(super) fn hints(view: &State, state: &ShellState) -> Vec<KeyHint> {
    let accept = match entry(state, view.selected) {
        Some(Entry::Folder(_)) => "Open",
        _ => "Set",
    };
    // Deeper in, going back matters more than a random picture.
    let third = if view.depth > 0 {
        KeyHint::new(&[CapPart::Glyph(Icon::Backspace)], "Up")
    } else {
        KeyHint::new(&[CapPart::Word("R")], "Random")
    };
    let leave = if view.tried.is_some() {
        "Put back"
    } else {
        "Close"
    };
    vec![
        KeyHint::new(
            &[
                CapPart::Glyph(Icon::ArrowBack),
                CapPart::Glyph(Icon::ArrowForward),
            ],
            "Browse",
        ),
        KeyHint::new(&[CapPart::Glyph(Icon::KeyboardReturn)], accept),
        third,
        KeyHint::new(&[CapPart::Word("Esc")], leave),
    ]
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
    let dock = dock(view, width - 2.0 * m::MARGIN, state, ctx);
    let strip = state
        .prefs
        .key_hints
        .then(|| hint_strip(&hints(view, state), &state.theme).input_opaque());
    let bottom = col()
        .items_center()
        .gap(metric::hints::OFFSET)
        .child_opt(strip)
        .child(dock);
    // Nothing is dimmed: the desktop behind is the preview.
    let element = col()
        .w(width)
        .h(height)
        .p(Edges::all(m::MARGIN))
        .justify_between()
        .items_end()
        .child(palette(view, state))
        .child(bottom);
    Card {
        element,
        hints: Vec::new(),
        placement: Placement::Screen,
        backdrop: ShellMessage::DismissPanel,
        on_key: Box::new(|press: &KeyPress| Some(send(WallpaperMsg::Key(press.clone())))),
    }
}
