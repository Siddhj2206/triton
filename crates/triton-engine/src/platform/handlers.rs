//! The Wayland protocol handlers: SCTK's traits and the `Dispatch2` impls for
//! the globals SCTK does not cover. Each turns an event into runtime state.

use std::time::Instant;

use smithay_client_toolkit::activation::{ActivationHandler, RequestData};
use smithay_client_toolkit::background_effect::{BackgroundEffectHandler, BackgroundEffectState};
use smithay_client_toolkit::compositor::CompositorHandler;
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::globals::GlobalData;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface,
};
use smithay_client_toolkit::reexports::client::{Connection, Proxy as _, QueueHandle};
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use smithay_client_toolkit::reexports::protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::{self, ZwpKeyboardShortcutsInhibitManagerV1},
    zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
};
use smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
    zwp_text_input_v3::{self, ZwpTextInputV3},
};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::{
    wp_viewport, wp_viewporter,
};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keymap, Keysym, Modifiers as XkbModifiers, RawModifiers,
};
use smithay_client_toolkit::seat::pointer::{
    AxisScroll, PointerEvent, PointerEventKind, PointerHandler,
};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockHandler, SessionLockSurface, SessionLockSurfaceConfigure,
};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::xdg::window::{Window, WindowConfigure, WindowHandler};
use smithay_client_toolkit::{delegate_registry, registry_handlers};
use xkbcommon::xkb;

use crate::ui::{Chord, InputEvent};

use super::{
    LockPhase, Role, Runtime, SessionLockEvent, ShellApp, SurfaceTag, map_keysym, queue_frame,
    redraw, to_modifiers,
};

// ── SCTK Handler Implementations ─────────────────────────────────────────────

impl<A: ShellApp> CompositorHandler for Runtime<A> {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        // Fallback when wp_fractional_scale_v1 is absent.
        if self.fs_manager.is_none()
            && let Some(id) = self.surface_id_for_wl(surface)
        {
            self.rescale_host(id, u32::try_from(new_factor.max(1)).unwrap_or(1) * 120);
            if let Some(host) = self.hosts.get_mut(&id) {
                queue_frame(host, qh);
            }
        }
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        let Some(id) = self.surface_id_for_wl(surface) else {
            return;
        };
        let now = Instant::now();
        let should_present = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return;
            };
            host.frame_pending = false;
            if let Some(last) = host.last_frame {
                host.intervals
                    .push(now.saturating_duration_since(last).as_secs_f64() * 1000.0);
            }
            host.last_frame = Some(now);
            host.needs_redraw || host.animator.is_animating() || self.app.is_animating(id, now)
        };
        if should_present {
            self.present(id, qh);
        }
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl<A: ShellApp> OutputHandler for Runtime<A> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: wl_output::WlOutput) {
        if self.started {
            self.notify_outputs(qh, false, None);
        }
    }
    fn update_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: wl_output::WlOutput) {
        if self.started {
            self.notify_outputs(qh, false, None);
        }
    }
    fn output_destroyed(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        if self.started {
            // SCTK still lists the output while it reports it destroyed.
            self.notify_outputs(qh, false, Some(&output));
        }
        // A lock surface gets no `closed`: one still on the output (not named
        // after it, or lingering) goes with it, so another output can have it.
        let locks: Vec<A::SurfaceId> = self
            .hosts
            .iter()
            .filter(|(_, h)| matches!(&h.role, Role::Lock(_, on) if *on == output))
            .map(|(id, _)| *id)
            .collect();
        if !locks.is_empty() {
            for id in locks {
                self.remove_surface(id, qh);
            }
            if let Err(e) = self.sync_surfaces(qh) {
                tracing::error!(%e, "sync_surfaces failed");
            }
        }
    }
}

impl<A: ShellApp> LayerShellHandler for Runtime<A> {
    fn closed(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(id) = self.surface_id_for_wl(layer.wl_surface()) {
            self.remove_surface(id, qh);
        }
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(id) = self.surface_id_for_wl(layer.wl_surface()) else {
            return;
        };
        let (cw, ch) = configure.new_size;
        let cur = self.hosts.get(&id).map_or((1, 1), |h| h.logical);
        let w = if cw == 0 { cur.0 } else { cw };
        let h = if ch == 0 { cur.1 } else { ch };
        self.resize_host(id, w, h);
        self.present(id, qh);
    }
}

impl<A: ShellApp> SeatHandler for Runtime<A> {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Keyboard if self.keyboard.is_none() => {
                self.seat = Some(seat.clone());
                if let Some(manager) = &self.text_input_manager {
                    self.text_input = Some(manager.get_text_input(&seat, qh, GlobalData));
                }
                if let Ok(kb) = self.seat_state.get_keyboard(qh, &seat, None) {
                    self.keyboard = Some(kb);
                }
            }
            Capability::Pointer if self.pointer.is_none() => {
                if let Ok(ptr) = self.seat_state.get_pointer(qh, &seat) {
                    self.pointer = Some(ptr);
                }
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        // A proxy sends nothing when dropped: release the devices (version
        // 3 and up), and forget what the keyboard was doing.
        match capability {
            Capability::Keyboard => {
                if let Some(keyboard) = self.keyboard.take()
                    && keyboard.version() >= 3
                {
                    keyboard.release();
                }
                if let Some(input) = self.text_input.take() {
                    input.destroy();
                }
                self.ime_commit = None;
                self.keyboard_surface = None;
                self.report_modifiers_on_enter = false;
                self.modifiers = XkbModifiers::default();
            }
            Capability::Pointer => {
                if let Some(pointer) = self.pointer.take()
                    && pointer.version() >= 3
                {
                    pointer.release();
                }
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl<A: ShellApp> KeyboardHandler for Runtime<A> {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        // The modifiers held now arrive in the `modifiers` event the protocol
        // sends right after `enter`; until then `self.modifiers` is stale.
        self.keyboard_surface = self.surface_id_for_wl(surface);
        self.report_modifiers_on_enter = self.keyboard_surface.is_some();
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if self.keyboard_surface == self.surface_id_for_wl(surface) {
            self.keyboard_surface = None;
            self.report_modifiers_on_enter = false;
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        let focused = self.keyboard_surface.and_then(|id| self.hosts.get(&id));
        if let Some(surface) = focused.map(|host| host.wl_surface().clone()) {
            self.last_input = Some((serial, surface));
        }
        self.handle_key_event(event, qh);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.handle_key_event(event, qh);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        let Some(id) = self.keyboard_surface else {
            return;
        };
        let ev = InputEvent::KeyUp {
            key: map_keysym(event.keysym, event.utf8.as_deref()),
            modifiers: to_modifiers(self.modifiers),
        };
        self.dispatch_ui_event(id, &ev, qh);
    }

    fn update_keymap(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        keymap: Keymap<'_>,
    ) {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        self.keymap = xkb::Keymap::new_from_string(
            &context,
            keymap.as_string(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        );
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: XkbModifiers,
        _: RawModifiers,
        layout: u32,
    ) {
        self.layout = layout;
        let caps_changed = modifiers.caps_lock != self.modifiers.caps_lock;
        let changed = to_modifiers(modifiers) != to_modifiers(self.modifiers);
        self.modifiers = modifiers;
        let mods = to_modifiers(modifiers);
        for host in self.hosts.values_mut() {
            host.interaction.modifiers = mods;
            if caps_changed {
                host.interaction.caps_lock = modifiers.caps_lock;
                redraw(host, qh);
            }
        }
        let entered = std::mem::take(&mut self.report_modifiers_on_enter);
        if (changed || entered)
            && let Some(id) = self.keyboard_surface
        {
            let cmds = self.app.on_modifiers(id, mods, Instant::now());
            self.flush_app_commands(cmds, qh, "modifiers");
        }
    }
}

impl<A: ShellApp> Runtime<A> {
    /// The name of what the key says unshifted, preferring a Latin layout as
    /// niri does when it matches a shortcut.
    fn base_key_name(&self, event: &KeyEvent) -> String {
        let code = xkb::Keycode::new(event.raw_code + 8);
        let base = self.keymap.as_ref().and_then(|keymap| {
            let level_0 = |layout| {
                keymap
                    .key_get_syms_by_level(code, layout, 0)
                    .first()
                    .copied()
            };
            let current = level_0(self.layout);
            let latin = |sym: &Keysym| sym.raw() < 0x80 || sym.raw() >= 0xfd00;
            current.filter(latin).or_else(|| {
                (0..keymap.num_layouts_for_key(code))
                    .filter_map(level_0)
                    .find(latin)
                    .or(current)
            })
        });
        xkb::keysym_get_name(base.unwrap_or(event.keysym))
    }

    fn handle_key_event(&mut self, event: KeyEvent, qh: &QueueHandle<Self>) {
        let Some(id) = self.keyboard_surface else {
            return;
        };
        if self.recording.as_ref().is_some_and(|(r, _)| *r == id) {
            if !event.keysym.is_modifier_key() {
                let chord = Chord {
                    key: self.base_key_name(&event),
                    modifiers: to_modifiers(self.modifiers),
                };
                let cmds = self.app.on_chord(id, &chord, Instant::now());
                self.flush_app_commands(cmds, qh, "chord");
            }
            return;
        }
        let key = map_keysym(event.keysym, event.utf8.as_deref());
        let ev = InputEvent::KeyDown {
            key,
            utf8: event.utf8,
            modifiers: to_modifiers(self.modifiers),
        };
        self.dispatch_ui_event(id, &ev, qh);
    }
}

impl<A: ShellApp> PointerHandler for Runtime<A> {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        // Coalesce all pointer events (motion + high-rate scroll axes) in this
        // Wayland frame before presenting once per dirty surface.
        let mut dirty_surfaces: Vec<A::SurfaceId> = Vec::new();
        for event in events {
            let Some(id) = self.surface_id_for_wl(&event.surface) else {
                continue;
            };
            let (x, y) = (event.position.0 as f32, event.position.1 as f32);
            let dirty = match event.kind {
                PointerEventKind::Enter { .. } => {
                    let cmds = self.app.on_pointer_enter(id, (x, y), Instant::now());
                    self.flush_app_commands(cmds, qh, "pointer enter");
                    self.dispatch_ui_event_deferred(id, &InputEvent::PointerMove { x, y }, qh)
                }
                PointerEventKind::Motion { .. } => {
                    self.dispatch_ui_event_deferred(id, &InputEvent::PointerMove { x, y }, qh)
                }
                PointerEventKind::Leave { .. } => {
                    let ui_dirty =
                        self.dispatch_ui_event_deferred(id, &InputEvent::PointerLeave, qh);
                    let cmds = self.app.on_pointer_leave(id, Instant::now());
                    self.flush_app_commands(cmds, qh, "pointer leave");
                    ui_dirty
                }
                PointerEventKind::Press { button, serial, .. } => {
                    self.last_input = Some((serial, event.surface.clone()));
                    self.dispatch_ui_event_deferred(
                        id,
                        &InputEvent::PointerDown { x, y, button },
                        qh,
                    )
                }
                PointerEventKind::Release { button, .. } => {
                    self.dispatch_ui_event_deferred(id, &InputEvent::PointerUp { x, y, button }, qh)
                }
                PointerEventKind::Axis {
                    vertical,
                    horizontal,
                    ..
                } => {
                    let dy = scroll_delta_px(vertical);
                    let dx = scroll_delta_px(horizontal);
                    let mut dirty = false;
                    if dy.abs() > 0.01 {
                        dirty |= self.dispatch_ui_event_deferred(
                            id,
                            &InputEvent::Scroll { x, y, delta_y: dy },
                            qh,
                        );
                    }
                    if dx.abs() > 0.01 {
                        dirty |= self.dispatch_ui_event_deferred(
                            id,
                            &InputEvent::ScrollX { x, y, delta_x: dx },
                            qh,
                        );
                    }
                    dirty
                }
            };
            if dirty && !dirty_surfaces.contains(&id) {
                dirty_surfaces.push(id);
            }
        }
        for id in dirty_surfaces {
            self.schedule_present(id, qh);
        }
    }
}

fn scroll_delta_px(axis: AxisScroll) -> f32 {
    if axis.absolute.abs() > 0.001 {
        axis.absolute as f32
    } else if axis.discrete != 0 {
        axis.discrete as f32 * 36.0
    } else {
        0.0
    }
}

impl<A: ShellApp> SessionLockHandler for Runtime<A> {
    fn locked(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, session_lock: SessionLock) {
        tracing::debug!("session locked");
        self.lock = LockPhase::Locked(session_lock);
        let cmds = self
            .app
            .on_session_lock(SessionLockEvent::Locked, Instant::now());
        // Creates the lock surfaces, or unlocks at once if none is wanted now.
        self.flush_app_commands(cmds, qh, "session locked");
    }

    fn finished(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, session_lock: SessionLock) {
        // Denied, or a granted lock was ended by the compositor. Dropping the
        // last handle destroys the lock object, as the protocol asks.
        drop(session_lock);
        self.lock = LockPhase::Refused;
        let lock_hosts: Vec<A::SurfaceId> = self
            .hosts
            .iter()
            .filter(|(_, h)| matches!(h.role, Role::Lock(..)))
            .map(|(id, _)| *id)
            .collect();
        for id in lock_hosts {
            self.destroy_surface(id);
        }
        let cmds = self
            .app
            .on_session_lock(SessionLockEvent::Denied, Instant::now());
        self.apply_commands(cmds, qh);
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(id) = self.surface_id_for_wl(surface.wl_surface()) else {
            return;
        };
        let (w, h) = configure.new_size;
        self.resize_host(id, w, h);
        self.present(id, qh);
    }
}

impl<A: ShellApp> WindowHandler for Runtime<A> {
    fn request_close(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, window: &Window) {
        if let Some(id) = self.surface_id_for_wl(window.wl_surface()) {
            let cmds = self.app.on_close_requested(id, Instant::now());
            self.flush_app_commands(cmds, qh, "close request");
        }
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        let Some(id) = self.surface_id_for_wl(window.wl_surface()) else {
            return;
        };
        let cur = self.hosts.get(&id).map_or((1, 1), |h| h.logical);
        let w = configure
            .new_size
            .0
            .map_or(cur.0, std::num::NonZeroU32::get);
        let h = configure
            .new_size
            .1
            .map_or(cur.1, std::num::NonZeroU32::get);
        self.resize_host(id, w, h);
        self.present(id, qh);
    }
}

impl<A: ShellApp> BackgroundEffectHandler for Runtime<A> {
    fn background_effect_state(&mut self) -> &mut BackgroundEffectState {
        &mut self.effect_state
    }

    fn update_capabilities(&mut self) {
        tracing::debug!(
            caps = ?self.effect_state.capabilities(),
            "updated ext-background-effect-v1 capabilities"
        );
    }
}

// ── Dispatch2 impls for Wayland globals/objects outside SCTK's built-in traits

impl<A: ShellApp> Dispatch2<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, Runtime<A>>
    for GlobalData
{
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        _: wp_fractional_scale_manager_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<ZwpKeyboardShortcutsInhibitManagerV1, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &ZwpKeyboardShortcutsInhibitManagerV1,
        _: zwp_keyboard_shortcuts_inhibit_manager_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<ZwpKeyboardShortcutsInhibitorV1, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &ZwpKeyboardShortcutsInhibitorV1,
        _: zwp_keyboard_shortcuts_inhibitor_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<ZwpTextInputManagerV3, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &ZwpTextInputManagerV3,
        _: zwp_text_input_manager_v3::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

/// An input method types into whichever surface has the keyboard: its
/// committed text arrives as typed text. What it is still composing is not
/// drawn.
impl<A: ShellApp> Dispatch2<ZwpTextInputV3, Runtime<A>> for GlobalData {
    fn event(
        &self,
        rt: &mut Runtime<A>,
        input: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &Connection,
        qh: &QueueHandle<Runtime<A>>,
    ) {
        match event {
            zwp_text_input_v3::Event::Enter { .. } => {
                input.enable();
                input.set_content_type(
                    zwp_text_input_v3::ContentHint::None,
                    zwp_text_input_v3::ContentPurpose::Normal,
                );
                input.commit();
            }
            zwp_text_input_v3::Event::Leave { .. } => {
                input.disable();
                input.commit();
                rt.ime_commit = None;
            }
            zwp_text_input_v3::Event::CommitString { text } => rt.ime_commit = text,
            zwp_text_input_v3::Event::Done { .. } => {
                let Some(text) = rt.ime_commit.take().filter(|t| !t.is_empty()) else {
                    return;
                };
                let Some(id) = rt.keyboard_surface else {
                    return;
                };
                let first = text.chars().next().unwrap_or(' ');
                let ev = InputEvent::KeyDown {
                    key: crate::ui::Key::Char(first),
                    utf8: Some(text),
                    // Typed through the input method: no shortcut is meant.
                    modifiers: crate::ui::Modifiers {
                        caps_lock: rt.modifiers.caps_lock,
                        ..crate::ui::Modifiers::default()
                    },
                };
                rt.dispatch_ui_event(id, &ev, qh);
            }
            _ => {}
        }
    }
}

impl<A: ShellApp> Dispatch2<wp_viewporter::WpViewporter, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &wp_viewporter::WpViewporter,
        _: wp_viewporter::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<wp_fractional_scale_v1::WpFractionalScaleV1, Runtime<A>>
    for SurfaceTag<A::SurfaceId>
{
    fn event(
        &self,
        rt: &mut Runtime<A>,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        qh: &QueueHandle<Runtime<A>>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            rt.rescale_host(self.0, scale);
            if let Some(host) = rt.hosts.get_mut(&self.0)
                && host.configured
            {
                queue_frame(host, qh);
            }
        }
    }
}

impl<A: ShellApp> Dispatch2<wp_viewport::WpViewport, Runtime<A>> for SurfaceTag<A::SurfaceId> {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &wp_viewport::WpViewport,
        _: wp_viewport::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> ActivationHandler for Runtime<A> {
    type RequestUdata = u64;

    fn new_token(&mut self, token: String, data: &RequestData<u64>) {
        // Answered from the loop, which holds the queue handle.
        let request = data.udata;
        let qh = self.qh.clone();
        self.loop_handle.insert_idle(move |runtime| {
            runtime.deliver_token(request, Some(token), &qh);
        });
    }
}

impl<A: ShellApp> ProvidesRegistryState for Runtime<A> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(@<A: ShellApp> Runtime<A>);
smithay_client_toolkit::delegate_dispatch2!(@<A: ShellApp> Runtime<A>);
