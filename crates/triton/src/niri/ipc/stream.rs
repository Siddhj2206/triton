use super::wire;
use crate::state::{FocusedWindow, ScreenCast, ShellEvent, WindowInfo, WorkspaceInfo};
use std::collections::BTreeMap;
use std::path::PathBuf;
use tracing::{debug, trace, warn};
use triton_design::shape::SIZE;
use triton_engine::EventSender;

/// Per-connection niri state translated into `TritonShell`'s domain events,
/// with latest-wins dedupe so the shell only wakes for real changes.
pub(super) struct StreamState {
    workspaces: BTreeMap<u64, wire::Workspace>,
    windows: BTreeMap<u64, wire::Window>,
    last_workspaces: Vec<WorkspaceInfo>,
    last_focused: Option<FocusedWindow>,
    last_focused_output: Option<String>,
    last_windows: Vec<WindowInfo>,
    layouts: Vec<String>,
    layout: usize,
    /// Screencasts by stream id.
    casts: BTreeMap<u64, ScreenCast>,
}

impl StreamState {
    pub(super) fn new() -> Self {
        Self {
            workspaces: BTreeMap::new(),
            windows: BTreeMap::new(),
            last_workspaces: Vec::new(),
            last_focused: None,
            last_focused_output: None,
            last_windows: Vec::new(),
            layouts: Vec::new(),
            layout: 0,
            casts: BTreeMap::new(),
        }
    }

    /// Apply one niri event, emitting deduplicated `ShellEvent`s. Returns
    /// `false` when the shell's event channel is gone (daemon exiting).
    pub(super) fn apply(&mut self, event: wire::Event, events: &EventSender<ShellEvent>) -> bool {
        match event {
            wire::Event::WorkspacesChanged { workspaces } => {
                self.workspaces = workspaces.into_iter().map(|w| (w.id, w)).collect();
                self.emit_focused_output(events)
                    && self.emit_workspaces(events)
                    && self.emit_focused(events)
                    && self.emit_windows(events)
            }
            wire::Event::WorkspaceActivated { id, focused } => {
                let output = self.workspaces.get(&id).and_then(|w| w.output.clone());
                for ws in self.workspaces.values_mut() {
                    if ws.output == output {
                        ws.is_active = ws.id == id;
                    }
                    if focused {
                        ws.is_focused = ws.id == id;
                    }
                }
                if output.is_none() {
                    debug!(id, "WorkspaceActivated for unknown workspace");
                }
                self.emit_focused_output(events) && self.emit_workspaces(events)
            }
            wire::Event::WorkspaceUrgencyChanged { id, urgent } => {
                if let Some(ws) = self.workspaces.get_mut(&id) {
                    ws.is_urgent = urgent;
                }
                self.emit_workspaces(events)
            }
            wire::Event::WorkspaceActiveWindowChanged {
                workspace_id,
                active_window_id,
            } => {
                if let Some(ws) = self.workspaces.get_mut(&workspace_id) {
                    ws.active_window_id = active_window_id;
                }
                self.emit_workspaces(events)
            }
            event @ (wire::Event::WindowsChanged { .. }
            | wire::Event::WindowOpenedOrChanged { .. }
            | wire::Event::WindowClosed { .. }
            | wire::Event::WindowFocusChanged { .. }
            | wire::Event::WindowUrgencyChanged { .. }
            | wire::Event::WindowFocusTimestampChanged { .. }
            | wire::Event::WindowLayoutsChanged { .. }) => self.apply_window(event, events),
            wire::Event::ConfigLoaded { failed } => {
                let event = if failed {
                    warn!("niri configuration reload failed");
                    ShellEvent::NiriConfigFailed
                } else {
                    ShellEvent::NiriConfigLoaded
                };
                Self::push(events, event)
            }
            wire::Event::KeyboardLayoutSwitched { idx } => {
                self.layout = usize::from(idx);
                self.emit_layout(events)
            }
            // The first announcement is the shell's baseline for noticing a
            // switch.
            wire::Event::KeyboardLayoutsChanged { keyboard_layouts } => {
                trace!(current = keyboard_layouts.current_idx, "keyboard layouts");
                self.layouts = keyboard_layouts.names;
                self.layout = usize::from(keyboard_layouts.current_idx);
                self.emit_layout(events)
            }
            wire::Event::OverviewOpenedOrClosed { is_open } => {
                Self::push(events, ShellEvent::OverviewChanged(is_open))
            }
            wire::Event::CastsChanged { casts } => {
                self.casts = casts.iter().map(|c| (c.stream_id, c.known())).collect();
                self.emit_casts(events)
            }
            wire::Event::CastStartedOrChanged { cast } => {
                self.casts.insert(cast.stream_id, cast.known());
                self.emit_casts(events)
            }
            wire::Event::CastStopped { stream_id } => {
                self.casts.remove(&stream_id);
                self.emit_casts(events)
            }
            wire::Event::ScreenshotCaptured { path } => {
                Self::push(events, ShellEvent::ScreenshotTaken(path.map(PathBuf::from)))
            }
        }
    }

    fn emit_layout(&self, events: &EventSender<ShellEvent>) -> bool {
        if self.layout >= self.layouts.len() {
            return true;
        }
        let event = ShellEvent::KeyboardLayout {
            names: self.layouts.clone(),
            current: self.layout,
        };
        Self::push(events, event)
    }

    fn emit_casts(&self, events: &EventSender<ShellEvent>) -> bool {
        let casts = self.casts.values().copied().collect();
        Self::push(events, ShellEvent::CastsChanged(casts))
    }

    /// [`Self::apply`] for the events about windows.
    fn apply_window(&mut self, event: wire::Event, events: &EventSender<ShellEvent>) -> bool {
        match event {
            wire::Event::WindowsChanged { windows } => {
                self.windows = windows.into_iter().map(|w| (w.id, w)).collect();
                self.emit_windows(events)
                    && self.emit_focused(events)
                    && self.emit_focused_output(events)
            }
            wire::Event::WindowOpenedOrChanged { window } => {
                if window.is_focused {
                    for w in self.windows.values_mut() {
                        w.is_focused = false;
                    }
                }
                self.windows.insert(window.id, window);
                self.emit_windows(events)
                    && self.emit_focused(events)
                    && self.emit_focused_output(events)
            }
            wire::Event::WindowClosed { id } => {
                self.windows.remove(&id);
                self.emit_windows(events) && self.emit_focused(events)
            }
            wire::Event::WindowFocusChanged { id } => {
                for w in self.windows.values_mut() {
                    w.is_focused = Some(w.id) == id;
                }
                self.emit_windows(events)
                    && self.emit_focused(events)
                    && self.emit_focused_output(events)
            }
            wire::Event::WindowUrgencyChanged { id, urgent } => {
                if let Some(w) = self.windows.get_mut(&id) {
                    w.is_urgent = urgent;
                }
                self.emit_windows(events)
            }
            wire::Event::WindowFocusTimestampChanged {
                id,
                focus_timestamp,
            } => {
                if let Some(w) = self.windows.get_mut(&id) {
                    w.focus_timestamp = focus_timestamp;
                }
                self.emit_windows(events)
            }
            wire::Event::WindowLayoutsChanged { changes } => {
                for (id, layout) in changes {
                    if let Some(w) = self.windows.get_mut(&id) {
                        w.layout = layout;
                    }
                }
                // Dedupe keeps this quiet; only a real change emits.
                self.emit_windows(events) && self.emit_focused(events)
            }
            _ => true,
        }
    }

    fn emit_workspaces(&mut self, events: &EventSender<ShellEvent>) -> bool {
        let mut list: Vec<WorkspaceInfo> = self
            .workspaces
            .values()
            .map(|ws| WorkspaceInfo {
                id: ws.id,
                idx: ws.idx,
                name: ws.name.clone(),
                output: ws.output.clone().unwrap_or_default(),
                is_active: ws.is_active,
                is_focused: ws.is_focused,
                is_urgent: ws.is_urgent,
                active_window_id: ws.active_window_id,
            })
            .collect();
        list.sort_by(|a, b| {
            a.output
                .cmp(&b.output)
                .then(a.idx.cmp(&b.idx))
                .then(a.id.cmp(&b.id))
        });
        if list == self.last_workspaces {
            return true;
        }
        self.last_workspaces.clone_from(&list);
        Self::push(events, ShellEvent::WorkspacesUpdated(list))
    }

    fn emit_focused(&mut self, events: &EventSender<ShellEvent>) -> bool {
        let focused = self.derived_focused_window();
        if focused == self.last_focused {
            return true;
        }
        self.last_focused.clone_from(&focused);
        Self::push(events, ShellEvent::FocusedWindowChanged(focused))
    }

    fn emit_focused_output(&mut self, events: &EventSender<ShellEvent>) -> bool {
        // Sticky: keep the last known focused output when nothing is focused
        // (e.g. a layer-shell surface holds keyboard focus).
        let Some(derived) = self.derived_focused_output() else {
            return true;
        };
        if self.last_focused_output.as_deref() == Some(derived.as_str()) {
            return true;
        }
        self.last_focused_output = Some(derived.clone());
        Self::push(events, ShellEvent::FocusedOutputChanged(Some(derived)))
    }

    fn derived_focused_output(&self) -> Option<String> {
        if let Some(ws) = self.workspaces.values().find(|w| w.is_focused) {
            return ws.output.clone();
        }
        let win = self.windows.values().find(|w| w.is_focused)?;
        let ws = win.workspace_id.and_then(|id| self.workspaces.get(&id))?;
        ws.output.clone()
    }

    fn derived_focused_window(&self) -> Option<FocusedWindow> {
        let win = self.windows.values().find(|w| w.is_focused)?;
        let output = win
            .workspace_id
            .and_then(|id| self.workspaces.get(&id))
            .and_then(|ws| ws.output.clone());
        let (w, h) = win.layout.tile_size;
        // Logical pixels, rounded up; whole pixels keep the event comparable.
        let tile = (w.ceil() as u32, h.ceil() as u32);
        Some(FocusedWindow {
            id: win.id,
            title: win.title.clone().unwrap_or_default(),
            app_id: win.app_id.clone(),
            tile,
            output,
        })
    }

    /// All windows, most recently focused first.
    fn emit_windows(&mut self, events: &EventSender<ShellEvent>) -> bool {
        let mut list: Vec<WindowInfo> = self
            .windows
            .values()
            .map(|w| WindowInfo {
                id: w.id,
                title: w.title.clone().unwrap_or_default(),
                app_id: w.app_id.clone(),
                workspace_id: w.workspace_id,
                is_focused: w.is_focused,
                is_urgent: w.is_urgent,
                is_floating: w.is_floating,
                // A floating window niri has not placed is not in the way.
                covers_bar: !w.is_floating
                    || w.layout
                        .tile_pos_in_workspace_view
                        .is_some_and(|(_, y)| y < f64::from(SIZE.bar_height)),
                focused_at: w.focus_timestamp.map_or(0, |t| {
                    u128::from(t.secs) * 1_000_000_000 + u128::from(t.nanos)
                }),
            })
            .collect();
        list.sort_by(|a, b| {
            b.is_focused
                .cmp(&a.is_focused)
                .then(b.focused_at.cmp(&a.focused_at))
                .then(a.id.cmp(&b.id))
        });
        if list == self.last_windows {
            return true;
        }
        self.last_windows.clone_from(&list);
        Self::push(events, ShellEvent::WindowsUpdated(list))
    }

    pub(super) fn push(events: &EventSender<ShellEvent>, event: ShellEvent) -> bool {
        match events.send(event) {
            Ok(()) => true,
            Err(err) => {
                debug!(error = %err, "shell event channel closed; stopping niri IPC thread");
                false
            }
        }
    }
}
