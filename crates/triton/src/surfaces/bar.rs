//! Triton top bar controller, autohide state machine, minute-aligned live clock,
//! and `triton-kit` view composition.
//!
//! Supports all three display modes Triton offers:
//! - **Autohide:** 2 px top reveal edge per output triggering floating
//!   Glass islands (inset from the top and side edges, dropping in on
//!   `Motion::ENTER`) after a 120 ms normal delay (configurable), a 300 ms
//!   delay when the output has a fullscreen window, and a 250 ms hide delay.
//! - **Pinned:** Full-width Mica strip reserving its own height, with
//!   adaptive bright-wallpaper alpha (`Material::fill_adaptive`).
//! - **Hidden:** Cleanly unmounts bar surfaces.

use crate::clock::Clock;
use crate::keyboard::Rules;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use triton_design::color::STATE_LAYER;
use triton_engine::ui::ClickHandler;
use triton_kit::StateLayerExt;

use crate::metric;
use jiff::Timestamp;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::motion::Motion;
use triton_design::shape::{RADII, SIZE, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::anim::Animated;
use triton_engine::{
    AppCommand, DragPhase, DropShadow, Edges, Element, FontSpec, ImageStyle, NodeKey, OutputInfo,
    Rgba, Spring, SubtreeTransform, SurfaceAnchor, SurfaceKeyboard, SurfaceLayer, SurfaceSize,
    SurfaceSpec, TextOverflow, Transition, ViewContext, box_, icon, image, measure_tree, row, text,
};
use triton_kit::Theme;
use triton_kit::{
    Badge, Button, ButtonSize, ButtonTone, DividerStyle, IconButton, Orientation, PillStatus,
    badged, button, divider, icon_button, island, panel, shadow_gutter, status_pill,
};
use triton_services::apps;

use crate::media::{self, PillDetail};
use crate::pictures::PictureKey;
use crate::shell::{ShellMessage, SurfaceId};
use crate::state::{
    BarMode, NetworkGlyph, OutputKey, ShellState, StatusSummary, SurfaceRole, WorkspaceInfo,
};
use crate::surfaces::bar_layout::{BarItem, BarLayout, Section};
use crate::surfaces::panel::centre::{CentreMsg, CentreView};
use crate::surfaces::panel::{PanelKind, PanelView};
use crate::surfaces::preview::PreviewMsg;
use crate::timer::TimerTag;
use crate::weather;

/// Height in logical pixels of the very top edge: touching it reveals the
/// Autohide bar after the reveal delay alone.
pub const BAR_REVEAL_EDGE_HEIGHT: f32 = 2.0;

/// How far down resting the pointer reveals it. Passing through does not.
pub const BAR_REVEAL_ZONE_HEIGHT: f32 = 8.0;

/// How long the pointer rests in the zone short of the edge.
pub const BAR_REVEAL_DWELL: Duration = Duration::from_millis(120);

/// Top offset in logical pixels for floating Autohide Glass islands.
pub const BAR_TOP_OFFSET: f32 = metric::bar::TOP;

/// Default pointer-hover delay before revealing the Autohide bar (`120 ms`).
pub const BAR_REVEAL_DELAY_DEFAULT: Duration = Duration::from_millis(120);

/// Extended pointer-hover delay when the output has a fullscreen window (`300 ms`).
pub const BAR_REVEAL_DELAY_FULLSCREEN: Duration = Duration::from_millis(300);

/// Pointer-leave delay before retracting a revealed Autohide bar (`250 ms`, as
/// dux-shell has it).
pub const BAR_HIDE_DELAY: Duration = Duration::from_millis(250);

/// Stable max extent height for the floating Autohide bar (top offset + bar
/// height + `ShadowToken::FLOATING` bottom gutter).
pub const BAR_AUTOHIDE_EXTENT_H: u32 = 144;

/// Default logical width used when an output has not reported its logical size.
const DEFAULT_OUTPUT_WIDTH: u32 = 1920;

/// Settle threshold for the 0..=1 bar reveal animation.
const REVEAL_EPSILON: f32 = 0.001;
const TITLE_EPSILON: f32 = 0.001;
const TITLE_SLIDE_PX: f32 = 4.0;

/// Configurable Autohide timing parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarConfig {
    /// Hover delay before revealing on a normal desktop (default `120 ms`).
    pub reveal_delay: Duration,
    /// Hover delay before revealing when the output has a fullscreen window (`300 ms`).
    pub fullscreen_reveal_delay: Duration,
    /// Leave delay before retracting a revealed bar (`250 ms`).
    pub hide_delay: Duration,
}

impl Default for BarConfig {
    fn default() -> Self {
        Self {
            reveal_delay: BAR_REVEAL_DELAY_DEFAULT,
            fullscreen_reveal_delay: BAR_REVEAL_DELAY_FULLSCREEN,
            hide_delay: BAR_HIDE_DELAY,
        }
    }
}

#[derive(Debug, Clone)]
struct TitleTransition {
    initialized_at: Option<Instant>,
    current: Option<TitleSnapshot>,
    outgoing: Option<TitleSnapshot>,
    kind: TitleSwapKind,
    anim: Animated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TitleSnapshot {
    window_id: u64,
    app_id: Option<String>,
    name: String,
    document: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TitleSwapKind {
    /// The entire slot, including the divider, enters or exits.
    Slot,
    /// The window or application changes, leaving the divider in place.
    Window,
    /// Only the document changes.
    Document,
}

impl TitleTransition {
    fn new(reduce_motion: bool, now: Instant) -> Self {
        Self {
            initialized_at: None,
            current: None,
            outgoing: None,
            kind: TitleSwapKind::Slot,
            anim: Animated::new(
                1.0,
                Motion::ENTER.or_reduced(reduce_motion),
                TITLE_EPSILON,
                now,
            ),
        }
    }

    fn sync(&mut self, next: Option<TitleSnapshot>, reduce_motion: bool, now: Instant) -> bool {
        // Startup events can all arrive at the same timestamp.
        if self.initialized_at.is_none() || self.initialized_at == Some(now) {
            self.initialized_at = Some(now);
            self.current = next;
            self.outgoing = None;
            self.kind = TitleSwapKind::Slot;
            self.anim.snap(f32::from(self.current.is_some()), now);
            return false;
        }
        if self.current == next {
            return false;
        }

        self.kind = match (&self.current, &next) {
            (Some(old), Some(new))
                if old.window_id == new.window_id
                    && old.app_id == new.app_id
                    && old.name == new.name =>
            {
                TitleSwapKind::Document
            }
            (Some(_), Some(_)) => TitleSwapKind::Window,
            _ => TitleSwapKind::Slot,
        };
        self.outgoing = std::mem::replace(&mut self.current, next);
        self.set_reduce_motion(reduce_motion, now);
        let target = f32::from(self.current.is_some());
        self.anim.snap(1.0 - target, now);
        self.anim.set_target(target, now);
        true
    }

    fn set_reduce_motion(&mut self, enabled: bool, now: Instant) {
        let motion = if self.kind == TitleSwapKind::Slot && self.current.is_none() {
            Motion::EXIT
        } else {
            Motion::ENTER
        };
        self.anim.set_motion(motion.or_reduced(enabled), now);
    }

    fn is_settled(&self, now: Instant) -> bool {
        self.anim.is_settled(now)
    }
}

#[derive(Debug, Clone)]
struct OutputBarState {
    pointer_inside: bool,
    revealed: bool,
    /// A panel hanging from this bar is open: stay revealed.
    held: bool,
    /// No window wants the bar's place: stay revealed.
    clear: bool,
    reveal_anim: Animated,
    title: TitleTransition,
}

impl OutputBarState {
    fn new(reduce_motion: bool, now: Instant) -> Self {
        Self {
            pointer_inside: false,
            revealed: false,
            held: false,
            clear: false,
            reveal_anim: Animated::new(
                0.0,
                Motion::ENTER.or_reduced(reduce_motion),
                REVEAL_EPSILON,
                now,
            ),
            title: TitleTransition::new(reduce_motion, now),
        }
    }
}

/// The Bar's own timers, one of each per output (`TimerTag::Bar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarTimer {
    /// Autohide: the pointer has rested on the edge long enough to reveal.
    Reveal,
    /// Autohide: the pointer has been away long enough to hide.
    Hide,
}

/// Per-output Bar state machine and `triton-kit` view builder.
#[derive(Debug)]
pub struct BarController {
    config: BarConfig,
    outputs: HashMap<OutputKey, OutputBarState>,
}

impl Default for BarController {
    /// Default Autohide timings.
    fn default() -> Self {
        Self {
            config: BarConfig::default(),
            outputs: HashMap::new(),
        }
    }
}

impl BarController {
    /// Borrow the active [`BarConfig`].
    pub fn config(&self) -> &BarConfig {
        &self.config
    }

    /// Update the normal (non-fullscreen) Autohide reveal delay.
    pub fn set_reveal_delay(&mut self, delay: Duration) {
        self.config.reveal_delay = delay;
    }

    /// Reconcile per-output bar state when outputs are added or removed.
    pub fn sync_outputs(
        &mut self,
        active_keys: &HashSet<OutputKey>,
        reduce_motion: bool,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let mut cmds = Vec::new();
        let removed: Vec<OutputKey> = self
            .outputs
            .keys()
            .copied()
            .filter(|k| !active_keys.contains(k))
            .collect();
        for key in removed {
            self.outputs.remove(&key);
            cmds.push(AppCommand::CancelTimer(TimerTag::Bar(
                BarTimer::Reveal,
                key,
            )));
            cmds.push(AppCommand::CancelTimer(TimerTag::Bar(BarTimer::Hide, key)));
        }
        for &key in active_keys {
            self.outputs
                .entry(key)
                .or_insert_with(|| OutputBarState::new(reduce_motion, now));
        }
        cmds
    }

    /// Update the title displayed on each output after a shell state change.
    pub fn sync_titles(
        &mut self,
        state: &ShellState,
        outputs: &HashMap<String, OutputKey>,
        now: Instant,
    ) {
        for (output_name, &output_key) in outputs {
            let next = title_snapshot(state, output_name);
            self.outputs
                .entry(output_key)
                .or_insert_with(|| OutputBarState::new(state.prefs.reduce_motion, now))
                .title
                .sync(next, state.prefs.reduce_motion, now);
        }
    }

    /// Reset transient Autohide timers/state when switching away from Autohide.
    pub fn on_mode_changed(
        &mut self,
        mode: BarMode,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        if mode == BarMode::Autohide {
            return Vec::new();
        }
        let mut cmds = Vec::new();
        for (&key, out) in &mut self.outputs {
            out.pointer_inside = false;
            out.revealed = false;
            out.clear = false;
            out.reveal_anim.snap(0.0, now);
            cmds.push(AppCommand::CancelTimer(TimerTag::Bar(
                BarTimer::Reveal,
                key,
            )));
            cmds.push(AppCommand::CancelTimer(TimerTag::Bar(BarTimer::Hide, key)));
        }
        cmds
    }

    /// Switch the per-output reveal and title animations to or from fades.
    pub fn set_reduce_motion(&mut self, enabled: bool, now: Instant) {
        let motion = Motion::ENTER.or_reduced(enabled);
        for out in self.outputs.values_mut() {
            out.reveal_anim.set_motion(motion, now);
            out.title.set_reduce_motion(enabled, now);
        }
    }

    /// Whether the Autohide bar on `output` is showing.
    pub fn is_revealed(&self, output: OutputKey) -> bool {
        self.outputs.get(&output).is_some_and(|out| out.revealed)
    }

    /// Keep the Autohide bar on `output` revealed while a panel hangs from it,
    /// then hide it as usual once released.
    pub fn set_held(
        &mut self,
        output: OutputKey,
        held: bool,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let Some(out) = self.outputs.get_mut(&output) else {
            return Vec::new();
        };
        out.held = held;
        if held {
            out.revealed = true;
            out.reveal_anim.set_target(1.0, now);
            vec![
                AppCommand::CancelTimer(TimerTag::Bar(BarTimer::Reveal, output)),
                AppCommand::CancelTimer(TimerTag::Bar(BarTimer::Hide, output)),
            ]
        } else if out.pointer_inside || out.clear {
            Vec::new()
        } else {
            vec![AppCommand::ScheduleTimer {
                tag: TimerTag::Bar(BarTimer::Hide, output),
                delay: self.config.hide_delay,
            }]
        }
    }

    /// Whether any window wants the place of the Autohide bar on `output`. It
    /// stays up while none does, and gets out of the way at once when one does.
    pub fn set_clear(
        &mut self,
        output: OutputKey,
        clear: bool,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let Some(out) = self.outputs.get_mut(&output) else {
            return Vec::new();
        };
        if out.clear == clear {
            return Vec::new();
        }
        out.clear = clear;
        let show = clear || out.held || out.pointer_inside;
        out.revealed = show;
        out.reveal_anim
            .set_target(if show { 1.0 } else { 0.0 }, now);
        vec![
            AppCommand::CancelTimer(TimerTag::Bar(BarTimer::Reveal, output)),
            AppCommand::CancelTimer(TimerTag::Bar(BarTimer::Hide, output)),
            AppCommand::Redraw(SurfaceId {
                role: SurfaceRole::Bar,
                output,
            }),
        ]
    }

    /// The pointer reached the very edge: no need to wait for it to rest.
    pub fn on_edge(
        &mut self,
        output: OutputKey,
        state: &ShellState,
        output_name: &str,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let waiting = self
            .outputs
            .get(&output)
            .is_some_and(|out| out.pointer_inside && !out.revealed);
        if state.prefs.bar_mode != BarMode::Autohide
            || !waiting
            || output_has_fullscreen(state, output_name)
        {
            return Vec::new();
        }
        vec![AppCommand::ScheduleTimer {
            tag: TimerTag::Bar(BarTimer::Reveal, output),
            delay: self.config.reveal_delay,
        }]
    }

    /// Handle pointer entering a Bar surface, `y` below the top of the screen.
    pub fn on_pointer_enter(
        &mut self,
        id: SurfaceId,
        y: f32,
        state: &ShellState,
        output_name: &str,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        if id.role != SurfaceRole::Bar || state.prefs.bar_mode != BarMode::Autohide {
            return Vec::new();
        }
        let out = self
            .outputs
            .entry(id.output)
            .or_insert_with(|| OutputBarState::new(state.prefs.reduce_motion, now));
        out.pointer_inside = true;

        let mut cmds = vec![AppCommand::CancelTimer(TimerTag::Bar(
            BarTimer::Hide,
            id.output,
        ))];
        if out.revealed {
            out.reveal_anim.set_target(1.0, now);
            cmds.push(AppCommand::Redraw(id));
        } else {
            let delay = if output_has_fullscreen(state, output_name) {
                self.config.fullscreen_reveal_delay
            } else if y <= BAR_REVEAL_EDGE_HEIGHT {
                self.config.reveal_delay
            } else {
                self.config.reveal_delay.max(BAR_REVEAL_DWELL)
            };
            cmds.push(AppCommand::ScheduleTimer {
                tag: TimerTag::Bar(BarTimer::Reveal, id.output),
                delay,
            });
        }
        cmds
    }

    /// Handle pointer leaving a Bar surface.
    pub fn on_pointer_leave(
        &mut self,
        id: SurfaceId,
        state: &ShellState,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        if id.role != SurfaceRole::Bar || state.prefs.bar_mode != BarMode::Autohide {
            return Vec::new();
        }
        let out = self
            .outputs
            .entry(id.output)
            .or_insert_with(|| OutputBarState::new(state.prefs.reduce_motion, now));
        out.pointer_inside = false;

        let mut cmds = vec![AppCommand::CancelTimer(TimerTag::Bar(
            BarTimer::Reveal,
            id.output,
        ))];
        if out.revealed && !out.clear {
            cmds.push(AppCommand::ScheduleTimer {
                tag: TimerTag::Bar(BarTimer::Hide, id.output),
                delay: self.config.hide_delay,
            });
        }
        cmds
    }

    /// A Bar timer for `output` ran out.
    pub fn on_timer(
        &mut self,
        timer: BarTimer,
        output: OutputKey,
        state: &ShellState,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let Some(out) = self.outputs.get_mut(&output) else {
            return Vec::new();
        };
        let reveal = match timer {
            BarTimer::Reveal if state.prefs.bar_mode == BarMode::Autohide && out.pointer_inside => {
                true
            }
            BarTimer::Hide
                if state.prefs.bar_mode == BarMode::Autohide
                    && !out.pointer_inside
                    && !out.held
                    && !out.clear =>
            {
                false
            }
            BarTimer::Reveal | BarTimer::Hide => return Vec::new(),
        };
        out.revealed = reveal;
        out.reveal_anim
            .set_target(if reveal { 1.0 } else { 0.0 }, now);
        vec![AppCommand::Redraw(SurfaceId {
            role: SurfaceRole::Bar,
            output,
        })]
    }

    /// Whether the bar reveal or title is animating on this output.
    pub fn is_animating(&self, output: OutputKey, now: Instant) -> bool {
        self.outputs
            .get(&output)
            .is_some_and(|out| !out.reveal_anim.is_settled(now) || !out.title.is_settled(now))
    }

    /// Returns the declarative [`SurfaceSpec`] for `output` in `mode`, or `None`
    /// when `BarMode::Hidden`.
    pub fn surface_spec(mode: BarMode, output: &OutputInfo) -> Option<SurfaceSpec> {
        let width = output.logical_size.map_or(DEFAULT_OUTPUT_WIDTH, |(w, _)| w);
        match mode {
            BarMode::Hidden => None,
            BarMode::Autohide => Some(SurfaceSpec {
                namespace: SurfaceRole::Bar.namespace().to_owned(),
                layer: SurfaceLayer::Top,
                anchor: SurfaceAnchor::TOP | SurfaceAnchor::LEFT | SurfaceAnchor::RIGHT,
                keyboard: SurfaceKeyboard::None,
                exclusive_zone: 0,
                sizing: SurfaceSize::StableExtent {
                    width,
                    height: BAR_AUTOHIDE_EXTENT_H,
                },
                shaped_input: true,
                output: Some(output.name.clone()),
                ..SurfaceSpec::default()
            }),
            BarMode::Pinned => Some(SurfaceSpec {
                namespace: SurfaceRole::Bar.namespace().to_owned(),
                layer: SurfaceLayer::Top,
                anchor: SurfaceAnchor::TOP | SurfaceAnchor::LEFT | SurfaceAnchor::RIGHT,
                keyboard: SurfaceKeyboard::None,
                exclusive_zone: SIZE.bar_height as i32,
                sizing: SurfaceSize::Fixed(width, SIZE.bar_height as u32),
                shaped_input: false,
                output: Some(output.name.clone()),
                ..SurfaceSpec::default()
            }),
        }
    }

    /// Build the Bar element tree for `id` using `triton-kit` components exclusively.
    pub fn view(
        &self,
        id: SurfaceId,
        output_name: &str,
        state: &ShellState,
        ctx: &mut ViewContext<'_>,
    ) -> Element<ShellMessage> {
        match state.prefs.bar_mode {
            BarMode::Pinned => self.view_pinned(id.output, output_name, state, ctx),
            BarMode::Autohide | BarMode::Hidden => self.view_autohide(id, output_name, state, ctx),
        }
    }

    fn view_pinned(
        &self,
        output_key: OutputKey,
        output_name: &str,
        state: &ShellState,
        ctx: &mut ViewContext<'_>,
    ) -> Element<ShellMessage> {
        let theme = &state.theme;
        let bright_backdrop = state.wallpaper.is_bright_backdrop();
        let adaptive_fill =
            Material::Mica.fill_adaptive(&theme.scheme, theme.variant, bright_backdrop);

        let parts = self.parts(output_key, output_name, state, ctx, 0.0, |cluster| cluster);
        let content = row()
            .w_full()
            .items_center()
            .gap(SPACE[2])
            .child_opt(parts.left)
            .child(row().flex_1())
            .child_opt(parts.right);
        let centre = centre_row(parts.centre, parts.pivot, metric::bar::ISLAND_GAP)
            .absolute()
            .inset_xy(0.0, 0.0)
            .h(SIZE.bar_height);

        panel(Material::Mica, RADII.tiled, theme)
            .id(NodeKey::named(&format!("bar-pinned-{output_name}")))
            .bg(Rgba::from_color(adaptive_fill))
            .w_full()
            .h(SIZE.bar_height)
            .p(Edges::new(
                0.0,
                metric::bar::DOCKED_END,
                0.0,
                metric::bar::DOCKED_START,
            ))
            .justify_center()
            .child(content)
            .child(centre)
    }

    /// What the bar holds, cut down to what the output has room for. The clock
    /// stays in the exact centre when it is there, so each side has half of
    /// what it leaves. Only the side that runs out gives anything up: the
    /// window's title first, then the player's artist and title, then the
    /// date, the battery figure and the weather. `frame` puts a cluster in
    /// whatever it sits in.
    fn parts(
        &self,
        output_key: OutputKey,
        output_name: &str,
        state: &ShellState,
        ctx: &mut ViewContext<'_>,
        frame_extra_w: f32,
        frame: impl Fn(Element<ShellMessage>) -> Element<ShellMessage>,
    ) -> Parts {
        let screen = ctx.logical_size.0 as f32;
        let mut fit = Fit::FULL;
        let chosen = loop {
            let raw = self.build_raw(output_key, output_name, state, &fit, ctx);
            let over = raw.over(screen, frame_extra_w);
            if over == Side::Neither {
                break raw;
            }
            let Some(smaller) = fit.smaller(over, &state.prefs.bar_layout) else {
                break raw;
            };
            fit = smaller;
        };
        // Measured at the sizes they are going to, then drawn on the way.
        // Islands there when the bar is first drawn come with it.
        let up = NodeKey::named(&format!("bar-up-{output_name}"));
        let arriving = if ctx.anim.velocity::<f32>(up).is_some() {
            Arriving::Fade
        } else {
            Arriving::Shown
        };
        ctx.anim.animate(up, 0.0, Transition::INSTANT);
        let wrap = |(cluster, key, width): RawIsland, section, ctx: &mut ViewContext<'_>| {
            let (cluster, shown) = settle(cluster, width, key, section, arriving, ctx);
            frame(cluster).id(key).opacity(shown)
        };
        Parts {
            left: chosen.left.map(|item| wrap(item, Section::Left, ctx)),
            centre: chosen
                .centre
                .into_iter()
                .map(|item| wrap(item, Section::Centre, ctx))
                .collect(),
            pivot: chosen.pivot,
            right: chosen.right.map(|item| wrap(item, Section::Right, ctx)),
        }
    }

    /// Every section at the detail `fit` allows, measured once per island so
    /// the winning fit is reused directly for drawing.
    fn build_raw(
        &self,
        output_key: OutputKey,
        output_name: &str,
        state: &ShellState,
        fit: &Fit,
        ctx: &mut ViewContext<'_>,
    ) -> RawParts {
        let layout = &state.prefs.bar_layout;
        let corner = |section: Section, ctx: &mut ViewContext<'_>| -> Option<RawIsland> {
            let items: Vec<Element<ShellMessage>> = layout
                .section(section)
                .into_iter()
                .flat_map(|item| self.item(item, output_key, output_name, state, fit, ctx))
                .collect();
            let name = match section {
                Section::Left => "left",
                _ => "right",
            };
            (!items.is_empty()).then(|| {
                let key = NodeKey::named(&format!("bar-island-{name}-{output_name}"));
                let cluster = row().gap(metric::bar::GAP).items_center().children(items);
                let width = width_of(&cluster, ctx);
                (cluster, key, width)
            })
        };
        let left = corner(Section::Left, ctx);
        let right = corner(Section::Right, ctx);
        let mut centre = Vec::new();
        let mut pivot = None;
        for item in layout.section(Section::Centre) {
            let parts = self.item(item, output_key, output_name, state, fit, ctx);
            if parts.is_empty() {
                continue;
            }
            if item == BarItem::Clock {
                pivot = Some(centre.len());
            }
            let key = NodeKey::named(&format!("bar-island-{}-{output_name}", item.name()));
            let cluster = row().gap(metric::bar::GAP).items_center().children(parts);
            let width = width_of(&cluster, ctx);
            centre.push((cluster, key, width));
        }
        RawParts {
            left,
            centre,
            pivot,
            right,
        }
    }

    /// What `item` puts on the bar; nothing while it has nothing to show.
    fn item(
        &self,
        item: BarItem,
        output_key: OutputKey,
        output_name: &str,
        state: &ShellState,
        fit: &Fit,
        ctx: &mut ViewContext<'_>,
    ) -> Vec<Element<ShellMessage>> {
        match item {
            BarItem::Launcher => vec![view_launcher_button(output_name, &state.theme)],
            BarItem::Workspaces => vec![view_workspaces(output_name, state, ctx)],
            BarItem::Title => view_focused_title(
                self.outputs.get(&output_key).map(|out| &out.title),
                output_name,
                state,
                fit.title,
                ctx.now,
                ctx.anim.reduce_motion(),
            )
            .into_iter()
            .collect(),
            BarItem::Media => state
                .media
                .on_bar(&state.system.media)
                .map(|player| media::pill(output_name, player, fit.media, state, ctx))
                .into_iter()
                .collect(),
            BarItem::Clock => vec![view_clock(
                &state.clock,
                output_name,
                state,
                fit.date,
                ctx.now,
            )],
            BarItem::Weather if fit.weather => {
                let at = state.clock.timestamp(ctx.now);
                view_weather(output_name, state, at).into_iter().collect()
            }
            BarItem::Weather => Vec::new(),
            BarItem::Privacy => {
                let status = state.status();
                [
                    view_cast_chip(output_name, state, ctx),
                    view_mic_chip(output_name, &status, &state.theme, ctx),
                    view_privacy_chip(output_name, state, ctx),
                ]
                .into_iter()
                .flatten()
                .collect()
            }
            BarItem::Readings => view_stats_pills(output_name, state, ctx),
            BarItem::Tray => view_tray_button(output_name, state, ctx)
                .into_iter()
                .collect(),
            BarItem::Layout => view_layout_button(output_name, state, ctx)
                .into_iter()
                .collect(),
            BarItem::Status => {
                let status = state.status();
                vec![view_status_pill(
                    output_name,
                    state,
                    &status,
                    fit.figure,
                    ctx,
                )]
            }
            BarItem::Notifications => {
                let status = state.status();
                vec![view_notification_bell(output_name, state, &status, ctx)]
            }
        }
    }

    fn view_autohide(
        &self,
        id: SurfaceId,
        output_name: &str,
        state: &ShellState,
        ctx: &mut ViewContext<'_>,
    ) -> Element<ShellMessage> {
        let theme = &state.theme;

        // Always keep the top zone mounted so the pointer can reveal the Bar
        // while the rest of the surface remains click-through. Over a
        // fullscreen window only the edge itself is taken.
        let zone = if output_has_fullscreen(state, output_name) {
            BAR_REVEAL_EDGE_HEIGHT
        } else {
            BAR_REVEAL_ZONE_HEIGHT
        };
        let output = id.output;
        let reveal_edge = box_()
            .id(NodeKey::named(&format!("bar-reveal-edge-{output_name}")))
            .w_full()
            .h(zone)
            .bg(Rgba::TRANSPARENT)
            .hoverable()
            .child(
                box_()
                    .w_full()
                    .h(BAR_REVEAL_EDGE_HEIGHT)
                    .on_hover(move |on| {
                        if on {
                            ShellMessage::BarEdge(output)
                        } else {
                            ShellMessage::None
                        }
                    }),
            );

        let (revealed, progress) = self.outputs.get(&id.output).map_or((false, 0.0), |out| {
            (out.revealed, out.reveal_anim.value(ctx.now))
        });

        let mut root = box_().w_full().h_full().child(reveal_edge);

        if revealed || progress > REVEAL_EPSILON {
            let gutter = DropShadow::from(ShadowToken::FLOATING).gutter();
            let translate_y = if state.prefs.reduce_motion {
                0.0
            } else {
                -(SIZE.bar_height + BAR_TOP_OFFSET) * (1.0 - progress)
            };
            let slide = SubtreeTransform {
                translate_y,
                opacity: progress.clamp(0.0, 1.0),
                ..SubtreeTransform::IDENTITY
            };

            let parts = self.parts(
                output,
                output_name,
                state,
                ctx,
                metric::bar::PAD * 2.0,
                |cluster| island(theme).child(cluster),
            );
            // The shadow gutter pads each island; pull it back so the island
            // itself sits `bar::SIDE` from the screen edge.
            let left_island = parts.left.map(|left| {
                shadow_gutter(left).m(Edges::new(0.0, 0.0, 0.0, metric::bar::SIDE - gutter.left))
            });
            let right_island = parts.right.map(|right| {
                shadow_gutter(right).m(Edges::new(0.0, metric::bar::SIDE - gutter.right, 0.0, 0.0))
            });

            let islands_row = row()
                .id(NodeKey::named(&format!("bar-islands-{output_name}")))
                .absolute()
                .inset_xy(0.0, BAR_TOP_OFFSET - gutter.top)
                .w_full()
                .items_center()
                .transform(slide)
                .child_opt(left_island)
                .child(row().flex_1())
                .child_opt(right_island);

            let centre = centre_row(
                parts.centre.into_iter().map(shadow_gutter).collect(),
                parts.pivot,
                metric::bar::ISLAND_GAP - gutter.left - gutter.right,
            )
            .absolute()
            .inset_xy(0.0, BAR_TOP_OFFSET - gutter.top)
            .transform(slide);

            root = root.child(islands_row).child(centre);
        }

        root
    }
}

type RawIsland = (Element<ShellMessage>, NodeKey, f32);

struct RawParts {
    left: Option<RawIsland>,
    centre: Vec<RawIsland>,
    pivot: Option<usize>,
    right: Option<RawIsland>,
}

impl RawParts {
    /// Which halves of an output `screen` wide the corners and the centre
    /// overrun.
    fn over(&self, screen: f32, frame_extra_w: f32) -> Side {
        let gap = metric::bar::ISLAND_GAP;
        let corner = |el: &Option<RawIsland>| {
            el.as_ref()
                .map_or(0.0, |(_, _, w)| w + frame_extra_w + metric::bar::SIDE + gap)
        };
        let left = corner(&self.left);
        let right = corner(&self.right);
        let widths: Vec<f32> = self
            .centre
            .iter()
            .map(|(_, _, w)| w + frame_extra_w)
            .collect();
        let run = |w: &[f32]| w.iter().map(|w| w + gap).sum::<f32>();
        let half = screen * 0.5;
        let (left, right) = match self.pivot.and_then(|at| Some((at, *widths.get(at)?))) {
            Some((at, pivot)) => {
                let middle = pivot * 0.5;
                (
                    left + run(&widths[..at]) + middle,
                    right + run(&widths[at + 1..]) + middle,
                )
            }
            None => {
                let middle = run(&widths) * 0.5;
                (left + middle, right + middle)
            }
        };
        Side::of(left > half, right > half)
    }
}

/// The bar's pieces, ready to be placed.
struct Parts {
    left: Option<Element<ShellMessage>>,
    /// The centre's islands, in order.
    centre: Vec<Element<ShellMessage>>,
    /// The clock's place among them, which keeps the middle of the screen.
    pivot: Option<usize>,
    right: Option<Element<ShellMessage>>,
}

/// A half of the bar, either, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Neither,
    Left,
    Right,
    Both,
}

impl Side {
    const fn of(left: bool, right: bool) -> Self {
        match (left, right) {
            (false, false) => Self::Neither,
            (true, false) => Self::Left,
            (false, true) => Self::Right,
            (true, true) => Self::Both,
        }
    }

    const fn meets(self, other: Self) -> bool {
        match (self, other) {
            (Self::Neither, _) | (_, Self::Neither) => false,
            (Self::Both, _) | (_, Self::Both) => true,
            (a, b) => matches!(
                (a, b),
                (Self::Left, Self::Left) | (Self::Right, Self::Right)
            ),
        }
    }

    /// The half `item` takes room from: its corner's, or in the centre the
    /// clock's side it sits on; the clock itself, or a centre without one,
    /// takes from both.
    fn holding(item: BarItem, layout: &BarLayout) -> Self {
        match layout.section_of(item) {
            None => Self::Neither,
            Some(Section::Left) => Self::Left,
            Some(Section::Right) => Self::Right,
            Some(Section::Centre) => {
                let centre = layout.section(Section::Centre);
                let at = |i: BarItem| centre.iter().position(|c| *c == i);
                match (at(item), at(BarItem::Clock)) {
                    (Some(i), Some(clock)) if i < clock => Self::Left,
                    (Some(i), Some(clock)) if i > clock => Self::Right,
                    _ => Self::Both,
                }
            }
        }
    }
}

/// How much detail the bar keeps, from all of it down.
#[derive(Debug, Clone, Copy)]
struct Fit {
    /// How wide the focused window's document may be; none at zero.
    title: f32,
    date: bool,
    figure: bool,
    weather: bool,
    media: PillDetail,
}

impl Fit {
    const FULL: Self = Self {
        title: metric::bar::TITLE_MAX,
        date: true,
        figure: true,
        weather: true,
        media: PillDetail::Full,
    };

    /// The next thing to give up from the side `over` that has run out of
    /// room: the title, the player, the date, the battery figure, the weather.
    fn smaller(self, over: Side, layout: &BarLayout) -> Option<Self> {
        let on = |item: BarItem| Side::holding(item, layout).meets(over);
        if self.title > 0.0 && on(BarItem::Title) {
            let title = if self.title > metric::bar::TITLE_MAX * 0.5 {
                metric::bar::TITLE_MAX * 0.5
            } else {
                0.0
            };
            return Some(Self { title, ..self });
        }
        if on(BarItem::Media) {
            match self.media {
                PillDetail::Full => {
                    return Some(Self {
                        media: PillDetail::NoArtist,
                        ..self
                    });
                }
                PillDetail::NoArtist => {
                    return Some(Self {
                        media: PillDetail::Compact,
                        ..self
                    });
                }
                PillDetail::Compact => {}
            }
        }
        if self.date && on(BarItem::Clock) {
            return Some(Self {
                date: false,
                ..self
            });
        }
        if self.figure && on(BarItem::Status) {
            return Some(Self {
                figure: false,
                ..self
            });
        }
        if self.weather && on(BarItem::Weather) {
            return Some(Self {
                weather: false,
                ..self
            });
        }
        None
    }
}

/// How an island the bar has not drawn before comes in.
#[derive(Debug, Clone, Copy)]
enum Arriving {
    /// With the bar, which has its own way in.
    Shown,
    /// Onto a bar already up: it fades in.
    Fade,
}

/// `cluster` in a box whose width springs to the cluster's, so an island
/// grows and shrinks as a chip comes and goes instead of jumping, with how far
/// the island is in.
fn settle(
    cluster: Element<ShellMessage>,
    width: f32,
    key: NodeKey,
    section: Section,
    arriving: Arriving,
    ctx: &mut ViewContext<'_>,
) -> (Element<ShellMessage>, f32) {
    let drawn = ctx
        .anim
        .spring_px(key.child("width"), width, Spring::SPATIAL);
    let from = match arriving {
        Arriving::Shown => 1.0,
        Arriving::Fade => 0.0,
    };
    let shown = ctx
        .anim
        .animate_from(key.child("in"), from, 1.0, Motion::ENTER);
    let held = row()
        .w(drawn)
        .flex_shrink(0.0)
        .items_center()
        .clip()
        .child(cluster.flex_shrink(0.0));
    let held = match section {
        Section::Left => held,
        Section::Centre => held.justify_center(),
        Section::Right => held.justify_end(),
    };
    (held, shown)
}

fn width_of(element: &Element<ShellMessage>, ctx: &mut ViewContext<'_>) -> f32 {
    measure_tree(element, (None, None), ctx.text).0
}

/// The centre's islands. With the clock among them it keeps the exact middle
/// and the rest grow out from it, so it stays put whatever comes and goes;
/// without, they are centred together.
fn centre_row(
    mut islands: Vec<Element<ShellMessage>>,
    pivot: Option<usize>,
    gap: f32,
) -> Element<ShellMessage> {
    let Some(at) = pivot else {
        return row()
            .w_full()
            .items_center()
            .justify_center()
            .gap(gap)
            .children(islands);
    };
    let after = islands.split_off(at + 1);
    let clock = islands.pop();
    row()
        .w_full()
        .items_center()
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .justify_end()
                .gap(gap)
                .children(islands),
        )
        .child_opt(clock.map(|c| c.flex_shrink(0.0).m(Edges::new(0.0, gap, 0.0, gap))))
        .child(row().flex_1().min_w(0.0).gap(gap).children(after))
}

/// `element` opens `kind`: it says where it is as it is released, just before
/// its click, so the popout hangs under it wherever it sits on the bar.
pub(crate) fn anchors(
    element: Element<ShellMessage>,
    kind: PanelKind,
    output_name: &str,
) -> Element<ShellMessage> {
    let output = output_name.to_owned();
    element.on_drag_gesture(move |drag| {
        (drag.phase == DragPhase::End)
            .then(|| ShellMessage::Anchor(kind, output.clone(), drag.rect.x + drag.rect.w * 0.5))
    })
}

/// Whether this output's bar has `kind` hanging from it.
fn is_open(state: &ShellState, output_name: &str, kind: PanelKind) -> bool {
    state
        .panel
        .as_ref()
        .is_some_and(|p| p.is_open() && p.kind() == kind && p.output == output_name)
}

fn output_has_fullscreen(state: &ShellState, output_name: &str) -> bool {
    let Some(ref win) = state.focused_window else {
        return false;
    };
    if !win.fills(&state.outputs) {
        return false;
    }
    match win.output.as_deref() {
        Some(win_out) => win_out == output_name,
        None => state.focused_output.as_deref() == Some(output_name),
    }
}

/// The window an output's Bar names. While a panel holds the keyboard niri has
/// no focused window, so it is the one the shown workspace would return to.
fn titled_window(state: &ShellState, output_name: &str) -> Option<crate::state::FocusedWindow> {
    if let Some(win) = focused_window_for_output(state, output_name) {
        return Some(win.clone());
    }
    let active = state
        .workspaces
        .iter()
        .find(|w| w.output == output_name && w.is_active)?
        .active_window_id?;
    let win = state.windows.iter().find(|w| w.id == active)?;
    Some(crate::state::FocusedWindow {
        id: win.id,
        title: win.title.clone(),
        app_id: win.app_id.clone(),
        tile: (0, 0),
        output: Some(output_name.to_owned()),
    })
}

fn focused_window_for_output<'a>(
    state: &'a ShellState,
    output_name: &str,
) -> Option<&'a crate::state::FocusedWindow> {
    let win = state.focused_window.as_ref()?;
    match win.output.as_deref() {
        Some(win_out) if win_out == output_name => Some(win),
        None if state.focused_output.as_deref() == Some(output_name) => Some(win),
        _ => None,
    }
}

/// The wave identity button. It emits [`ShellMessage::LauncherClicked`].
fn view_launcher_button(output_name: &str, theme: &Theme) -> Element<ShellMessage> {
    let bg = Rgba::from_color(theme.scheme.primary);
    let fg = Rgba::from_color(theme.scheme.on_primary);
    box_()
        .id(NodeKey::named(&format!("bar-launcher-{output_name}")))
        .size(metric::bar::ITEM, metric::bar::ITEM)
        .items_center()
        .justify_center()
        .wave()
        .bg(bg)
        .state_layers(bg, fg)
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(|| ShellMessage::LauncherClicked)
        .child(icon(Icon::Apps, IconStyle::Outlined, SIZE.icon_m, fg))
}

fn view_workspaces(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let mut workspaces: Vec<&WorkspaceInfo> = state
        .workspaces
        .iter()
        .filter(|w| w.output == output_name)
        .collect();
    workspaces.sort_by_key(|w| w.idx);

    let ring = match state.prefs.bar_mode {
        BarMode::Pinned => Rgba::from_color(Material::Mica.fill_adaptive(
            &theme.scheme,
            theme.variant,
            state.wallpaper.is_bright_backdrop(),
        )),
        BarMode::Autohide | BarMode::Hidden => theme.material_fill(Material::Glass),
    };

    let ws_strip_key = NodeKey::named(&format!("bar-workspaces-{output_name}"));
    let h = metric::bar::WORKSPACE;
    let mut buttons = Vec::with_capacity(workspaces.len());
    let mut active_target = None;
    let mut x = 0.0;
    for ws in workspaces {
        let label = ws.name.clone().unwrap_or_else(|| ws.idx.to_string());
        let named = label.chars().count() > 2;
        let ws_id = ws.id;
        let key = NodeKey::named(&format!("bar-ws-{output_name}-{ws_id}"));
        let m = ctx.anim.spring(
            key.child("pill morph"),
            f32::from(ws.is_active),
            Spring::SPATIAL_FAST,
        );
        let w = h + (metric::bar::WORKSPACE_ACTIVE - h) * m;

        let settled_min = if ws.is_active {
            metric::bar::WORKSPACE_ACTIVE
        } else {
            h
        };
        let settled_w = if named {
            let font = FontSpec::from(TypeStyle::WORKSPACE);
            let text_w = ctx.text.measure(&label, &font, None).width.ceil();
            (text_w + metric::bar::STATUS_PAD * 2.0)
                .clamp(settled_min, metric::bar::WORKSPACE_NAME_MAX)
        } else {
            settled_min
        };
        if ws.is_active {
            active_target = Some((x, settled_w));
        }
        x += settled_w + metric::bar::GAP;

        let fg_t = if ws.is_active {
            theme.scheme.on_primary
        } else {
            theme.scheme.on_surface_variant
        };
        let fg = ctx.anim.color(
            key.child("pill fg"),
            Rgba::from_color(fg_t),
            Spring::EFFECTS_FAST,
        );
        let pill = box_().id(key).h(h);
        let pill = if named {
            pill.min_w(w)
                .max_w(metric::bar::WORKSPACE_NAME_MAX)
                .px(metric::bar::STATUS_PAD)
                .flex_shrink(0.0)
        } else {
            pill.w(w)
        };
        let label = text(label, TypeStyle::WORKSPACE, fg);
        let mut el = pill
            .items_center()
            .justify_center()
            .pill(h)
            .bg(Rgba::TRANSPARENT)
            .state_layers(Rgba::TRANSPARENT, fg)
            .press_scale(triton_design::motion::PRESS_SCALE)
            .on_click(move || ShellMessage::FocusWorkspace(ws_id))
            .on_hover(move |inside| ShellMessage::Preview(PreviewMsg::Pill(ws_id, inside)))
            .child(if named {
                label.min_w(0.0).truncate()
            } else {
                label
            });
        if ws.is_urgent {
            el = badged(el, Badge::Dot(ring), theme);
        }
        buttons.push(el);
    }
    let indicator = active_target.map(|(target_x, target_w)| {
        let ind_x = ctx.anim.spring_px(
            ws_strip_key.child("active-x"),
            target_x,
            Spring::SPATIAL_FAST,
        );
        let ind_w = ctx.anim.spring_px(
            ws_strip_key.child("active-w"),
            target_w,
            Spring::SPATIAL_FAST,
        );
        box_()
            .id(NodeKey::named(&format!("bar-ws-indicator-{output_name}")))
            .absolute()
            .inset_xy(ind_x, 0.0)
            .w(ind_w)
            .h(h)
            .pill(h)
            .bg(Rgba::from_color(theme.scheme.primary))
    });

    // Paint the shared indicator behind the buttons. The wheel walks the strip.
    row()
        .id(ws_strip_key)
        .h(h)
        .gap(metric::bar::GAP)
        .items_center()
        .on_scroll(|delta| Some(ShellMessage::ScrollWorkspaces(delta.dy)))
        .child_opt(indicator)
        .children(buttons)
}

/// The window's application icon, or a generic one.
fn window_icon_by_app(app_id: Option<&str>, state: &ShellState) -> Element<ShellMessage> {
    let loaded = app_id
        .and_then(|id| apps::find_by_app_id(&state.apps, id))
        .and_then(|app| app.icon.clone())
        .and_then(|name| state.pictures.get(&PictureKey::Icon(name)));
    match loaded {
        Some(id) => image(id, ImageStyle::default())
            .size(SIZE.icon_m, SIZE.icon_m)
            .flex_shrink(0.0),
        None => icon(
            Icon::WebAsset,
            IconStyle::Filled,
            SIZE.icon_m,
            Rgba::from_color(state.theme.scheme.primary),
        ),
    }
}

/// The application's name and, when it says more, the window's title.
fn window_names(win: &crate::state::FocusedWindow, state: &ShellState) -> (String, String) {
    let app = win.app_id.as_deref().map(|id| {
        apps::find_by_app_id(&state.apps, id).map_or_else(|| id.to_owned(), |app| app.name.clone())
    });
    match app {
        Some(app) if app.eq_ignore_ascii_case(&win.title) => (app, String::new()),
        Some(app) => (app, win.title.clone()),
        None => (win.title.clone(), String::new()),
    }
}

fn title_snapshot(state: &ShellState, output_name: &str) -> Option<TitleSnapshot> {
    let win = titled_window(state, output_name)?;
    let (name, document) = window_names(&win, state);
    (!name.is_empty()).then_some(TitleSnapshot {
        window_id: win.id,
        app_id: win.app_id,
        name,
        document,
    })
}

fn title_content(
    snapshot: &TitleSnapshot,
    state: &ShellState,
    document: Option<Element<ShellMessage>>,
) -> Element<ShellMessage> {
    row()
        .gap(metric::bar::TITLE_GAP)
        .items_center()
        .child(window_icon_by_app(snapshot.app_id.as_deref(), state))
        .child(text(
            snapshot.name.clone(),
            TypeStyle::LABEL_L,
            Rgba::from_color(state.theme.scheme.on_surface),
        ))
        .child_opt(document)
}

fn title_doc(document: &str, room: f32, theme: &Theme) -> Option<Element<ShellMessage>> {
    (!document.is_empty() && room > 0.0).then(|| {
        box_().max_w(room).child(
            text(
                document.to_owned(),
                TypeStyle::BODY_S,
                Rgba::from_color(theme.scheme.on_surface_variant),
            )
            .text_overflow(TextOverflow::Fade(metric::bar::TITLE_FADE as u16)),
        )
    })
}

fn title_transform(opacity: f32, slide: f32, reduce_motion: bool) -> SubtreeTransform {
    SubtreeTransform {
        translate_y: if reduce_motion {
            0.0
        } else {
            slide * (1.0 - opacity)
        },
        opacity,
        ..SubtreeTransform::IDENTITY
    }
}

/// Keep the divider and application identity in place when only the document changes.
fn view_focused_title(
    title_state: Option<&TitleTransition>,
    output_name: &str,
    state: &ShellState,
    room: f32,
    now: Instant,
    reduce_motion: bool,
) -> Option<Element<ShellMessage>> {
    let theme = &state.theme;
    let key = NodeKey::named(&format!("bar-title-{output_name}"));
    let with_divider = |title| {
        row()
            .gap(metric::bar::TITLE_PAD)
            .px(metric::bar::TITLE_PAD)
            .items_center()
            .child(
                divider(Orientation::Vertical, DividerStyle::OnGlass, theme)
                    .h(metric::bar::DIVIDER),
            )
            .child(title)
    };
    let doc = |snapshot: &TitleSnapshot| title_doc(&snapshot.document, room, theme);
    let content = |snapshot| title_content(snapshot, state, doc(snapshot));
    let Some(transition) = title_state.filter(|ts| ts.initialized_at.is_some()) else {
        let current = title_snapshot(state, output_name)?;
        return Some(with_divider(content(&current).id(key)));
    };

    let p = transition.anim.value(now).clamp(0.0, 1.0);
    let Some(cur) = &transition.current else {
        let old = transition.outgoing.as_ref()?;
        if transition.is_settled(now) && p <= TITLE_EPSILON {
            return None;
        }
        return Some(
            box_().w(0.0).h(metric::bar::ITEM).items_center().child(
                with_divider(content(old).id(key))
                    .absolute()
                    .inset_xy(0.0, 0.0)
                    .h(metric::bar::ITEM)
                    .transform(title_transform(p, -TITLE_SLIDE_PX, reduce_motion)),
            ),
        );
    };

    let animating = !transition.is_settled(now) && p < 1.0 - TITLE_EPSILON;
    let incoming = if animating {
        title_transform(p, TITLE_SLIDE_PX, reduce_motion)
    } else {
        SubtreeTransform::IDENTITY
    };
    let outgoing = title_transform(1.0 - p, -TITLE_SLIDE_PX, reduce_motion);
    let overlay = |el: Element<ShellMessage>| el.absolute().inset_xy(0.0, 0.0).transform(outgoing);
    let old = transition.outgoing.as_ref().filter(|_| animating);
    Some(match transition.kind {
        TitleSwapKind::Slot => with_divider(content(cur).id(key)).transform(incoming),
        TitleSwapKind::Window => with_divider(
            box_()
                .id(key)
                .items_center()
                .child(content(cur).transform(incoming))
                .child_opt(old.map(|snapshot| overlay(content(snapshot)))),
        ),
        TitleSwapKind::Document => {
            let next_doc = doc(cur);
            let prev_doc = old.and_then(doc);
            let document = (next_doc.is_some() || prev_doc.is_some()).then(|| {
                let slot = box_()
                    .id(NodeKey::named(&format!("bar-title-doc-{output_name}")))
                    .items_center();
                if let Some(next) = next_doc {
                    slot.child(next.transform(incoming))
                        .child_opt(prev_doc.map(overlay))
                } else {
                    slot.w(0.0).h(metric::bar::ITEM).child(overlay(
                        row()
                            .h(metric::bar::ITEM)
                            .items_center()
                            .child_opt(prev_doc),
                    ))
                }
            });
            with_divider(title_content(cur, state, document).id(key))
        }
    })
}

/// Whether the centre panel on this output is showing `view`.
pub(crate) fn centre_shows(state: &ShellState, output_name: &str, view: CentreView) -> bool {
    state.panel.as_ref().is_some_and(|p| {
        p.is_open()
            && p.output == output_name
            && matches!(&p.view, PanelView::Centre(open) if open.view == view)
    })
}

/// The sky and the temperature, which open the weather view; with no place
/// set, the way to set one. Nothing before the first reading.
fn view_weather(
    output_name: &str,
    state: &ShellState,
    at: Timestamp,
) -> Option<Element<ShellMessage>> {
    if !state.weather.show {
        return None;
    }
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let lit = centre_shows(state, output_name, CentreView::Weather);
    let (fill, ink) = if lit {
        (
            Rgba::from_color(scheme.secondary_container),
            Rgba::from_color(scheme.on_secondary_container),
        )
    } else {
        (Rgba::TRANSPARENT, Rgba::from_color(scheme.on_surface))
    };
    let hover = if lit {
        fill.over(ink, STATE_LAYER.hover)
    } else {
        theme.veil()
    };
    let item = anchors(row(), PanelKind::Centre, output_name)
        .id(NodeKey::named(&format!("bar-weather-{output_name}")))
        .pill(metric::bar::ITEM)
        .bg(fill)
        .hover_bg(hover)
        .press_bg(theme.veil_hi())
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(|| ShellMessage::Centre(CentreMsg::Island(CentreView::Weather)))
        .h(metric::bar::ITEM)
        .px(metric::bar::CLOCK_PAD)
        .gap(metric::weather::GAP)
        .items_center();
    let words = |text_of: String| text(text_of, FontSpec::from(TypeStyle::LABEL_L).tabular(), ink);
    if state.weather.place.is_none() && !state.weather.automatic {
        return Some(
            item.child(icon(
                Icon::LocationOff,
                IconStyle::Outlined,
                metric::weather::GLYPH,
                ink,
            ))
            .child(words("Set location".to_owned())),
        );
    }
    let held = state.system.weather.as_ref()?;
    let far = weather::imperial(state.weather.units, state.imperial);
    let (glyph, _) = weather::condition(held.now.code, held.now.day);
    let warning = weather::severe(held.now.code).then(|| {
        row()
            .size(metric::weather::GLYPH, metric::weather::GLYPH)
            .rounded(metric::weather::GLYPH * 0.5)
            .items_center()
            .justify_center()
            .bg(Rgba::from_color(scheme.tertiary_container))
            .child(icon(
                Icon::Warning,
                IconStyle::Filled,
                metric::weather::GLYPH - metric::weather::GAP,
                scheme.on_tertiary_container,
            ))
    });
    let dim = if weather::stale(held, at) {
        metric::weather::STALE
    } else {
        1.0
    };
    Some(
        item.opacity(dim)
            .child(icon(glyph, IconStyle::Filled, metric::weather::GLYPH, ink))
            .child(words(weather::degrees(held.now.temperature, far)))
            .child_opt(warning),
    )
}

/// Time and date on one baseline, one size, told apart by weight and tone. It
/// opens the calendar, and is lit while that is up.
fn view_clock(
    clock: &Clock,
    output_name: &str,
    state: &ShellState,
    date: bool,
    now: Instant,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let lit = centre_shows(state, output_name, CentreView::Calendar);
    let (fill, on, quiet) = if lit {
        let ink = Rgba::from_color(scheme.on_secondary_container);
        (Rgba::from_color(scheme.secondary_container), ink, ink)
    } else {
        (
            Rgba::TRANSPARENT,
            Rgba::from_color(scheme.on_surface),
            Rgba::from_color(scheme.on_surface_variant),
        )
    };
    let hover = if lit {
        fill.over(on, STATE_LAYER.hover)
    } else {
        theme.veil()
    };
    anchors(row(), PanelKind::Centre, output_name)
        .id(NodeKey::named(&format!("bar-clock-{output_name}")))
        .pill(metric::bar::ITEM)
        .bg(fill)
        .hover_bg(hover)
        .press_bg(theme.veil_hi())
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(|| ShellMessage::Centre(CentreMsg::Island(CentreView::Calendar)))
        .h(metric::bar::ITEM)
        .px(metric::bar::CLOCK_PAD)
        .gap(metric::bar::CLOCK_GAP)
        .items_center()
        .child(text(
            clock.format_time(now),
            FontSpec::from(TypeStyle::CLOCK).tabular(),
            on,
        ))
        .child_opt(date.then(|| {
            text(
                clock.format_date(now),
                FontSpec::from(TypeStyle::CLOCK_DATE).tabular(),
                quiet,
            )
        }))
}

fn battery_low(status: &StatusSummary) -> bool {
    !status.charging
        && status
            .battery_percent
            .is_some_and(|pct| f32::from(pct) <= metric::bar::LOW_BATTERY)
}

/// Blue is fine, warm wants attention, red is urgent.
fn pill_status_for(status: &StatusSummary) -> PillStatus {
    let low = battery_low(status);
    if low
        && status
            .battery_percent
            .is_some_and(|pct| f32::from(pct) <= metric::bar::CRITICAL_BATTERY)
    {
        PillStatus::Urgent
    } else if low || status.network == Some(NetworkGlyph::Offline) {
        PillStatus::Attention
    } else {
        PillStatus::Primary
    }
}

fn status_fg(status: PillStatus, theme: &Theme) -> Rgba {
    let color = match status {
        PillStatus::Primary => theme.scheme.on_primary_container,
        PillStatus::Attention => theme.scheme.on_tertiary_container,
        PillStatus::Urgent => theme.scheme.on_error_container,
        PillStatus::Neutral => theme.scheme.on_surface,
        PillStatus::Open => theme.scheme.on_primary,
    };
    Rgba::from_color(color)
}

pub(crate) fn volume_icon(percent: u8, muted: bool) -> Icon {
    if muted || percent == 0 {
        Icon::VolumeOff
    } else if percent < 40 {
        Icon::VolumeDown
    } else {
        Icon::VolumeUp
    }
}

pub(crate) fn battery_icon(percent: u8) -> Icon {
    const LEVELS: [Icon; 6] = [
        Icon::Battery1Bar,
        Icon::Battery2Bar,
        Icon::Battery3Bar,
        Icon::Battery4Bar,
        Icon::Battery5Bar,
        Icon::Battery6Bar,
    ];
    let sixths = (usize::from(percent.min(100)) * 6 + 50) / 100;
    LEVELS[sixths.clamp(1, LEVELS.len()) - 1]
}

/// Only what the machine has: link, sound and battery.
fn status_items(
    status: &StatusSummary,
    fg: Rgba,
    figure: bool,
    backlight: bool,
    text_engine: &mut triton_engine::TextEngine,
) -> Vec<Element<ShellMessage>> {
    let glyph = |g| icon(g, IconStyle::Filled, SIZE.icon_m, fg);
    let mut items = Vec::new();
    if let Some(network) = status.network {
        items.push(glyph(match network {
            NetworkGlyph::Wifi => Icon::Wifi,
            NetworkGlyph::Wired => Icon::Lan,
            NetworkGlyph::Offline => Icon::WifiOff,
        }));
    }
    if let Some((percent, muted)) = status.volume {
        items.push(glyph(volume_icon(percent, muted)));
    }
    if let Some(percent) = status.battery_percent {
        let battery = if status.charging {
            glyph(Icon::Bolt)
        } else if battery_low(status) {
            glyph(Icon::BatteryAlert)
        } else {
            glyph(battery_icon(percent))
        };
        let battery = row()
            .gap(SPACE[0])
            .items_center()
            .child(battery)
            .child_opt(figure.then(|| {
                // Room for "100%" from the start, so the pills beside it stay
                // put as the charge crosses 10% and 100%.
                let font = FontSpec::from(TypeStyle::LABEL_L).tabular();
                let widest = text_engine.measure("100%", &font, None).width.ceil();
                row()
                    .min_w(widest)
                    .justify_end()
                    .child(text(format!("{percent}%"), font, fg))
            }));
        // The screen's brightness, over the battery that it costs.
        items.push(if backlight {
            battery.on_scroll(|delta| Some(ShellMessage::ScrollBrightness(delta.dy)))
        } else {
            battery
        });
    }
    // The pill is also the way into Quick Settings, so it never vanishes.
    if items.is_empty() {
        items.push(glyph(Icon::Tune));
    }
    items
}

fn view_status_pill(
    output_name: &str,
    state: &ShellState,
    status: &StatusSummary,
    figure: bool,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let tone = if is_open(state, output_name, PanelKind::QuickSettings) {
        PillStatus::Open
    } else {
        pill_status_for(status)
    };
    let pill = status_pill(
        NodeKey::named(&format!("bar-status-{output_name}")),
        tone,
        theme,
        ctx.anim,
        Some(ClickHandler::new(|| ShellMessage::StatusPillClicked)),
        status_items(
            status,
            status_fg(tone, theme),
            figure,
            state.system.brightness.is_some(),
            ctx.text,
        ),
    )
    .on_scroll(|delta| Some(ShellMessage::ScrollVolume(delta.dy)))
    .on_middle_click(|| ShellMessage::ToggleMute);
    anchors(pill, PanelKind::QuickSettings, output_name)
}

/// Which application has the microphone open.
/// Shown while anything captures the screen, with a way to end it where niri
/// has one.
fn view_cast_chip(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    if state.casts.is_empty() {
        return None;
    }
    let theme = &state.theme;
    let ink = status_fg(PillStatus::Urgent, theme);
    let stop = state.casts.iter().any(|c| c.stoppable).then(|| {
        let side = metric::bar::ITEM - 2.0 * metric::bar::PAD;
        box_()
            .id(NodeKey::named(&format!("bar-cast-stop-{output_name}")))
            .size(side, side)
            .items_center()
            .justify_center()
            .pill(side)
            .bg(ink.with_alpha(STATE_LAYER.press))
            .hover_bg(ink.with_alpha(STATE_LAYER.press + STATE_LAYER.hover))
            .on_click(|| ShellMessage::StopSharing)
            .child(icon(Icon::Stop, IconStyle::Filled, SIZE.icon_s, ink))
    });
    let stoppable = stop.is_some();
    let chip = status_pill(
        NodeKey::named(&format!("bar-cast-{output_name}")),
        PillStatus::Urgent,
        theme,
        ctx.anim,
        None,
        [
            icon(Icon::Videocam, IconStyle::Filled, SIZE.icon_s, ink),
            text("Screen shared", TypeStyle::LABEL_L, ink),
        ]
        .into_iter()
        .chain(stop),
    );
    // The stop button sits as far from the end as from the top and bottom.
    Some(if stoppable {
        chip.p(Edges::new(
            0.0,
            metric::bar::PAD,
            0.0,
            metric::bar::STATUS_PAD,
        ))
    } else {
        chip
    })
}

/// The camera streaming, or the location being read, as GNOME's privacy
/// indicators show them: one pill, named when there is one.
fn view_privacy_chip(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    let system = &state.system;
    let watching: Vec<(Icon, &str)> = [
        (system.camera_in_use, Icon::PhotoCamera, "Camera"),
        (system.location_in_use, Icon::NearMe, "Location"),
    ]
    .into_iter()
    .filter(|(on, ..)| *on)
    .map(|(_, glyph, name)| (glyph, name))
    .collect();
    if watching.is_empty() {
        return None;
    }
    let theme = &state.theme;
    let ink = status_fg(PillStatus::Attention, theme);
    let glyphs = watching
        .iter()
        .map(|(glyph, _)| icon(*glyph, IconStyle::Filled, SIZE.icon_s, ink));
    let name = match watching.as_slice() {
        [(_, name)] => Some(text((*name).to_owned(), TypeStyle::LABEL_L, ink)),
        _ => None,
    };
    Some(status_pill(
        NodeKey::named(&format!("bar-privacy-{output_name}")),
        PillStatus::Attention,
        theme,
        ctx.anim,
        None,
        glyphs.chain(name),
    ))
}

fn view_mic_chip(
    output_name: &str,
    status: &StatusSummary,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    let (app, muted) = status.mic.as_ref()?;
    let ink = status_fg(PillStatus::Attention, theme);
    let glyph = if *muted { Icon::MicOff } else { Icon::Mic };
    Some(status_pill(
        NodeKey::named(&format!("bar-mic-{output_name}")),
        PillStatus::Attention,
        theme,
        ctx.anim,
        None,
        [
            icon(glyph, IconStyle::Filled, SIZE.icon_s, ink),
            // The app's name is for recognising it; a long one ends early
            // rather than pushing the readings off the bar.
            text(app.clone(), TypeStyle::LABEL_L, ink)
                .min_w(0.0)
                .max_w(metric::bar::CHIP_TEXT_MAX)
                .truncate(),
        ],
    ))
}

/// The background apps button, only while there are some.
/// The machine's readings the bar was asked to show, each with its glyph,
/// tinted once it passes a limit. A click opens their graphs under it.
/// The machine's readings, each its own pill (dux-shell's system monitor
/// widget): a glyph that warns past its limit, and figures that keep their
/// width. Each opens the shared popout on itself.
fn view_stats_pills(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Vec<Element<ShellMessage>> {
    use crate::monitor::{self, Arrow, Level};
    let theme = &state.theme;
    let open = is_open(state, output_name, PanelKind::Stats);
    let font = FontSpec::from(TypeStyle::LABEL_L).tabular();
    let readings = monitor::bar_readings(state.prefs.bar_stats, state.system.stats.as_deref());
    readings
        .into_iter()
        .map(|(device, figures)| {
            let chosen = open && state.stats_view().is_some_and(|v| v.device == device);
            let tone = if chosen {
                PillStatus::Open
            } else {
                PillStatus::Neutral
            };
            let fg = status_fg(tone, theme);
            let items = figures.into_iter().enumerate().map(|(i, f)| {
                let glyph_color = if chosen {
                    fg
                } else {
                    match (f.level, f.arrow) {
                        (Level::Danger, _) => Rgba::from_color(theme.scheme.error),
                        (Level::Warn, _) => Rgba::from_color(theme.scheme.tertiary),
                        (_, Some(Arrow::Down)) => Rgba::from_color(theme.scheme.primary),
                        (_, Some(Arrow::Up)) => Rgba::from_color(theme.scheme.tertiary),
                        _ if i == 0 => fg,
                        _ => Rgba::from_color(theme.scheme.on_surface_variant),
                    }
                };
                let size = if i == 0 && f.arrow.is_none() {
                    SIZE.icon_m
                } else {
                    SIZE.icon_s
                };
                let widest = ctx.text.measure(f.widest, &font, None).width.ceil();
                row()
                    .gap(SPACE[0])
                    .items_center()
                    .child(icon(f.glyph, IconStyle::Filled, size, glyph_color))
                    .child(
                        row()
                            .min_w(widest)
                            .justify_end()
                            .child(text(f.text, font.clone(), fg)),
                    )
            });
            let pill = status_pill(
                NodeKey::named(&format!("bar-stats-{output_name}-{device:?}")),
                tone,
                theme,
                ctx.anim,
                Some(ClickHandler::new(move || {
                    ShellMessage::StatsClicked(device)
                })),
                items,
            );
            anchors(pill, PanelKind::Stats, output_name)
        })
        .collect()
}

fn view_tray_button(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    if state.system.tray.is_empty() {
        return None;
    }
    let open = is_open(state, output_name, PanelKind::Tray);
    let button = icon_button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(&format!("bar-tray-{output_name}")),
            icon: Icon::MoreHoriz,
            toggled: false,
            tone: if open {
                ButtonTone::Tonal
            } else {
                ButtonTone::Veil
            },
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(ClickHandler::new(|| ShellMessage::TrayClicked)),
        },
    );
    Some(anchors(button, PanelKind::Tray, output_name))
}

/// Which keyboard layout is in use, while there is more than one.
fn view_layout_button(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    if state.layouts.len() < 2 {
        return None;
    }
    let name = state.layouts.get(state.layout)?;
    Some(button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(&format!("bar-layout-{output_name}")),
            label: Rules::system().short(name),
            tone: ButtonTone::Text,
            size: ButtonSize::S,
            on_click: Some(ClickHandler::new(|| ShellMessage::NextLayout)),
            ..Button::default()
        },
    ))
}

fn view_notification_bell(
    output_name: &str,
    state: &ShellState,
    status: &StatusSummary,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let quiet = status.do_not_disturb;
    let open = is_open(state, output_name, PanelKind::Notifications);
    let bell = icon_button(
        theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(&format!("bar-bell-{output_name}")),
            icon: if quiet {
                Icon::NotificationsOff
            } else {
                Icon::Notifications
            },
            toggled: false,
            tone: if open {
                ButtonTone::Tonal
            } else {
                ButtonTone::Veil
            },
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(ClickHandler::new(|| ShellMessage::NotificationBellClicked)),
        },
    );
    let bell = anchors(bell, PanelKind::Notifications, output_name);
    if status.unread_notifications > 0 && !quiet {
        let ring = theme.material_fill(Material::Glass);
        badged(bell, Badge::Dot(ring), theme)
    } else {
        bell
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything `over` gives up, in turn.
    fn giving_up(over: Side) -> Vec<Fit> {
        let layout = BarLayout::default();
        std::iter::successors(Some(Fit::FULL), |fit| fit.smaller(over, &layout))
            .skip(1)
            .collect()
    }

    #[test]
    fn a_crowded_left_keeps_the_right_whole() {
        let steps = giving_up(Side::Left);
        let last = steps.last().expect("gives something up");
        assert!(last.figure && last.weather, "the right keeps its own");
        assert!(!last.date, "the clock is on both sides");
        assert_eq!(last.title, 0.0);
        assert_eq!(last.media, PillDetail::Compact);
        // The title goes before the player, and the player before the date.
        assert!(steps[0].title < metric::bar::TITLE_MAX && steps[0].media == PillDetail::Full);
        let player = steps.iter().position(|f| f.media != PillDetail::Full);
        let date = steps.iter().position(|f| !f.date);
        assert!(player < date);
    }

    #[test]
    fn a_crowded_right_keeps_the_title_and_player() {
        let last = *giving_up(Side::Right).last().expect("gives something up");
        assert_eq!(last.title, metric::bar::TITLE_MAX);
        assert_eq!(last.media, PillDetail::Full);
        assert!(!last.date && !last.figure && !last.weather);
    }
}
