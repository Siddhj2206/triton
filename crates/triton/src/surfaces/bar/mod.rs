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

mod fit;
mod title;
mod widgets;
use fit::*;
use title::*;
use widgets::*;
pub(crate) use widgets::{battery_icon, centre_shows, volume_icon};
