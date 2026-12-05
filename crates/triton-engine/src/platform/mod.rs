//! Wayland + SCTK 0.21 + calloop + EGL multi-surface layer-shell host.
//!
//! Shell applications implement [`ShellApp`] in 100% safe Rust and pass it to
//! [`run`]. This module manages:
//! - Multiple independent `LayerSurface`s (`Layer::Top`, `Layer::Overlay`, `Layer::Background`)
//! - Dynamic content-driven surface sizing (measuring the element tree before committing)
//!   with safe shadow-margin padding so islands and floating panels never clip!
//! - Fractional scaling (`wp_fractional_scale_v1` + `wp_viewport`)
//! - Shaped compositor blur (`ext-background-effect-v1` + `rounded_rect_bands`)
//! - Shaped Wayland input regions (`wl_surface.set_input_region`)
//! - Vsync-paced `wl_surface.frame` rendering with zero idle CPU when animations settle
//! - Optional scheduled timers for caret blinking, demo scripting, or clock ticks.
//!
//! This file holds `run`, the [`Runtime`] state and the app's commands;
//! `surfaces` the surface lifecycle, `present` drawing a frame, `lock` the
//! session lock, `keys` key naming, and `handlers` the protocol events.

mod app;
pub(crate) mod egl;
mod handlers;
mod keys;
mod lock;
pub(crate) mod memory;
pub(crate) mod outputs;
mod present;
mod region;
mod surfaces;
pub(crate) mod wl_egl;

use keys::to_modifiers;
use lock::LockPhase;
use present::{FrameIntervals, queue_frame, redraw};
use surfaces::{Role, rebuffer_host};

pub use app::{
    AppCommand, EventReceiver, EventSender, OutputInfo, SessionLockEvent, ShellApp, SurfaceKind,
    SurfaceMargin, SurfaceMetrics, SurfaceSize, SurfaceSpec, ViewContext, WindowSpec,
    event_channel,
};
pub use outputs::Placement;

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use smithay_client_toolkit::background_effect::BackgroundEffectState;
use smithay_client_toolkit::compositor::{
    CompositorState, FrameCallbackData, Region,
};
use smithay_client_toolkit::activation::{ActivationState, RequestData};
use smithay_client_toolkit::globals::GlobalData;
use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::reexports::calloop::channel as calloop_channel;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{
    EventLoop, LoopHandle, LoopSignal, RegistrationToken,
};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface,
};
use smithay_client_toolkit::reexports::client::{Connection, Proxy as _, QueueHandle};
use smithay_client_toolkit::reexports::protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1;
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use smithay_client_toolkit::reexports::protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::{
    wp_viewport, wp_viewporter,
};
use smithay_client_toolkit::registry::RegistryState;
use smithay_client_toolkit::seat::keyboard::{
    Keysym, Modifiers as XkbModifiers,
};
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockState, SessionLockSurface,
};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    KeyboardInteractivity, LayerShell, LayerSurface,
};
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{
    Window, WindowDecorations,
};
use region::rounded_rect_bands;
use xkbcommon::xkb;

use crate::anim::Animator;
use crate::damage::{DamageRect, DamageTracker};
use crate::error::EngineError;
use crate::gpu::{DrawList, Gpu};
use crate::image::ImageStore;
use crate::platform::egl::{Egl, EglSurface};
use crate::platform::wl_egl::{EglWindow, WlEgl};
use crate::text::TextEngine;
use crate::timer::TimerScheduler;
use crate::ui::{
    BlurRect, BuiltFrame, InputEvent, InteractionState, Key, LayoutTree, Modifiers, measure_tree,
};

/// Re-exported layer-shell enums for safe consumer use without importing SCTK directly.
pub use smithay_client_toolkit::shell::wlr_layer::{
    Anchor as SurfaceAnchor, KeyboardInteractivity as SurfaceKeyboard, Layer as SurfaceLayer,
};

/// Run a [`ShellApp`] on the Wayland + calloop + EGL/GLES3 runtime.
pub fn run<A: ShellApp>(app: A) -> Result<(), EngineError> {
    run_inner(
        app,
        None::<(
            EventReceiver<()>,
            fn(&mut A, (), Instant) -> Vec<AppCommand<A::SurfaceId, A::Timer>>,
        )>,
    )
}

/// Run a [`ShellApp`] on the Wayland + calloop + EGL/GLES3 runtime with a
/// `calloop`-backed [`EventReceiver`] delivering typed events from background threads.
pub fn run_with_events<A, E, F>(
    app: A,
    events: EventReceiver<E>,
    on_event: F,
) -> Result<(), EngineError>
where
    A: ShellApp,
    E: Send + 'static,
    F: FnMut(&mut A, E, Instant) -> Vec<AppCommand<A::SurfaceId, A::Timer>> + 'static,
{
    run_inner(app, Some((events, on_event)))
}

fn run_inner<A, E, F>(
    app: A,
    external_events: Option<(EventReceiver<E>, F)>,
) -> Result<(), EngineError>
where
    A: ShellApp,
    E: Send + 'static,
    F: FnMut(&mut A, E, Instant) -> Vec<AppCommand<A::SurfaceId, A::Timer>> + 'static,
{
    let conn = Connection::connect_to_env()
        .map_err(|e| EngineError::Wayland(format!("connect_to_env: {e}")))?;
    let (globals, mut event_queue) = registry_queue_init::<Runtime<A>>(&conn)
        .map_err(|e| EngineError::Wayland(format!("registry_queue_init: {e}")))?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<'_, Runtime<A>> = EventLoop::try_new()
        .map_err(|e| EngineError::EventLoop(format!("EventLoop::try_new: {e}")))?;
    let loop_handle = event_loop.handle();

    let mut runtime = Runtime::new(
        app,
        &conn,
        &globals,
        &qh,
        loop_handle.clone(),
        event_loop.get_signal(),
    )?;

    // Roundtrip to populate initial wl_output / xdg_output metadata before
    // announcing outputs and syncing initial surfaces.
    let _ = event_queue.roundtrip(&mut runtime);
    let _ = event_queue.roundtrip(&mut runtime);

    WaylandSource::new(conn.clone(), event_queue)
        .insert(loop_handle.clone())
        .map_err(|e| EngineError::EventLoop(format!("insert WaylandSource: {e}")))?;

    if let Some((events, mut on_event)) = external_events {
        let qh_ev = qh.clone();
        loop_handle
            .insert_source(events.rx, move |event, (), rt: &mut Runtime<A>| {
                if let calloop_channel::Event::Msg(ev) = event {
                    let cmds = on_event(&mut rt.app, ev, Instant::now());
                    rt.flush_app_commands(cmds, &qh_ev, "external event");
                }
            })
            .map_err(|e| EngineError::EventLoop(format!("insert EventReceiver: {e}")))?;
    }

    runtime.started = true;
    runtime.notify_outputs(&qh, true, None);

    let start_cmds = runtime.app.on_start(Instant::now());
    runtime.sync_app_images();
    runtime.sync_surfaces(&qh)?;
    runtime.apply_commands(start_cmds, &qh);

    event_loop
        .run(None, &mut runtime, |_| {})
        .map_err(|e| EngineError::EventLoop(format!("event_loop.run: {e}")))?;

    let metrics = runtime.collect_metrics();
    runtime.app.on_exit(&metrics);
    runtime.destroy_all_surfaces();
    // `Quit` stops the loop mid-dispatch: what was asked for last, an unlock
    // above all, must still reach the compositor.
    if let Err(err) = conn.roundtrip() {
        tracing::warn!(%err, "could not flush on exit");
    }
    runtime.fatal.take().map_or(Ok(()), Err)
}

// ── Internal multi-surface Wayland/EGL runtime ──────────────────────────────

struct SurfaceHost<A: ShellApp> {
    spec: SurfaceSpec,
    role: Role,
    window: EglWindow,
    egl_surface: EglSurface,
    viewport: Option<wp_viewport::WpViewport>,
    fractional: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    effect: Option<ExtBackgroundEffectSurfaceV1>,
    logical: (u32, u32),
    buffer: (u32, u32),
    scale: f32,
    configured: bool,
    frame_pending: bool,
    needs_redraw: bool,
    interaction: InteractionState,
    layout: LayoutTree,
    animator: Animator,
    built: BuiltFrame<A::Message>,
    last_blur: Vec<BlurRect>,
    /// Input region last sent; `None` forces the next frame to send it.
    last_input: Option<Vec<BlurRect>>,
    /// Intervals between the latest animation frames.
    intervals: FrameIntervals,
    last_frame: Option<Instant>,
    frames: u64,
    /// Buffer-age damage history for partial-damage swaps.
    damage: DamageTracker,
    /// Previous frame's draw list for `DrawList::diff_bounds` content diffs.
    prev_draw_list: DrawList,
    /// `TextEngine::atlas_reuse_gen()` at the time `prev_draw_list` was presented.
    last_atlas_reuse_gen: u64,
    /// A configure changed nothing the buffer shows, so the next frame
    /// commits even if it has nothing new to swap: the compositor waits on a
    /// commit after each configure it sends.
    commit_owed: bool,
    /// When the app dropped this lingering surface from `surfaces()`.
    retiring: Option<Instant>,
}

impl<A: ShellApp> SurfaceHost<A> {
    fn wl_surface(&self) -> &wl_surface::WlSurface {
        self.role.wl_surface()
    }
}

/// A proxy sends nothing when dropped: the objects added to the surface are
/// destroyed here, before the role takes the `wl_surface` with it, or each
/// surface opened and closed would leave them alive in the compositor.
impl<A: ShellApp> Drop for SurfaceHost<A> {
    fn drop(&mut self) {
        if let Some(effect) = self.effect.take() {
            effect.destroy();
        }
        if let Some(viewport) = self.viewport.take() {
            viewport.destroy();
        }
        if let Some(fractional) = self.fractional.take() {
            fractional.destroy();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SurfaceTag<Id>(Id);

struct Runtime<A: ShellApp> {
    app: A,
    registry_state: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    xdg_shell: Option<XdgShell>,
    lock_state: SessionLockState,
    lock: LockPhase,
    effect_state: BackgroundEffectState,
    fs_manager: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    inhibit_manager: Option<ZwpKeyboardShortcutsInhibitManagerV1>,
    /// Typing through an input method (`text-input-v3`), where the
    /// compositor offers it.
    text_input_manager: Option<smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3>,
    text_input: Option<smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_v3::ZwpTextInputV3>,
    /// Text the input method committed, applied at its `done`.
    ime_commit: Option<String>,
    /// The text-input object has entered one of our surfaces.
    ime_entered: bool,
    /// The caret last sent to the input method (surface px), `Some` while
    /// the object is enabled: only while a text field has focus.
    ime_caret: Option<[i32; 4]>,
    seat: Option<wl_seat::WlSeat>,
    qh: QueueHandle<Runtime<A>>,
    activation: Option<ActivationState>,
    /// The serial of the latest click or key press, and where it was.
    last_input: Option<(u32, wl_surface::WlSurface)>,
    /// The surface recording a shortcut, and what holds the compositor off.
    recording: Option<(A::SurfaceId, Option<ZwpKeyboardShortcutsInhibitorV1>)>,
    /// To name a key by its unshifted symbol while recording.
    keymap: Option<xkb::Keymap>,
    layout: u32,
    viewporter: Option<wp_viewporter::WpViewporter>,

    egl: Egl,
    wl_egl: WlEgl,
    gpu: Option<Gpu>,
    text: TextEngine,
    images: ImageStore,
    draw_list: DrawList,

    hosts: HashMap<A::SurfaceId, SurfaceHost<A>>,
    output_scales: HashMap<String, f32>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard_surface: Option<A::SurfaceId>,
    /// The keyboard just entered a surface and `on_modifiers` waits for the
    /// `wl_keyboard.modifiers` that follows `enter` with what is held now.
    report_modifiers_on_enter: bool,
    modifiers: XkbModifiers,
    loop_handle: LoopHandle<'static, Runtime<A>>,
    signal: LoopSignal,
    /// Central deadline scheduler for `AppCommand::ScheduleTimer` tags.
    timers: TimerScheduler<A::Timer>,
    /// The single armed calloop timer (earliest deadline), if any.
    timer_token: Option<RegistrationToken>,
    /// The timer that reaps lingering surfaces, and when it fires.
    linger_timer: Option<(Instant, RegistrationToken)>,
    /// Global reduced-motion flag forwarded to every surface's `Animator`.
    reduce_motion: bool,
    /// True once initial startup roundtrips complete and `on_outputs_changed` can fire.
    started: bool,
    /// Last output inventory delivered to `app.on_outputs_changed`.
    last_outputs: outputs::Outputs,
    /// Surfaces waiting for the output they name, logged once each until
    /// the outputs next change.
    unplaced: HashSet<A::SurfaceId>,
    /// Why the loop stopped, when it cannot go on (the GPU was lost).
    fatal: Option<EngineError>,
}

/// Fields drop in declaration order, so `egl` and `wl_egl` (the loaded
/// libraries) would go before `hosts` and `gpu`, which call into them. This
/// tears the surfaces and GL objects down first, while the libraries are
/// still loaded.
impl<A: ShellApp> Drop for Runtime<A> {
    fn drop(&mut self) {
        self.destroy_all_surfaces();
        let _ = self.egl.make_current(None);
        drop(self.gpu.take());
    }
}

impl<A: ShellApp> Runtime<A> {
    fn new(
        app: A,
        conn: &Connection,
        globals: &wayland_client::globals::GlobalList,
        qh: &QueueHandle<Runtime<A>>,
        loop_handle: LoopHandle<'static, Runtime<A>>,
        signal: LoopSignal,
    ) -> Result<Self, EngineError> {
        let compositor = CompositorState::bind(globals, qh)
            .map_err(|e| EngineError::Wayland(format!("wl_compositor: {e}")))?;
        let layer_shell = LayerShell::bind(globals, qh)
            .map_err(|e| EngineError::Wayland(format!("zwlr_layer_shell_v1: {e}")))?;
        let effect_state = BackgroundEffectState::new(globals, qh);
        let xdg_shell = XdgShell::bind(globals, qh)
            .inspect_err(|e| tracing::info!(%e, "xdg_wm_base unavailable; windows disabled"))
            .ok();
        let lock_state = SessionLockState::new(globals, qh);
        let fs_manager = globals
            .bind::<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, _, _>(
                qh,
                1..=1,
                GlobalData,
            )
            .ok();
        let inhibit_manager = globals
            .bind::<ZwpKeyboardShortcutsInhibitManagerV1, _, _>(qh, 1..=1, GlobalData)
            .ok();
        let text_input_manager = globals
            .bind::<smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3, _, _>(
                qh,
                1..=1,
                GlobalData,
            )
            .ok();
        let viewporter = globals
            .bind::<wp_viewporter::WpViewporter, _, _>(qh, 1..=1, GlobalData)
            .ok();

        tracing::info!(
            fractional_scale = fs_manager.is_some(),
            viewporter = viewporter.is_some(),
            bg_effect = effect_state.ext_background_effect_manager_v1().is_ok(),
            "bound Wayland globals"
        );

        let egl = Egl::from_connection(conn)?;
        let wl_egl = WlEgl::load()?;
        let mut text = TextEngine::embedded_only();
        spawn_font_scan(&loop_handle, &mut text);

        Ok(Self {
            app,
            qh: qh.clone(),
            registry_state: RegistryState::new(globals),
            output_state: OutputState::new(globals, qh),
            seat_state: SeatState::new(globals, qh),
            compositor,
            layer_shell,
            xdg_shell,
            lock_state,
            lock: LockPhase::Unlocked,
            effect_state,
            fs_manager,
            inhibit_manager,
            text_input_manager,
            text_input: None,
            ime_commit: None,
            ime_entered: false,
            ime_caret: None,
            seat: None,
            activation: ActivationState::bind(globals, qh)
                .inspect_err(|e| tracing::info!(%e, "xdg_activation_v1 unavailable"))
                .ok(),
            last_input: None,
            recording: None,
            keymap: None,
            layout: 0,
            viewporter,
            egl,
            wl_egl,
            gpu: None,
            text,
            images: ImageStore::new(),
            draw_list: DrawList::default(),
            hosts: HashMap::new(),
            output_scales: HashMap::new(),
            keyboard: None,
            pointer: None,
            keyboard_surface: None,
            report_modifiers_on_enter: false,
            modifiers: XkbModifiers::default(),
            loop_handle,
            signal,
            timers: TimerScheduler::new(),
            timer_token: None,
            linger_timer: None,
            reduce_motion: false,
            started: false,
            last_outputs: outputs::Outputs::default(),
            unplaced: HashSet::new(),
            fatal: None,
        })
    }

    fn record_shortcut(&mut self, id: Option<A::SurfaceId>, qh: &QueueHandle<Self>) {
        if let Some((_, Some(inhibitor))) = self.recording.take() {
            inhibitor.destroy();
        }
        let Some(id) = id else {
            return;
        };
        let inhibitor = match (&self.inhibit_manager, &self.seat, self.hosts.get(&id)) {
            (Some(manager), Some(seat), Some(host)) => {
                Some(manager.inhibit_shortcuts(host.wl_surface(), seat, qh, GlobalData))
            }
            _ => None,
        };
        self.recording = Some((id, inhibitor));
    }

    fn apply_commands(
        &mut self,
        cmds: Vec<AppCommand<A::SurfaceId, A::Timer>>,
        qh: &QueueHandle<Self>,
    ) {
        for cmd in cmds {
            match cmd {
                AppCommand::Redraw(id) => {
                    if let Some(host) = self.hosts.get_mut(&id) {
                        redraw(host, qh);
                    }
                }
                AppCommand::RedrawAll => {
                    for host in self.hosts.values_mut() {
                        redraw(host, qh);
                    }
                }
                AppCommand::Focus(id, key) => {
                    if let Some(host) = self.hosts.get_mut(&id) {
                        host.interaction.focused = Some(key);
                        redraw(host, qh);
                    }
                }
                AppCommand::ScrollIntoView(id, key) => {
                    if let Some(host) = self.hosts.get_mut(&id) {
                        host.interaction.request_scroll_into_view(key);
                        redraw(host, qh);
                    }
                }
                AppCommand::ScrollIntoViewAligned(id, key, align) => {
                    if let Some(host) = self.hosts.get_mut(&id) {
                        host.interaction
                            .request_scroll_into_view_aligned(key, align);
                        redraw(host, qh);
                    }
                }
                AppCommand::ScheduleTimer { tag, delay } => {
                    self.timers.schedule(tag, delay, Instant::now());
                    self.rearm_timer(qh);
                }
                AppCommand::CancelTimer(tag) => {
                    self.timers.cancel(tag);
                    self.rearm_timer(qh);
                }
                AppCommand::PauseTimer(tag) => {
                    self.timers.pause(tag, Instant::now());
                    self.rearm_timer(qh);
                }
                AppCommand::ResumeTimer(tag) => {
                    self.timers.resume(tag, Instant::now());
                    self.rearm_timer(qh);
                }
                AppCommand::RecordShortcut(id) => self.record_shortcut(id, qh),
                AppCommand::RequestActivation(request) => self.request_activation(request, qh),
                AppCommand::SetReduceMotion(enabled) => {
                    if self.reduce_motion != enabled {
                        self.reduce_motion = enabled;
                        for host in self.hosts.values_mut() {
                            redraw(host, qh);
                        }
                    }
                }
                AppCommand::Quit => {
                    self.signal.stop();
                }
            }
        }
    }

    /// Flush app state changes after a callback: stage image updates, reconcile
    /// surfaces, and execute returned [`AppCommand`]s.
    fn request_activation(&mut self, request: u64, qh: &QueueHandle<Self>) {
        if let (Some(activation), Some(seat), Some((serial, surface))) =
            (&self.activation, &self.seat, &self.last_input)
        {
            activation.request_token(
                qh,
                RequestData {
                    app_id: None,
                    seat_and_serial: Some((seat.clone(), *serial)),
                    surface: surface.is_alive().then(|| surface.clone()),
                    udata: request,
                },
            );
            return;
        }
        // Answered from the loop: the app is still returning its commands.
        let qh = qh.clone();
        self.loop_handle.insert_idle(move |runtime| {
            runtime.deliver_token(request, None, &qh);
        });
    }

    fn deliver_token(&mut self, request: u64, token: Option<String>, qh: &QueueHandle<Self>) {
        let cmds = self.app.on_activation_token(request, token, Instant::now());
        self.flush_app_commands(cmds, qh, "activation token");
    }

    fn flush_app_commands(
        &mut self,
        cmds: Vec<AppCommand<A::SurfaceId, A::Timer>>,
        qh: &QueueHandle<Self>,
        context: &'static str,
    ) {
        self.sync_app_images();
        if let Err(e) = self.sync_surfaces(qh) {
            tracing::error!(%e, context, "sync_surfaces failed");
        }
        self.apply_commands(cmds, qh);
    }

    /// Stage any app image inserts/updates/removals. A surface that draws
    /// a changed image damages just where it is drawn: image batches carry
    /// [`ImageStore::revision`], so `DrawList::diff_bounds` sees new pixels
    /// under the same id (live screencopy frames).
    fn sync_app_images(&mut self) {
        self.app.sync_images(&mut self.images);
        self.drain_removed_images();
    }

    /// Delete the textures of removed images now (make current, delete, no
    /// render or swap): a surface that does not repaint would otherwise
    /// hold them in VRAM until it does.
    fn drain_removed_images(&mut self) {
        if !self.images.has_pending_removals() {
            return;
        }
        let Some(gpu) = &mut self.gpu else {
            return;
        };
        let Some(surface) = self.hosts.values().map(|h| h.egl_surface).next() else {
            return;
        };
        match self.egl.make_current(Some(surface)) {
            Ok(()) => gpu.drain_removed_images(&mut self.images),
            Err(e) => {
                tracing::warn!(%e, "eglMakeCurrent failed; image textures freed later");
                self.stop_if_lost(e);
            }
        }
    }

    /// The system fonts are in: shape with them, and lay out and draw every
    /// surface again. A surface whose pixels come out the same skips EGL.
    fn install_font_system(&mut self, font_system: cosmic_text::FontSystem) {
        self.text.install_font_system(font_system);
        let qh = self.qh.clone();
        for host in self.hosts.values_mut() {
            host.layout.invalidate();
            redraw(host, &qh);
        }
    }

    /// Re-arm the single calloop timer for the scheduler's earliest deadline.
    /// Called after every timer mutation and after each dispatch so refreshed,
    /// cancelled, paused, and newly-expired timers always re-align the OS timer.
    fn rearm_timer(&mut self, qh: &QueueHandle<Self>) {
        if let Some(tok) = self.timer_token.take() {
            self.loop_handle.remove(tok);
        }
        let Some(deadline) = self.timers.next_deadline() else {
            return;
        };
        let delay = deadline.saturating_duration_since(Instant::now());
        let qh_clone = qh.clone();
        let source = Timer::from_duration(delay);
        match self
            .loop_handle
            .insert_source(source, move |_, (), rt: &mut Runtime<A>| {
                rt.timer_token = None;
                let now = Instant::now();
                let expired = rt.timers.poll_expired(now);
                let mut cmds = Vec::new();
                for tag in expired {
                    cmds.extend(rt.app.on_timer(tag, now));
                }
                rt.flush_app_commands(cmds, &qh_clone, "timer");
                if rt.timer_token.is_none() {
                    rt.rearm_timer(&qh_clone);
                }
                TimeoutAction::Drop
            }) {
            Ok(tok) => self.timer_token = Some(tok),
            Err(e) => tracing::error!(?e, "insert timer source failed"),
        }
    }

    fn dispatch_ui_event_deferred(
        &mut self,
        id: A::SurfaceId,
        event: &InputEvent,
        qh: &QueueHandle<Self>,
    ) -> bool {
        let now = Instant::now();
        let (msgs, dirty) = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return false;
            };
            host.built.dispatch_event(event, &mut host.interaction)
        };

        // Most events (pointer motion above all) send the app nothing; only
        // an update can have staged images, surfaces or commands.
        if !msgs.is_empty() {
            let mut all_cmds = Vec::new();
            for msg in msgs {
                all_cmds.extend(self.app.update(id, msg, now));
            }
            self.flush_app_commands(all_cmds, qh, "input");
        }

        if let Some(host) = self.hosts.get_mut(&id)
            && (dirty || host.animator.is_animating() || self.app.is_animating(id, now))
        {
            host.needs_redraw = true;
            return true;
        }
        false
    }

    fn dispatch_ui_event(&mut self, id: A::SurfaceId, event: &InputEvent, qh: &QueueHandle<Self>) {
        if self.dispatch_ui_event_deferred(id, event, qh) {
            self.schedule_present(id, qh);
        }
    }
}

/// Scan the system fonts on a `triton-fonts` thread and install them into
/// the runtime's [`TextEngine`] when done, so startup waits only on the
/// embedded fonts. Without a thread, scan here.
fn spawn_font_scan<A: ShellApp>(
    loop_handle: &LoopHandle<'static, Runtime<A>>,
    text: &mut TextEngine,
) {
    let (tx, rx) = calloop_channel::channel();
    let inserted = loop_handle.insert_source(rx, |event, (), rt: &mut Runtime<A>| {
        if let calloop_channel::Event::Msg(font_system) = event {
            rt.install_font_system(font_system);
        }
    });
    if let Err(e) = inserted {
        tracing::warn!(%e, "font channel unavailable; scanning system fonts now");
        text.install_font_system(TextEngine::build_full_font_system());
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("triton-fonts".into())
        .spawn(move || {
            let start = Instant::now();
            let font_system = TextEngine::build_full_font_system();
            tracing::debug!(
                faces = font_system.db().len(),
                ms = start.elapsed().as_millis(),
                "system fonts scanned"
            );
            // The loop is gone when the shell quit before the scan ended.
            let _ = tx.send(font_system);
        });
    if let Err(e) = spawned {
        tracing::warn!(%e, "font thread failed to start; scanning system fonts now");
        text.install_font_system(TextEngine::build_full_font_system());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn event_channel_wakes_calloop_event_loop_from_background_thread() {
        let (tx, rx) = event_channel::<&'static str>();
        let mut event_loop: EventLoop<'_, Vec<&'static str>> =
            EventLoop::try_new().expect("create calloop EventLoop");
        let signal = event_loop.get_signal();

        event_loop
            .handle()
            .insert_source(rx.rx, move |event, (), received: &mut Vec<&'static str>| {
                if let calloop_channel::Event::Msg(msg) = event {
                    received.push(msg);
                    if received.len() == 2 {
                        signal.stop();
                    }
                }
            })
            .expect("insert EventReceiver into calloop");

        let sender_thread = std::thread::Builder::new()
            .name("test-calloop-wakeup".into())
            .spawn(move || {
                tx.send("niri-workspace").unwrap();
                tx.send("triton-msg").unwrap();
            })
            .expect("spawn sender thread");

        let mut received = Vec::new();
        event_loop
            .run(Some(Duration::from_secs(2)), &mut received, |_| {})
            .expect("calloop event loop runs");
        sender_thread.join().expect("sender thread joins");

        assert_eq!(received, vec!["niri-workspace", "triton-msg"]);
    }
}
