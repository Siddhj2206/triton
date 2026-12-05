//! The panel host: one popover or modal at a time, on a full-output overlay.
//!
//! The overlay takes the keyboard and every click while open; a click outside
//! the card or `Esc` dismisses it, and while it leaves it takes neither. Each
//! panel provides its card, its key handling and its messages; placement,
//! motion and lifetime live here.

mod agenda;
pub mod auth;
pub mod centre;
pub mod cheatsheet;
pub mod clipboard;
pub mod keep_display;
pub mod launcher;
pub mod media;
pub mod notifications;
pub mod power;
pub mod quick_settings;
pub mod rename;
pub mod stats;
pub mod tray;
pub mod wallpapers;
mod weather;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::metric;
use serde::{Deserialize, Serialize};
use triton_design::material::Material;
use triton_design::motion::Motion;
use triton_design::motion::Spring;
use triton_design::shape::{RADII, SIZE};
use triton_engine::{
    Edges, Element, InputEvent, NodeKey, Rgba, SubtreeTransform, SurfaceAnchor, SurfaceKeyboard,
    SurfaceLayer, SurfaceSize, SurfaceSpec, ViewContext, box_, col, row,
};
use triton_kit::MaterialExt;
use triton_kit::{KeyHint, hint_strip};
use triton_services::{Command, SessionAction};

use crate::keys::KeyPress;
use crate::niri::ipc::NiriAction;
use crate::presence;
use crate::shell::ShellMessage;
use crate::state::{BarMode, ShellState, SurfaceRole};
use crate::surfaces::notifications::card::NotifyMsg;
use crate::theme::wallpaper_library::Choice;

/// Which panel; also names its layer surface.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    clap::ValueEnum,
)]
#[serde(rename_all = "kebab-case")]
pub enum PanelKind {
    QuickSettings,
    Launcher,
    PowerMenu,
    Notifications,
    /// The player and the calendar, under the bar's clock.
    Centre,
    /// Clipboard history.
    Clipboard,
    /// Background apps and their menus.
    Tray,
    /// The wallpaper picker.
    Wallpapers,
    /// A password prompt from polkit.
    Auth,
    /// "Keep these display settings?", after a display change.
    KeepDisplay,
    /// A name for the focused workspace.
    Rename,
    /// The graphs under the bar's readings.
    Stats,
    /// The keyboard shortcuts at a glance.
    #[value(name = "shortcuts")]
    #[serde(rename = "shortcuts")]
    Cheatsheet,
}

impl PanelKind {
    pub const ALL: [Self; 13] = [
        Self::QuickSettings,
        Self::Launcher,
        Self::PowerMenu,
        Self::Notifications,
        Self::Centre,
        Self::Clipboard,
        Self::Tray,
        Self::Wallpapers,
        Self::Auth,
        Self::KeepDisplay,
        Self::Rename,
        Self::Stats,
        Self::Cheatsheet,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::QuickSettings => "quick-settings",
            Self::Launcher => "launcher",
            Self::PowerMenu => "power-menu",
            Self::Notifications => "notifications",
            Self::Centre => "centre",
            Self::Clipboard => "clipboard",
            Self::Tray => "tray",
            Self::Wallpapers => "wallpapers",
            Self::Auth => "auth",
            Self::KeepDisplay => "keep-display",
            Self::Rename => "rename",
            Self::Stats => "stats",
            Self::Cheatsheet => "shortcuts",
        }
    }

    pub const fn namespace(self) -> &'static str {
        match self {
            Self::QuickSettings | Self::Notifications | Self::Centre | Self::Tray | Self::Stats => {
                crate::state::POPOUT_NAMESPACE
            }
            Self::Launcher => "triton-launcher",
            Self::PowerMenu => "triton-power-menu",
            Self::Clipboard => "triton-clipboard",
            Self::Wallpapers => "triton-wallpapers",
            Self::Auth => "triton-auth",
            Self::KeepDisplay => "triton-keep-display",
            Self::Rename => "triton-rename",
            Self::Cheatsheet => "triton-shortcuts",
        }
    }

    /// The surface the panel is drawn on.
    pub const fn role(self) -> SurfaceRole {
        if self.hangs() {
            SurfaceRole::Popout
        } else {
            SurfaceRole::Panel(self)
        }
    }

    /// Whether the card hangs from one of the bar's islands.
    pub const fn hangs(self) -> bool {
        matches!(
            self,
            Self::QuickSettings | Self::Notifications | Self::Centre | Self::Tray | Self::Stats
        )
    }

    /// What the panel's card is made of, for the compositor's layer rules.
    pub const fn material(self) -> Material {
        match self {
            Self::QuickSettings | Self::Notifications | Self::Centre | Self::Tray | Self::Stats => {
                Material::Glass
            }
            Self::Launcher | Self::Clipboard | Self::Auth | Self::Rename | Self::Cheatsheet => {
                Material::Thick
            }
            // Full screen: no corners or shadow; they ask for their own blur.
            Self::PowerMenu | Self::Wallpapers | Self::KeepDisplay => Material::Solid,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        // Both spellings, so a bind written either way works.
        let name = if name == "center" { "centre" } else { name };
        Self::ALL.into_iter().find(|kind| kind.as_str() == name)
    }
}

/// What a panel remembers between frames.
#[derive(Debug, Clone)]
pub enum PanelView {
    QuickSettings(quick_settings::State),
    Launcher(launcher::State),
    PowerMenu(power::State),
    Notifications(notifications::State),
    Centre(centre::State),
    Clipboard(clipboard::State),
    Tray(tray::State),
    Wallpapers(wallpapers::State),
    Auth(auth::State),
    KeepDisplay,
    Rename(rename::State),
    Stats(stats::State),
    Cheatsheet(cheatsheet::State),
}

/// The open (or leaving) panel and the output it is bound to.
#[derive(Debug, Clone)]
pub struct Panel {
    pub output: String,
    pub view: PanelView,
    /// `false` once dismissed: the surface lingers while the card leaves.
    pub(crate) open: bool,
    /// A shortcut or `triton msg` did this: quicker motion.
    pub(crate) by_key: bool,
    /// How many times one popout has turned into another in place, so each
    /// new one fades in.
    pub(crate) swaps: usize,
}

/// What a panel asks the shell to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Service(Command),
    /// Give this node of the panel the keyboard.
    Focus(NodeKey),
    Close,
    Niri(NiriAction),
    /// An application was launched, for ranking.
    Launched(String),
    ToggleTheme,
    SetBarMode(BarMode),
    /// Open Settings, on this page if one is given.
    OpenSettings(Option<crate::settings::Page>),
    /// Open another shell panel (replacing the current one).
    OpenPanel(PanelKind),
    /// Open the System Monitor window.
    OpenMonitor,
    /// Try a wallpaper on the desktop without keeping it.
    PreviewWallpaper(PathBuf),
    /// Set a wallpaper and remember it.
    CommitWallpaper(PathBuf),
    /// Put back what was set before a preview.
    RestoreWallpaper(Choice),
    BrowseWallpapers(std::path::PathBuf),
    /// The wallpaper picker opened: keep the colours to go back to and read
    /// its folder.
    WallpapersOpened,
    /// Read the installed applications again.
    ScanApps,
    /// Everything in the notification centre has been seen.
    SeenAll,
    /// Type the paste keys once the focus is back where it was.
    Paste,
    /// Lock, suspend, log out, restart or shut down, now.
    Session(SessionAction),
    /// The night light switch; the screen follows within its hours.
    NightLight(bool),
    /// Open the power menu on this action.
    OpenPower(SessionAction),
    /// Start or stop the power menu's countdown.
    Countdown(Option<Duration>),
    /// Something done to a notification.
    Notify(NotifyMsg),
}

impl PanelView {
    /// The view a panel opens with, set up from the state as it opens.
    pub(crate) fn open(kind: PanelKind, state: &ShellState, now: Instant) -> Self {
        match kind {
            PanelKind::QuickSettings => Self::QuickSettings(quick_settings::State::default()),
            PanelKind::Launcher => Self::Launcher(launcher::State::default()),
            PanelKind::PowerMenu => Self::PowerMenu(power::State {
                greeting: power::Greeting::read(state, now),
                ..power::State::default()
            }),
            PanelKind::Notifications => Self::Notifications(notifications::State::default()),
            PanelKind::Centre => {
                let mut view = centre::State::default();
                view.set_today(state.clock.today(now));
                view.at = state.clock.timestamp(now);
                Self::Centre(view)
            }
            PanelKind::Clipboard => Self::Clipboard(clipboard::State::default()),
            PanelKind::Tray => Self::Tray(tray::State::default()),
            PanelKind::Wallpapers => Self::Wallpapers(wallpapers::State::opened(state)),
            PanelKind::Auth => {
                let mut view = auth::State::default();
                view.prompt = state.system.prompt().map(|r| r.id);
                Self::Auth(view)
            }
            PanelKind::KeepDisplay => Self::KeepDisplay,
            PanelKind::Rename => {
                let mut view = rename::State::default();
                view.begin(&state.workspaces);
                Self::Rename(view)
            }
            PanelKind::Stats => Self::Stats(stats::State {
                device: state.stats_device,
                selected: None,
            }),
            PanelKind::Cheatsheet => Self::Cheatsheet(cheatsheet::State::default()),
        }
    }
}

impl Panel {
    pub(crate) fn new(output: String, view: PanelView) -> Self {
        Self {
            output,
            view,
            open: true,
            by_key: false,
            swaps: 0,
        }
    }

    pub fn kind(&self) -> PanelKind {
        match self.view {
            PanelView::QuickSettings(_) => PanelKind::QuickSettings,
            PanelView::Launcher(_) => PanelKind::Launcher,
            PanelView::PowerMenu(_) => PanelKind::PowerMenu,
            PanelView::Notifications(_) => PanelKind::Notifications,
            PanelView::Centre(_) => PanelKind::Centre,
            PanelView::Clipboard(_) => PanelKind::Clipboard,
            PanelView::Tray(_) => PanelKind::Tray,
            PanelView::Wallpapers(_) => PanelKind::Wallpapers,
            PanelView::Auth(_) => PanelKind::Auth,
            PanelView::KeepDisplay => PanelKind::KeepDisplay,
            PanelView::Rename(_) => PanelKind::Rename,
            PanelView::Stats(_) => PanelKind::Stats,
            PanelView::Cheatsheet(_) => PanelKind::Cheatsheet,
        }
    }

    /// `true` while open; `false` once dismissal started.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Work to do as the panel opens.
    pub(crate) fn on_open(&self, _state: &ShellState) -> Vec<Effect> {
        match self.view {
            // Brightness and shutdown blockers have no change signal, so they
            // are re-read when they are about to matter.
            PanelView::QuickSettings(_) => vec![Effect::Service(Command::Refresh)],
            PanelView::PowerMenu(_) => vec![
                Effect::Service(Command::Refresh),
                Effect::Service(Command::ReadRestartTargets),
            ],
            // Pick up what was installed since the last scan.
            PanelView::Launcher(_) => vec![Effect::Focus(launcher::search_key()), Effect::ScanApps],
            PanelView::Clipboard(_) => vec![Effect::Focus(clipboard::search_key())],
            PanelView::Auth(_) => vec![Effect::Focus(auth::field_key())],
            PanelView::Rename(_) => vec![Effect::Focus(rename::field_key())],
            PanelView::Cheatsheet(_) => vec![Effect::Focus(cheatsheet::search_key())],
            PanelView::Notifications(_) => vec![Effect::SeenAll],
            PanelView::Wallpapers(_) => vec![Effect::WallpapersOpened],
            PanelView::Centre(_)
            | PanelView::Tray(_)
            | PanelView::Stats(_)
            | PanelView::KeepDisplay => Vec::new(),
        }
    }

    /// `Esc`: one step out of a menu, a sub-page, a query or a question.
    /// `None` when there is nothing left to step out of, and the panel closes.
    /// Text fields with the keyboard see `Esc` before this.
    pub(crate) fn back(&mut self, state: &ShellState) -> Option<Vec<Effect>> {
        match &mut self.view {
            PanelView::QuickSettings(view) => view.back(&state.system),
            PanelView::Launcher(view) => view.action.take().map(|_| Vec::new()),
            PanelView::Clipboard(view) => view.back(),
            PanelView::Tray(view) => view.back_one(),
            PanelView::Notifications(view) => view.back(),
            PanelView::PowerMenu(view) => view.back(),
            PanelView::Cheatsheet(view) => view.back(),
            // Refusing is what leaving does.
            PanelView::Auth(_)
            | PanelView::Centre(_)
            | PanelView::Wallpapers(_)
            | PanelView::Rename(_)
            | PanelView::Stats(_)
            | PanelView::KeepDisplay => None,
        }
    }

    /// Work to undo as the panel closes.
    pub(crate) fn on_close(&mut self) -> Vec<Effect> {
        match &mut self.view {
            PanelView::QuickSettings(view) => view.leave(),
            PanelView::Launcher(_)
            | PanelView::Notifications(_)
            | PanelView::Centre(_)
            | PanelView::Clipboard(_)
            | PanelView::Rename(_)
            | PanelView::Stats(_)
            | PanelView::Cheatsheet(_)
            // The countdown outlives the question and still reverts.
            | PanelView::KeepDisplay => Vec::new(),
            PanelView::PowerMenu(view) => view.stop(),
            PanelView::Tray(view) => view.leave(),
            PanelView::Wallpapers(view) => view.leave(),
            PanelView::Auth(view) => view.leave(),
        }
    }
}

/// Whether the bar takes its own clicks while `panel` is open, so that another
/// of its islands switches to that one instead of only dismissing.
fn leaves_the_bar(panel: &Panel, mode: BarMode) -> bool {
    panel.kind().hangs() && mode != BarMode::Hidden
}

/// Full-output overlay for `panel`.
pub(crate) fn surface_spec(panel: &Panel, bar: BarMode) -> SurfaceSpec {
    SurfaceSpec {
        namespace: panel.kind().namespace().to_owned(),
        layer: SurfaceLayer::Overlay,
        anchor: SurfaceAnchor::TOP
            | SurfaceAnchor::BOTTOM
            | SurfaceAnchor::LEFT
            | SurfaceAnchor::RIGHT,
        keyboard: SurfaceKeyboard::Exclusive,
        exclusive_zone: -1,
        sizing: SurfaceSize::Stretch,
        // The bar's strip is left out of the input region.
        shaped_input: leaves_the_bar(panel, bar),
        output: Some(panel.output.clone()),
        ..SurfaceSpec::default().lingering()
    }
}

/// Where a card sits on its overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Placement {
    /// Hanging from the bar under what opened it, on the glass the host
    /// draws: the card gives only what goes inside. One such card turns into
    /// another in place.
    Hang,
    /// A modal centred across, this fraction of the output down.
    Upper(f32),
    /// A modal in the middle of the output.
    Center,
    /// The whole output, dimmed.
    Fill,
    /// The whole output, left as it is; the card places its own parts.
    Screen,
}

pub(crate) type CardKeys = Box<dyn Fn(&KeyPress) -> Option<ShellMessage>>;

/// A panel's contribution to one frame.
pub(crate) struct Card {
    pub element: Element<ShellMessage>,
    /// What its keys do, shown in a strip under it.
    pub hints: Vec<KeyHint>,
    pub placement: Placement,
    /// What a click outside the card means.
    pub backdrop: ShellMessage,
    /// The card's keys; `Esc` never reaches it (see [`Panel::back`]).
    pub on_key: CardKeys,
}

pub(crate) fn view(
    panel: &Panel,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let card = match &panel.view {
        PanelView::QuickSettings(view) => quick_settings::card(view, state, ctx),
        PanelView::Launcher(view) => launcher::card(view, state, ctx),
        PanelView::PowerMenu(view) => power::card(view, panel.open, state, ctx),
        PanelView::Notifications(view) => notifications::card(view, state, ctx),
        PanelView::Centre(view) => centre::card(view, state, ctx),
        PanelView::Clipboard(view) => clipboard::card(view, state, ctx),
        PanelView::Tray(view) => tray::card(view, state, ctx),
        PanelView::Wallpapers(view) => wallpapers::card(view, state, ctx),
        PanelView::Auth(view) => auth::card(view, state, ctx),
        PanelView::KeepDisplay => keep_display::card(state, ctx),
        PanelView::Rename(view) => rename::card(view, state, ctx),
        PanelView::Stats(view) => stats::card(view, state, ctx),
        PanelView::Cheatsheet(view) => cheatsheet::card(view, state, ctx),
    };
    frame(panel, card, state, ctx)
}

/// How far in a full-screen panel is when the blur behind it switches on.
const BLUR_FROM: f32 = 0.85;

/// Backdrop, placement and the enter/exit motion around a card.
fn frame(
    panel: &Panel,
    card: Card,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    // What a key brings up, and search and history, are quicker still.
    let quick = panel.by_key || matches!(panel.kind(), PanelKind::Launcher | PanelKind::Clipboard);
    // The power menu is full screen and rare: it takes its time to arrive.
    let full = panel.kind() == PanelKind::PowerMenu;
    let (enter, exit) = if full {
        (power::DIM_IN, Motion::EXIT.into())
    } else if quick {
        (Motion::KEY_ENTER.into(), Motion::KEY_EXIT.into())
    } else {
        (Motion::ENTER.into(), Motion::EXIT.into())
    };
    let progress = presence::surface_with(ctx, "panel", panel.open, enter, exit);
    let opacity = progress.clamp(0.0, 1.0);
    let Card {
        element,
        placement,
        backdrop,
        on_key,
        hints,
    } = card;
    // The strip stands outside its surface and arrives a little after it.
    let strip = (state.prefs.key_hints && !hints.is_empty()).then(|| {
        let shown = if panel.is_open() {
            ((opacity - 0.2) / 0.8).max(0.0)
        } else {
            opacity
        };
        hint_strip(&hints, &state.theme)
            .input_opaque()
            .transform(SubtreeTransform::IDENTITY.with_opacity(shown))
    });
    // What hangs from the bar is wrapped in its glass here, under what
    // opened it; the scale then grows from there.
    let (element, origin) = if placement == Placement::Hang {
        hang(panel, element, state, ctx)
    } else {
        (element, (0.5, 0.5))
    };
    // Enter grows from what opened it; exit and reduced motion only fade.
    // The power menu moves its parts itself.
    let transform = if state.prefs.reduce_motion || !panel.is_open() || full {
        SubtreeTransform::IDENTITY.with_opacity(opacity)
    } else {
        let from = metric::enter::SCALE;
        SubtreeTransform::scaling(from + (1.0 - from) * progress)
            .from_origin(origin.0, origin.1)
            .with_opacity(opacity)
    };

    let root = col().id(NodeKey::named("panel-backdrop")).w_full().h_full();
    let root = match placement {
        // The glass places itself.
        Placement::Hang => root,
        Placement::Upper(fraction) => {
            let down = (ctx.logical_size.1 as f32 * fraction).round();
            root.items_center().p(Edges::new(down, 0.0, 0.0, 0.0))
        }
        Placement::Center => root.items_center().justify_center(),
        Placement::Screen => root,
        // `material` asks for blur behind the whole output.
        // niri cannot fade its blur in, so it starts once the dim all but
        // covers the change.
        Placement::Fill if opacity >= BLUR_FROM => root
            .material(Material::Thick, &state.theme)
            .border(0.0, Rgba::TRANSPARENT)
            .top_highlight(Rgba::TRANSPARENT)
            .bg(power::scrim().with_alpha(power::scrim().a * opacity)),
        Placement::Fill => root.bg(power::scrim().with_alpha(power::scrim().a * opacity)),
    };
    let root = if leaves_the_bar(panel, state.prefs.bar_mode) {
        let (width, height) = ctx.logical_size;
        let strip = metric::bar::TOP + SIZE.bar_height;
        root.child(
            box_()
                .absolute()
                .inset_xy(0.0, strip)
                .size(width as f32, height as f32 - strip)
                .on_click(move || backdrop.clone()),
        )
    } else {
        root.on_click(move || backdrop.clone())
    };
    let under = metric::hints::OFFSET + metric::hints::HEIGHT;
    let mut root = root.on_surface_key(move |event: &InputEvent| {
        // Letting go ends a hold in the power menu.
        if let InputEvent::KeyUp { key, .. } = event {
            return full.then_some(ShellMessage::Power(power::PowerMsg::KeyUp(*key)));
        }
        let press = KeyPress::from_event(event)?;
        // `Esc` is the host's: back a step, else close.
        if press.key == triton_engine::Key::Escape && !press.ctrl {
            return Some(ShellMessage::PanelBack);
        }
        on_key(&press)
    });
    // The strip's room above keeps a centred card in the middle.
    if strip.is_some() && placement == Placement::Center {
        root = root.child(box_().h(under).flex_shrink(0.0));
    }
    root = root.child(match placement {
        // Clicks between the parts of these reach the backdrop.
        Placement::Fill | Placement::Screen => element.transform(transform),
        _ => element.input_opaque().transform(transform),
    });
    let Some(strip) = strip else {
        return root;
    };
    // Full screen, it sits where the OSD does.
    if placement == Placement::Fill {
        let (width, height) = ctx.logical_size;
        let top = height as f32 - metric::hints::BOTTOM - metric::hints::HEIGHT;
        root.child(
            row()
                .absolute()
                .inset_xy(0.0, top)
                .w(width as f32)
                .justify_center()
                .child(strip),
        )
    } else {
        root.child(
            col()
                .flex_shrink(0.0)
                .items_center()
                .p(Edges::new(metric::hints::OFFSET, 0.0, 0.0, 0.0))
                .child(strip),
        )
    }
}

/// Where on the bar `kind` hangs from on `output`: the middle of what last
/// opened it there; opened by a key, the section its item sits in (the
/// screen's left end, middle or right end), and the right end without one.
/// The centre panel hangs under a centred clock whichever island opened it,
/// so the player and the weather do not throw it off the middle.
fn anchor(kind: PanelKind, output: &str, state: &ShellState, screen: f32) -> f32 {
    use crate::surfaces::bar_layout::{BarItem, Section};
    if kind == PanelKind::Centre
        && state.prefs.bar_layout.section_of(BarItem::Clock) == Some(Section::Centre)
    {
        return screen * 0.5;
    }
    if let Some((at, center)) = state.anchors.get(&kind)
        && at == output
    {
        return *center;
    }
    let item = match kind {
        PanelKind::Centre => BarItem::Clock,
        PanelKind::Stats => BarItem::Readings,
        PanelKind::Tray => BarItem::Tray,
        PanelKind::Notifications => BarItem::Notifications,
        _ => BarItem::Status,
    };
    match state.prefs.bar_layout.section_of(item) {
        Some(Section::Left) => 0.0,
        Some(Section::Centre) => screen * 0.5,
        Some(Section::Right) | None => screen,
    }
}

/// The glass a hanging card sits in: under its trigger, as far as the screen
/// allows, `popover::TOP` down. Turning from one card to another springs the
/// glass to the new shape and place and fades the new card in. Returns it
/// with the point it grows from, as fractions of its size.
fn hang(
    panel: &Panel,
    card: Element<ShellMessage>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> (Element<ShellMessage>, (f32, f32)) {
    let screen = ctx.logical_size.0 as f32;
    let side = metric::bar::SIDE;
    let room = (
        Some(screen - 2.0 * side),
        Some(ctx.logical_size.1 as f32 - metric::popover::TOP - side),
    );
    let (width, height) = triton_engine::measure_tree(&card, room, ctx.text);
    let width = width.min(screen - 2.0 * side);
    let center = anchor(panel.kind(), &panel.output, state, screen);
    let left = (center - width * 0.5)
        .round()
        .clamp(side, (screen - width - side).max(side));
    let spring = Spring::SPATIAL_FAST;
    let shown_w = ctx
        .anim
        .spring_px(NodeKey::named("popout-w"), width, spring);
    let shown_h = ctx
        .anim
        .spring_px(NodeKey::named("popout-h"), height, spring);
    let shown_x = ctx.anim.spring_px(NodeKey::named("popout-x"), left, spring);
    let fade = if panel.swaps == 0 {
        1.0
    } else {
        ctx.anim.animate_from(
            ("popout-swap", panel.swaps),
            0.0_f32,
            1.0,
            triton_engine::Transition::from(Motion::ENTER),
        )
    };
    let glass = triton_kit::panel(Material::Glass, RADII.panel, &state.theme)
        .id(NodeKey::named("popout"))
        .absolute()
        .inset_xy(shown_x, metric::popover::TOP)
        .size(shown_w, shown_h)
        .clip()
        .child(
            col()
                .size(width, height)
                .flex_shrink(0.0)
                .opacity(fade)
                .child(card),
        );
    let origin = ((center - left) / width.max(1.0)).clamp(0.0, 1.0);
    (glass, (origin, 0.0))
}

/// When something on for a while ends, as the clock reads: `Until 14:30`.
pub(crate) fn until_label(end: i64, twelve_hour: bool) -> Option<String> {
    let form = if twelve_hour { "%-I:%M %p" } else { "%H:%M" };
    let at = jiff::Timestamp::from_second(end)
        .ok()?
        .to_zoned(jiff::tz::TimeZone::system());
    Some(format!("Until {}", at.strftime(form)))
}
