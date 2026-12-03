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

mod app;
pub(crate) mod egl;
mod handlers;
pub(crate) mod wl_egl;

pub use app::{
    AppCommand, EventReceiver, EventSender, OutputInfo, SessionLockEvent, ShellApp, SurfaceKind,
    SurfaceMargin, SurfaceMetrics, SurfaceSize, SurfaceSpec, ViewContext, WindowSpec,
    event_channel,
};

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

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
use triton_design::shape::rounded_rect_bands;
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

/// Longest a removed surface lingers waiting for its exit (see [`SurfaceSpec::linger`]).
const MAX_LINGER: Duration = Duration::from_secs(3);

/// The shell role object behind a host's `wl_surface`.
enum Role {
    Layer(LayerSurface),
    /// A lock surface and the output it covers.
    Lock(SessionLockSurface, wl_output::WlOutput),
    Window(Window),
}

impl Role {
    fn wl_surface(&self) -> &wl_surface::WlSurface {
        match self {
            Self::Layer(l) => l.wl_surface(),
            Self::Lock(l, _) => l.wl_surface(),
            Self::Window(w) => w.wl_surface(),
        }
    }

    fn layer(&self) -> Option<&LayerSurface> {
        match self {
            Self::Layer(l) => Some(l),
            _ => None,
        }
    }
}

/// Whether the session lock has been requested, granted or neither.
enum LockPhase {
    Unlocked,
    /// `lock` sent; waiting for `locked` or `finished`. Holds the lock
    /// object alive (dropping it destroys the request). Lock surfaces are
    /// created now: the compositor sends `locked` once each output has one.
    Pending(SessionLock),
    Locked(SessionLock),
    /// The lock was refused or ended by the compositor. It is not asked for
    /// again until the app has let go of every lock surface, so an app that
    /// keeps them does not loop lock, refuse, lock.
    Refused,
}

impl LockPhase {
    /// The lock that lock surfaces are created on, once it has been requested.
    fn session_lock(&self) -> Option<&SessionLock> {
        match self {
            Self::Unlocked | Self::Refused => None,
            Self::Pending(lock) | Self::Locked(lock) => Some(lock),
        }
    }
}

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
    last_outputs: Vec<OutputInfo>,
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
        let text = TextEngine::new();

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
            last_outputs: Vec::new(),
            unplaced: HashSet::new(),
            fatal: None,
        })
    }

    /// The outputs there are, leaving out `gone`: SCTK reports a destroyed
    /// output before it drops it from its list.
    fn collect_outputs(&self, gone: Option<&wl_output::WlOutput>) -> Vec<OutputInfo> {
        let mut out: Vec<OutputInfo> = self
            .output_state
            .outputs()
            .filter(|wl_out| Some(wl_out) != gone)
            .filter_map(|wl_out| {
                let info = self.output_state.info(&wl_out)?;
                let scale_factor = info.scale_factor.max(1);
                let name = output_name(&info);
                let logical_size = info
                    .logical_size
                    .and_then(|(w, h)| {
                        (w > 0 && h > 0).then_some((
                            u32::try_from(w).unwrap_or(1),
                            u32::try_from(h).unwrap_or(1),
                        ))
                    })
                    .or_else(|| {
                        info.modes.iter().find(|m| m.current).and_then(|m| {
                            let (w, h) = m.dimensions;
                            (w > 0 && h > 0).then_some((
                                u32::try_from(w / scale_factor).unwrap_or(1).max(1),
                                u32::try_from(h / scale_factor).unwrap_or(1).max(1),
                            ))
                        })
                    });
                Some(OutputInfo {
                    name,
                    logical_size,
                    logical_position: info.logical_position,
                    scale_factor,
                })
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// The outputs the app was last told about, with their names. One being
    /// destroyed is left out even while SCTK still lists it.
    fn live_outputs(&self) -> impl Iterator<Item = (String, wl_output::WlOutput)> + '_ {
        self.output_state.outputs().filter_map(|wl_out| {
            let name = output_name(&self.output_state.info(&wl_out)?);
            self.last_outputs
                .iter()
                .any(|o| o.name == name)
                .then_some((name, wl_out))
        })
    }

    fn find_wl_output(&self, name: &str) -> Option<wl_output::WlOutput> {
        self.live_outputs()
            .find(|(n, _)| n == name)
            .map(|(_, wl_out)| wl_out)
    }

    /// Whether a lock surface already covers `output`; the protocol allows
    /// one per output.
    fn has_lock_surface(&self, output: &wl_output::WlOutput) -> bool {
        self.hosts
            .values()
            .any(|h| matches!(&h.role, Role::Lock(_, on) if on == output))
    }

    /// Tell the app the outputs there are now, without `gone` (one being
    /// destroyed), if they changed.
    fn notify_outputs(
        &mut self,
        qh: &QueueHandle<Self>,
        force: bool,
        gone: Option<&wl_output::WlOutput>,
    ) {
        let outputs = self.collect_outputs(gone);
        if !force && outputs == self.last_outputs {
            return;
        }
        self.last_outputs.clone_from(&outputs);
        self.unplaced.clear();
        let cmds = self.app.on_outputs_changed(&outputs, Instant::now());
        self.flush_app_commands(cmds, qh, "output change");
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

    fn destroy_surface(&mut self, id: A::SurfaceId) {
        if self.recording.as_ref().is_some_and(|(r, _)| *r == id)
            && let Some((_, Some(inhibitor))) = self.recording.take()
        {
            inhibitor.destroy();
        }
        if let Some(host) = self.hosts.remove(&id) {
            let _ = self.egl.make_current(None);
            self.egl.destroy_surface(host.egl_surface);
            drop(host);
        }
        if self.keyboard_surface == Some(id) {
            self.keyboard_surface = None;
            self.report_modifiers_on_enter = false;
        }
    }

    /// Destroy `id` and tell the app.
    fn remove_surface(&mut self, id: A::SurfaceId, qh: &QueueHandle<Self>) {
        self.destroy_surface(id);
        let cmds = self.app.on_surface_removed(id, Instant::now());
        self.apply_commands(cmds, qh);
    }

    fn sync_surfaces(&mut self, qh: &QueueHandle<Self>) -> Result<(), EngineError> {
        let desired = self.app.surfaces();
        let desired_ids: Vec<A::SurfaceId> = desired.iter().map(|(id, _)| *id).collect();
        let now = Instant::now();

        // Removed surfaces: linger while their exit plays, else tear down
        // (destroy EGLSurface before EglWindow).
        let gone: Vec<A::SurfaceId> = self
            .hosts
            .keys()
            .copied()
            .filter(|id| !desired_ids.contains(id))
            .collect();
        for id in gone {
            let Some(host) = self.hosts.get_mut(&id) else {
                continue;
            };
            let since = *host.retiring.get_or_insert(now);
            let exiting = host.spec.linger
                && host.configured
                && host.animator.has_mounted_presence()
                && now.saturating_duration_since(since) < MAX_LINGER;
            if exiting {
                if since == now {
                    // First sync after removal: let go of input and redraw so
                    // the view runs its exit.
                    if let Some(layer) = host.role.layer() {
                        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
                    }
                    host.interaction.hovered = None;
                    host.interaction.hovered_keys.clear();
                    host.interaction.pressed = None;
                    host.interaction.dragging = None;
                    host.last_input = None;
                    redraw(host, qh);
                }
                continue;
            }
            self.remove_surface(id, qh);
        }

        // Ask for the lock before creating lock surfaces, so they are made on
        // the pending lock rather than after `locked` (which the compositor
        // only sends once every output has one, or after its own deadline).
        let mut want_lock = desired
            .iter()
            .any(|(_, spec)| spec.kind == SurfaceKind::Lock);
        if want_lock {
            self.sync_lock(true, qh);
        }

        // Create missing surfaces or update changed specs.
        for (id, spec) in desired {
            let needs_recreate = self.hosts.get(&id).is_some_and(|host| {
                host.spec.output != spec.output
                    || host.spec.layer != spec.layer
                    || host.spec.namespace != spec.namespace
                    || std::mem::discriminant(&host.spec.kind) != std::mem::discriminant(&spec.kind)
            });
            if needs_recreate {
                self.destroy_surface(id);
            }
            if let Some(host) = self.hosts.get_mut(&id) {
                let revived = host.retiring.take().is_some();
                if host.spec != spec || revived {
                    match &host.role {
                        Role::Layer(layer) => {
                            layer.set_anchor(spec.anchor);
                            set_margin(layer, spec.margin);
                            layer.set_keyboard_interactivity(spec.keyboard);
                            layer.set_exclusive_zone(spec.exclusive_zone);
                        }
                        Role::Window(window) => {
                            if let SurfaceKind::Window(w) = &spec.kind {
                                window.set_title(w.title.clone());
                                window.set_min_size(w.min_size);
                            }
                        }
                        Role::Lock(..) => {}
                    }
                    if host.spec.shaped_input != spec.shaped_input || revived {
                        host.last_input = None;
                        if !spec.shaped_input {
                            // Back to the default infinite input region.
                            host.wl_surface().set_input_region(None);
                        }
                    }
                    host.spec = spec;
                    host.damage.mark_full();
                    redraw(host, qh);
                }
            } else {
                self.create_surface(id, spec, qh)?;
            }
        }
        // Lock surfaces still on screen (lingering) keep the session locked.
        want_lock |= self
            .hosts
            .values()
            .any(|h| h.spec.kind == SurfaceKind::Lock);
        self.sync_lock(want_lock, qh);
        self.rearm_linger(qh);
        Ok(())
    }

    /// Keep one timer at the end of the oldest linger, so a lingering surface
    /// whose view stopped animating without exiting is still reaped. Revived
    /// or removed surfaces move or cancel it.
    fn rearm_linger(&mut self, qh: &QueueHandle<Self>) {
        let due = self
            .hosts
            .values()
            .filter_map(|h| h.retiring)
            .min()
            .map(|since| since + MAX_LINGER);
        if self.linger_timer.as_ref().map(|(at, _)| *at) == due {
            return;
        }
        if let Some((_, token)) = self.linger_timer.take() {
            self.loop_handle.remove(token);
        }
        let Some(due) = due else {
            return;
        };
        let qh = qh.clone();
        let inserted = self.loop_handle.insert_source(
            Timer::from_deadline(due),
            move |_, (), rt: &mut Runtime<A>| {
                rt.linger_timer = None;
                if let Err(e) = rt.sync_surfaces(&qh) {
                    tracing::error!(%e, "sync_surfaces failed");
                }
                TimeoutAction::Drop
            },
        );
        match inserted {
            Ok(token) => self.linger_timer = Some((due, token)),
            Err(e) => tracing::error!(?e, "insert linger timer failed"),
        }
    }

    /// Request or release the session lock to match whether any lock surface
    /// is wanted.
    fn sync_lock(&mut self, want: bool, qh: &QueueHandle<Self>) {
        match (&self.lock, want) {
            (LockPhase::Unlocked, true) => match self.lock_state.lock(qh) {
                Ok(lock) => {
                    tracing::debug!("session lock requested");
                    self.lock = LockPhase::Pending(lock);
                }
                Err(e) => {
                    tracing::warn!(%e, "ext-session-lock-v1 unavailable; cannot lock");
                    self.lock = LockPhase::Refused;
                    let cmds = self
                        .app
                        .on_session_lock(SessionLockEvent::Denied, Instant::now());
                    self.apply_commands(cmds, qh);
                }
            },
            (LockPhase::Locked(lock), false) => {
                lock.unlock();
                self.lock = LockPhase::Unlocked;
                let cmds = self
                    .app
                    .on_session_lock(SessionLockEvent::Unlocked, Instant::now());
                self.apply_commands(cmds, qh);
            }
            // The app has let go of its lock surfaces: it may ask again.
            (LockPhase::Refused, false) => self.lock = LockPhase::Unlocked,
            // Pending + unwanted: settled in `locked` / `finished`.
            _ => {}
        }
    }

    fn create_surface(
        &mut self,
        id: A::SurfaceId,
        spec: SurfaceSpec,
        qh: &QueueHandle<Self>,
    ) -> Result<(), EngineError> {
        let target_output = match spec.output.as_deref() {
            None => None,
            Some(name) => match self.find_wl_output(name) {
                Some(found) => Some(found),
                None => {
                    // Never another output: a second bar there, or a second
                    // lock surface (a protocol error). It is made when the
                    // output comes.
                    if self.unplaced.insert(id) {
                        tracing::warn!(
                            output = name,
                            ?id,
                            "output not found; surface waits for it"
                        );
                    }
                    return Ok(());
                }
            },
        };
        // A lock surface goes on the lock once it is asked for, one to an
        // output: the one named, or the first that has none.
        let lock_on = if spec.kind == SurfaceKind::Lock {
            let Some(lock) = self.lock.session_lock().cloned() else {
                // No lock requested (or it was refused): nothing to put it on.
                return Ok(());
            };
            let output = match target_output.clone() {
                Some(output) => Some(output).filter(|o| !self.has_lock_surface(o)),
                None => self
                    .live_outputs()
                    .map(|(_, o)| o)
                    .find(|o| !self.has_lock_surface(o)),
            };
            let Some(output) = output else {
                if self.unplaced.insert(id) {
                    tracing::warn!(?id, "no output without a lock surface; it waits");
                }
                return Ok(());
            };
            Some((lock, output))
        } else {
            None
        };
        if matches!(spec.kind, SurfaceKind::Window(_)) && self.xdg_shell.is_none() {
            tracing::warn!(?id, "xdg_wm_base unavailable; window not created");
            return Ok(());
        }
        let initial_logical = self.compute_initial_size(id, &spec);
        let wl = self.compositor.create_surface(qh);
        let role = match &spec.kind {
            SurfaceKind::Layer => {
                let layer = self.layer_shell.create_layer_surface(
                    qh,
                    wl,
                    spec.layer,
                    Some(spec.namespace.clone()),
                    target_output.as_ref(),
                );
                layer.set_anchor(spec.anchor);
                set_margin(&layer, spec.margin);
                layer.set_keyboard_interactivity(spec.keyboard);
                layer.set_exclusive_zone(spec.exclusive_zone);
                match spec.sizing {
                    SurfaceSize::Stretch => {
                        // Anchored edges determine size; 0 tells the compositor to fill.
                        layer.set_size(0, 0);
                    }
                    SurfaceSize::Fixed(w, h) => {
                        layer.set_size(w.max(1), h.max(1));
                    }
                    SurfaceSize::FitContent { .. } => {
                        layer.set_size(initial_logical.0.max(1), initial_logical.1.max(1));
                    }
                    SurfaceSize::StableExtent { width, height } => {
                        // Allocated once: morph animations never resize the EGL buffer.
                        layer.set_size(width.max(1), height.max(1));
                    }
                }
                Role::Layer(layer)
            }
            SurfaceKind::Lock => {
                let (lock, output) = lock_on.expect("checked before the wl_surface was made");
                let surface = lock.create_lock_surface(wl, &output, qh);
                Role::Lock(surface, output)
            }
            SurfaceKind::Window(w) => {
                let xdg = self
                    .xdg_shell
                    .as_ref()
                    .expect("checked before the wl_surface was made");
                let window = xdg.create_window(wl, WindowDecorations::RequestServer, qh);
                window.set_title(w.title.clone());
                window.set_app_id(w.app_id.clone());
                window.set_min_size(w.min_size);
                Role::Window(window)
            }
        };

        let surface = role.wl_surface().clone();
        let window = self
            .wl_egl
            .create_window(&surface, initial_logical.0, initial_logical.1)?;
        let egl_surface = self.egl.create_surface(&window)?;
        let tag = SurfaceTag(id);
        let fractional = self
            .fs_manager
            .as_ref()
            .map(|m| m.get_fractional_scale(&surface, qh, tag));
        let viewport = self
            .viewporter
            .as_ref()
            .map(|v| v.get_viewport(&surface, qh, tag));
        let effect = self.effect_state.get_background_effect(&surface, qh).ok();

        // Initialize the shared GLES3 renderer once the first EGL surface exists.
        if self.gpu.is_none() {
            self.egl.make_current(Some(egl_surface))?;
            self.egl.set_swap_interval(0);
            self.gpu = Some(Gpu::new(self.egl.glow())?);
        }

        // Lock surfaces must not commit before their first configure.
        if !matches!(role, Role::Lock(..)) {
            surface.commit();
        }

        self.hosts.insert(
            id,
            SurfaceHost {
                spec,
                role,
                window,
                egl_surface,
                viewport,
                fractional,
                effect,
                logical: initial_logical,
                buffer: initial_logical,
                scale: 1.0,
                configured: false,
                frame_pending: false,
                needs_redraw: true,
                interaction: InteractionState {
                    caps_lock: self.modifiers.caps_lock,
                    modifiers: to_modifiers(self.modifiers),
                    ..InteractionState::default()
                },
                layout: LayoutTree::new().without_node_records(),
                animator: Animator::new(),
                built: BuiltFrame::default(),
                last_blur: Vec::new(),
                last_input: Some(Vec::new()),
                intervals: FrameIntervals::default(),
                last_frame: None,
                frames: 0,
                damage: {
                    let mut d = DamageTracker::new();
                    d.mark_full();
                    d
                },
                prev_draw_list: DrawList::default(),
                retiring: None,
            },
        );
        Ok(())
    }

    /// Pre-measure content-sized surfaces before initial `layer.commit()` so
    /// the compositor configures the exact final width/height on frame 1 (zero
    /// 1-frame flash or clipping!).
    fn compute_initial_size(&mut self, id: A::SurfaceId, spec: &SurfaceSpec) -> (u32, u32) {
        match &spec.kind {
            SurfaceKind::Layer => {}
            SurfaceKind::Lock => return (640, 480),
            SurfaceKind::Window(_) => {
                return match spec.sizing {
                    SurfaceSize::Fixed(w, h) => (w.max(1), h.max(1)),
                    _ => (960, 640),
                };
            }
        }
        match spec.sizing {
            SurfaceSize::Fixed(w, h)
            | SurfaceSize::StableExtent {
                width: w,
                height: h,
            } => (w.max(1), h.max(1)),
            SurfaceSize::Stretch => (640, 480),
            SurfaceSize::FitContent { max_w, max_h } => {
                let now = Instant::now();
                let interaction = InteractionState::default();
                let mut anim = Animator::new();
                anim.begin_frame(now, self.reduce_motion);
                let mut ctx = ViewContext {
                    now,
                    logical_size: (max_w.unwrap_or(1200), max_h.unwrap_or(800)),
                    scale: 1.0,
                    interaction: &interaction,
                    text: &mut self.text,
                    anim: &mut anim,
                    images: &self.images,
                };
                let tree = self.app.view(id, &mut ctx);
                anim.end_frame();
                let (w, h) = measure_tree(
                    &tree,
                    (max_w.map(|v| v as f32), max_h.map(|v| v as f32)),
                    &mut self.text,
                );
                (w.ceil().max(1.0) as u32, h.ceil().max(1.0) as u32)
            }
        }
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

    /// Stage any app image inserts/updates/removals and invalidate surface
    /// damage when GPU texture data changed (so same-`ImageId` updates like
    /// live screencopy frames are never skipped by `DrawList::diff_bounds`).
    fn sync_app_images(&mut self) {
        self.app.sync_images(&mut self.images);
        if self.images.has_pending_changes() {
            for host in self.hosts.values_mut() {
                host.damage.mark_full();
            }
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

    fn resize_host(&mut self, id: A::SurfaceId, lw: u32, lh: u32) {
        if let Some(host) = self.hosts.get_mut(&id) {
            host.logical = (lw.max(1), lh.max(1));
            host.configured = true;
            host.needs_redraw = true;
            host.damage.mark_full();
            rebuffer_host(host);
        }
    }

    fn rescale_host(&mut self, id: A::SurfaceId, scale_120: u32) {
        let scale = (scale_120 as f32 / 120.0).max(0.5);
        if let Some(host) = self.hosts.get_mut(&id)
            && (host.scale - scale).abs() >= 0.001
        {
            host.scale = scale;
            rebuffer_host(host);
            host.damage.mark_full();
            host.needs_redraw = true;
        }
    }

    fn present(&mut self, id: A::SurfaceId, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        self.text.begin_frame();
        // Let the app stage image inserts/updates/removals before view + paint.
        self.sync_app_images();

        let (logical, scale, sizing, is_layer) = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return;
            };
            host.needs_redraw = false;
            (
                host.logical,
                host.scale,
                host.spec.sizing,
                host.role.layer().is_some(),
            )
        };

        // 1. Build the declarative element tree safely.
        let element = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return;
            };
            host.animator.begin_frame(now, self.reduce_motion);
            let mut ctx = ViewContext {
                now,
                logical_size: logical,
                scale,
                interaction: &host.interaction,
                text: &mut self.text,
                anim: &mut host.animator,
                images: &self.images,
            };
            let el = self.app.view(id, &mut ctx);
            host.animator.end_frame();
            el
        };

        // 2. Determine available layout constraints. Windows and lock
        //    surfaces are compositor-sized.
        let current = (logical.0 as f32, logical.1 as f32);
        let avail = if is_layer {
            sizing.avail(current)
        } else {
            (Some(current.0), Some(current.1))
        };

        // 3. Layout & paint into DrawList (retained layout tree per surface).
        let built = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return;
            };
            let built = host.layout.layout_and_paint(
                element,
                avail,
                scale,
                &host.interaction,
                &mut self.text,
                &self.images,
                &mut self.draw_list,
            );
            built.commit_scroll(&mut host.interaction);
            // Glyphs left out for a full atlas are drawn by the next frame.
            if self.text.wants_another_frame() {
                host.needs_redraw = true;
            }
            built
        };

        // 4. Dynamic FitContent resize: if content grew or shrank (e.g. a spring-
        //    morphing workspace island), update layer size + EGL buffer + viewport
        //    *before* swapping so there is NEVER clipping!
        if let SurfaceSize::FitContent { .. } = sizing
            && is_layer
        {
            let want_w = built.content_size.0.ceil().max(1.0) as u32;
            let want_h = built.content_size.1.ceil().max(1.0) as u32;
            if (want_w != logical.0 || want_h != logical.1)
                && let Some(host) = self.hosts.get_mut(&id)
                && let Some(layer) = host.role.layer()
            {
                host.logical = (want_w, want_h);
                layer.set_size(want_w, want_h);
                host.damage.mark_full();
                rebuffer_host(host);
            }
        }

        // 5. Update shaped compositor blur and input regions when changed.
        let Some((bw, bh, egl_surface, regions_changed)) = self.sync_surface_regions(id, built)
        else {
            return;
        };

        // 5b. Compute this frame's content-diff dirty rect for buffer-age
        //     partial damage, then save it as the next frame's baseline.
        let current_dirty = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return;
            };
            let dirty = self.draw_list.diff_bounds(&host.prev_draw_list);
            host.prev_draw_list.clone_from(&self.draw_list);
            dirty
        };

        // 6. Render with GLES3 and swap with damage (arming the next vsync
        //    frame callback atomically on the swap commit).
        let swapped = self.render_and_swap(id, bw, bh, egl_surface, current_dirty, qh);
        if regions_changed
            && !swapped
            && let Some(host) = self.hosts.get(&id)
        {
            host.wl_surface().commit();
        }

        // 7. Sync surface lifecycle (e.g. closing panel finished its spring) and re-arm pacing.
        if let Err(e) = self.sync_surfaces(qh) {
            tracing::error!(%e, "sync_surfaces failed");
        }
        self.finish_present_pacing(id, now, swapped, qh);
    }

    fn finish_present_pacing(
        &mut self,
        id: A::SurfaceId,
        now: Instant,
        swapped: bool,
        qh: &QueueHandle<Self>,
    ) {
        let app_animating = self.app.is_animating(id, now);
        let Some(host) = self.hosts.get_mut(&id) else {
            return;
        };
        let still_animating = host.animator.is_animating() || app_animating;
        if swapped {
            // `frame_pending` was armed atomically before `eglSwapBuffers`.
            if !still_animating && !host.needs_redraw {
                host.last_frame = None;
            }
            return;
        }
        host.frame_pending = false;
        if still_animating || host.needs_redraw {
            queue_frame(host, qh);
        } else {
            host.last_frame = None;
        }
    }

    fn sync_surface_regions(
        &mut self,
        id: A::SurfaceId,
        mut built: BuiltFrame<A::Message>,
    ) -> Option<(u32, u32, EglSurface, bool)> {
        let host = self.hosts.get_mut(&id)?;
        if host.retiring.is_some() {
            // A lingering surface is click-through and inert.
            built.input_rects.clear();
            built.hits.clear();
        }
        let mut changed = false;
        if host.last_blur != built.blur_rects {
            update_blur_region(&self.compositor, host.effect.as_ref(), &built.blur_rects);
            host.last_blur.clone_from(&built.blur_rects);
            changed = true;
        }
        let shaped = host.spec.shaped_input || host.retiring.is_some();
        if shaped && host.last_input.as_ref() != Some(&built.input_rects) {
            update_input_region(&self.compositor, host.wl_surface(), &built.input_rects);
            host.last_input = Some(built.input_rects.clone());
            changed = true;
        }
        host.built = built;
        host.frames += 1;
        Some((host.buffer.0, host.buffer.1, host.egl_surface, changed))
    }

    fn render_and_swap(
        &mut self,
        id: A::SurfaceId,
        bw: u32,
        bh: u32,
        egl_surface: EglSurface,
        current_dirty: Option<DamageRect>,
        qh: &QueueHandle<Self>,
    ) -> bool {
        if let Err(e) = self.egl.make_current(Some(egl_surface)) {
            tracing::error!(?id, %e, "eglMakeCurrent failed");
            self.stop_if_lost(e);
            return false;
        }
        self.egl.set_swap_interval(0);
        let age = self.egl.buffer_age(egl_surface);
        let surface_size = (
            i32::try_from(bw).unwrap_or(i32::MAX),
            i32::try_from(bh).unwrap_or(i32::MAX),
        );
        let Some(host) = self.hosts.get(&id) else {
            return false;
        };
        let effective = host.damage.compute_damage(age, current_dirty, surface_size);
        // Nothing to repaint (or an empty rect): skip the redraw AND the swap.
        // `record_frame` only tracks actually-presented swaps, matching what
        // `EGL_BUFFER_AGE_KHR` counts, so skipped frames leave history intact.
        let Some(dmg) = effective else {
            return false;
        };
        if dmg.is_empty() {
            return false;
        }
        if let Some(gpu) = &mut self.gpu {
            let mut atlas = self.text.atlas_upload();
            gpu.render(
                bw,
                bh,
                &self.draw_list,
                &mut atlas,
                &mut self.images,
                Some(dmg),
            );
        }
        // Attach the next vsync frame callback BEFORE `eglSwapBuffers` so the
        // buffer attach and frame callback commit atomically in ONE commit.
        let armed_frame = if let Some(host) = self.hosts.get_mut(&id)
            && !host.frame_pending
        {
            host.wl_surface()
                .frame(qh, FrameCallbackData(host.wl_surface().clone()));
            host.frame_pending = true;
            true
        } else {
            false
        };
        let egl_rect = dmg.to_egl_rect(i32::try_from(bh).unwrap_or(i32::MAX));
        match self.egl.swap(egl_surface, &[egl_rect]) {
            Ok(()) => {
                if let Some(host) = self.hosts.get_mut(&id) {
                    host.damage.record_frame(current_dirty);
                }
                true
            }
            Err(e) => {
                if armed_frame && let Some(host) = self.hosts.get_mut(&id) {
                    host.frame_pending = false;
                }
                tracing::error!(?id, %e, "eglSwapBuffers failed");
                self.stop_if_lost(e);
                false
            }
        }
    }

    /// A lost GPU context draws nothing ever again, and rebuilding every
    /// texture, atlas and surface is more than a reset is worth: stop, so
    /// `run` returns the error and the session's supervisor starts the
    /// process again.
    fn stop_if_lost(&mut self, err: EngineError) {
        if matches!(err, EngineError::GpuLost) && self.fatal.is_none() {
            tracing::error!("GPU context lost; stopping so the shell is started again");
            self.fatal = Some(err);
            self.signal.stop();
        }
    }

    fn schedule_present(&mut self, id: A::SurfaceId, qh: &QueueHandle<Self>) {
        let can_present_now = self
            .hosts
            .get(&id)
            .is_some_and(|h| h.configured && !h.frame_pending);
        if can_present_now {
            self.present(id, qh);
        } else if let Some(host) = self.hosts.get_mut(&id) {
            queue_frame(host, qh);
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

        let mut all_cmds = Vec::new();
        for msg in msgs {
            all_cmds.extend(self.app.update(id, msg, now));
        }
        self.flush_app_commands(all_cmds, qh, "input");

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

    fn surface_id_for_wl(&self, surface: &wl_surface::WlSurface) -> Option<A::SurfaceId> {
        self.hosts
            .iter()
            .find(|(_, h)| h.wl_surface() == surface)
            .map(|(id, _)| *id)
    }

    fn collect_metrics(&self) -> HashMap<A::SurfaceId, SurfaceMetrics> {
        self.hosts
            .iter()
            .map(|(&id, h)| {
                let (mean, p50, p95, max) = h.intervals.summary();
                (
                    id,
                    SurfaceMetrics {
                        frames: h.frames,
                        logical_size: h.logical,
                        buffer_size: h.buffer,
                        scale: h.scale,
                        interval_ms_mean: mean,
                        interval_ms_p50: p50,
                        interval_ms_p95: p95,
                        interval_ms_max: max,
                    },
                )
            })
            .collect()
    }

    fn destroy_all_surfaces(&mut self) {
        let ids: Vec<A::SurfaceId> = self.hosts.keys().copied().collect();
        for id in ids {
            self.destroy_surface(id);
        }
    }
}

/// The intervals between a surface's latest animation frames, in ms. Only the
/// last [`FrameIntervals::KEEP`] are kept: the bar animates all session.
#[derive(Default)]
struct FrameIntervals(std::collections::VecDeque<f64>);

impl FrameIntervals {
    const KEEP: usize = 1024;

    fn push(&mut self, ms: f64) {
        if self.0.len() == Self::KEEP {
            self.0.pop_front();
        }
        self.0.push_back(ms);
    }

    /// Mean, median, 95th percentile and maximum; zeros when empty.
    fn summary(&self) -> (f64, f64, f64, f64) {
        let mut iv: Vec<f64> = self.0.iter().copied().collect();
        iv.sort_by(f64::total_cmp);
        let pct = |q: f64| {
            if iv.is_empty() {
                0.0
            } else {
                iv[((iv.len() - 1) as f64 * q).round() as usize]
            }
        };
        let mean = if iv.is_empty() {
            0.0
        } else {
            iv.iter().sum::<f64>() / iv.len() as f64
        };
        (mean, pct(0.5), pct(0.95), pct(1.0))
    }
}

fn rebuffer_host<A: ShellApp>(host: &mut SurfaceHost<A>) {
    let (lw, lh) = host.logical;
    let bw = (lw as f32 * host.scale).round().max(1.0) as u32;
    let bh = (lh as f32 * host.scale).round().max(1.0) as u32;
    host.buffer = (bw, bh);
    host.window.resize(bw, bh);
    if let Some(vp) = &host.viewport {
        vp.set_destination(
            i32::try_from(lw).unwrap_or(1),
            i32::try_from(lh).unwrap_or(1),
        );
    }
}

fn queue_frame<A: ShellApp>(host: &mut SurfaceHost<A>, qh: &QueueHandle<Runtime<A>>) {
    if host.frame_pending || !host.configured {
        return;
    }
    host.wl_surface()
        .frame(qh, FrameCallbackData(host.wl_surface().clone()));
    host.frame_pending = true;
    host.wl_surface().commit();
}

/// What an output is called: its `wl_output` name, or one made from its id.
fn output_name(info: &smithay_client_toolkit::output::OutputInfo) -> String {
    info.name
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("output-{}", info.id))
}

fn set_margin(layer: &LayerSurface, m: SurfaceMargin) {
    layer.set_margin(m.top, m.right, m.bottom, m.left);
}

/// Draw this surface again on its next frame.
fn redraw<A: ShellApp>(host: &mut SurfaceHost<A>, qh: &QueueHandle<Runtime<A>>) {
    host.needs_redraw = true;
    queue_frame(host, qh);
}

/// The rounded rects as a region. Blur rounds each edge to the nearest pixel;
/// input takes every pixel the shape touches, so no edge goes dead.
fn rounded_region(compositor: &CompositorState, rects: &[BlurRect], cover: bool) -> Option<Region> {
    let region = Region::new(compositor).ok()?;
    let start = |v: f32| if cover { v.floor() } else { v.round() };
    let extent = |v: f32| if cover { v.ceil() } else { v.round() };
    for br in rects {
        let ox = start(br.rect.x) as i32;
        let oy = start(br.rect.y) as i32;
        let w = extent(br.rect.w).max(1.0) as u32;
        let h = extent(br.rect.h).max(1.0) as u32;
        for (bx, by, bw, bh) in rounded_rect_bands(w, h, br.radii) {
            region.add(ox + bx, oy + by, bw, bh);
        }
    }
    Some(region)
}

fn update_blur_region(
    compositor: &CompositorState,
    effect: Option<&ExtBackgroundEffectSurfaceV1>,
    rects: &[BlurRect],
) {
    let Some(effect) = effect else {
        return;
    };
    if rects.is_empty() {
        effect.set_blur_region(None);
    } else if let Some(region) = rounded_region(compositor, rects, false) {
        effect.set_blur_region(Some(region.wl_region()));
    }
}

fn update_input_region(
    compositor: &CompositorState,
    surface: &wl_surface::WlSurface,
    rects: &[BlurRect],
) {
    // `set_input_region(None)` means an *infinite* input region, so no rects
    // is an explicit empty region: only that makes a shaped surface
    // click-through.
    if let Some(region) = rounded_region(compositor, rects, true) {
        surface.set_input_region(Some(region.wl_region()));
    }
}

fn to_modifiers(m: XkbModifiers) -> Modifiers {
    Modifiers {
        ctrl: m.ctrl,
        shift: m.shift,
        alt: m.alt,
        logo: m.logo,
        caps_lock: m.caps_lock,
    }
}

fn map_keysym(keysym: Keysym, utf8: Option<&str>) -> Key {
    match keysym {
        Keysym::Page_Up | Keysym::KP_Page_Up => Key::PageUp,
        Keysym::Page_Down | Keysym::KP_Page_Down => Key::PageDown,
        Keysym::Shift_L | Keysym::Shift_R => Key::Shift,
        Keysym::Control_L | Keysym::Control_R => Key::Ctrl,
        Keysym::Alt_L | Keysym::Alt_R | Keysym::Meta_L | Keysym::Meta_R => Key::Alt,
        Keysym::Super_L | Keysym::Super_R => Key::Super,
        Keysym::Escape => Key::Escape,
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Tab | Keysym::ISO_Left_Tab => Key::Tab,
        Keysym::BackSpace => Key::BackSpace,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Left | Keysym::KP_Left => Key::Left,
        Keysym::Right | Keysym::KP_Right => Key::Right,
        Keysym::Up | Keysym::KP_Up => Key::Up,
        Keysym::Down | Keysym::KP_Down => Key::Down,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::space => Key::Space,
        // With Ctrl held the text is a control code, so the key is named by
        // what it is labelled instead.
        _ => utf8
            .and_then(|s| s.chars().next())
            .filter(|c| !c.is_control())
            .or_else(|| keysym.key_char().filter(|c| !c.is_control()))
            .map_or(Key::Other, Key::Char),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn frame_intervals_keep_only_the_latest() {
        let mut intervals = FrameIntervals::default();
        assert_eq!(intervals.summary(), (0.0, 0.0, 0.0, 0.0));
        for _ in 0..FrameIntervals::KEEP {
            intervals.push(100.0);
        }
        for _ in 0..FrameIntervals::KEEP {
            intervals.push(16.0);
        }
        assert_eq!(intervals.0.len(), FrameIntervals::KEEP);
        assert_eq!(intervals.summary(), (16.0, 16.0, 16.0, 16.0));
    }

    #[test]
    fn a_letter_keeps_its_name_while_ctrl_is_held() {
        // Ctrl+V reaches the client as the keysym `v` with the text U+0016.
        assert_eq!(map_keysym(Keysym::v, Some("\u{16}")), Key::Char('v'));
        assert_eq!(map_keysym(Keysym::V, Some("\u{16}")), Key::Char('V'));
        assert_eq!(map_keysym(Keysym::F5, None), Key::Other);
    }
}
