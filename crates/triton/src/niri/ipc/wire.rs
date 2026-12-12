//! niri IPC wire-protocol subset (niri-ipc is GPL-3.0, so the few types we
//! need are declared here; shapes match niri 26.04's serde serialization).

use serde::{Deserialize, Serialize};

use crate::displays::{Display, SCALE_UNIT, Setup, Transform};

/// Request sent to niri, one JSON line per request.
#[derive(Debug, Serialize)]
pub enum Request {
    Outputs,
    EventStream,
    Action(Action),
    /// Change a screen's setup until the config is next loaded.
    Output {
        output: String,
        action: OutputAction,
    },
}

/// `ipc::OutputAction`, as far as Settings goes.
#[derive(Debug, Serialize)]
pub enum OutputAction {
    Off,
    On,
    Mode { mode: ModeToSet },
    Scale { scale: ScaleToSet },
    Transform { transform: &'static str },
    Position { position: PositionToSet },
    Vrr { vrr: VrrToSet },
}

#[derive(Debug, Serialize)]
pub enum ModeToSet {
    Specific(ConfiguredMode),
}

#[derive(Debug, Serialize)]
pub struct ConfiguredMode {
    pub width: u16,
    pub height: u16,
    pub refresh: Option<f64>,
}

#[derive(Debug, Serialize)]
pub enum ScaleToSet {
    Specific(f64),
}

#[derive(Debug, Serialize)]
pub enum PositionToSet {
    Specific(ConfiguredPosition),
}

#[derive(Debug, Serialize)]
pub struct ConfiguredPosition {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Serialize)]
pub struct VrrToSet {
    pub vrr: bool,
    pub on_demand: bool,
}

/// Compositor action subset triton dispatches.
#[derive(Debug, Serialize)]
pub enum Action {
    FocusWorkspaceDown {},
    FocusWorkspaceUp {},
    FocusWorkspace {
        reference: WorkspaceRef,
    },
    FocusWorkspacePrevious {},
    FocusWindow {
        id: u64,
    },
    ToggleWindowFloating {
        id: Option<u64>,
    },
    CloseWindow {
        id: Option<u64>,
    },
    Spawn {
        command: Vec<String>,
    },
    Quit {
        skip_confirmation: bool,
    },
    ToggleOverview {},
    PowerOffMonitors {},
    StopCast {
        session_id: u64,
    },
    /// `layout` is `ipc::LayoutSwitchTarget`.
    SwitchLayout {
        layout: &'static str,
    },
    SetWorkspaceName {
        name: String,
        workspace: Option<WorkspaceRef>,
    },
    UnsetWorkspaceName {
        reference: Option<WorkspaceRef>,
    },
}

/// `ipc::WorkspaceReferenceArg` (only `Id` is needed today).
#[derive(Debug, Serialize)]
pub enum WorkspaceRef {
    Id(u64),
}

/// `ipc::Output` (fields triton does not need are ignored).
#[derive(Debug, Deserialize)]
pub struct Output {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub make: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub serial: Option<String>,
    #[serde(default)]
    pub modes: Vec<Mode>,
    #[serde(default)]
    pub current_mode: Option<usize>,
    #[serde(default)]
    pub vrr_supported: bool,
    #[serde(default)]
    pub vrr_enabled: bool,
    #[serde(default)]
    pub logical: Option<LogicalOutput>,
}

/// `ipc::Mode`.
#[derive(Debug, Deserialize)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub refresh_rate: u32,
    #[serde(default)]
    pub is_preferred: bool,
}

/// `ipc::LogicalOutput`.
#[derive(Debug, Deserialize)]
pub struct LogicalOutput {
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default)]
    pub scale: Option<f64>,
    #[serde(default)]
    pub transform: Option<String>,
}

impl Output {
    /// A screen that is off is offered at its preferred mode, unscaled.
    pub fn into_display(self) -> Display {
        let mode = |m: &Mode| crate::displays::Mode {
            width: m.width,
            height: m.height,
            refresh: m.refresh_rate,
        };
        let current = self
            .current_mode
            .and_then(|i| self.modes.get(i))
            .or_else(|| self.modes.iter().find(|m| m.is_preferred))
            .or_else(|| self.modes.first())
            .map(mode)
            .unwrap_or_default();
        let logical = self.logical.as_ref();
        let setup = Setup {
            on: logical.is_some(),
            mode: current,
            scale: logical
                .and_then(|l| l.scale)
                .map_or(SCALE_UNIT, |s| (s * f64::from(SCALE_UNIT)).round() as u32),
            transform: logical
                .and_then(|l| l.transform.as_deref())
                .map_or_else(Default::default, Transform::from_ipc),
            x: logical.map_or(0, |l| l.x),
            y: logical.map_or(0, |l| l.y),
            vrr: self.vrr_enabled,
        };
        Display {
            modes: self.modes.iter().map(mode).collect(),
            name: self.name,
            make: self.make,
            model: self.model,
            serial: self.serial,
            vrr_supported: self.vrr_supported,
            setup,
        }
    }
}

/// `ipc::Workspace`.
#[derive(Debug, Clone, Deserialize)]
pub struct Workspace {
    pub id: u64,
    pub idx: u8,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub is_urgent: bool,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub is_focused: bool,
    #[serde(default)]
    pub active_window_id: Option<u64>,
}

/// `ipc::Timestamp`: time since an arbitrary monotonic start.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Timestamp {
    pub secs: u64,
    pub nanos: u32,
}

/// `ipc::KeyboardLayouts`.
#[derive(Debug, Deserialize)]
pub struct KeyboardLayouts {
    pub names: Vec<String>,
    pub current_idx: u8,
}

/// `ipc::Window` (`pid` ignored).
#[derive(Debug, Clone, Deserialize)]
pub struct Window {
    pub id: u64,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<u64>,
    #[serde(default)]
    pub is_focused: bool,
    #[serde(default)]
    pub is_urgent: bool,
    #[serde(default)]
    pub is_floating: bool,
    #[serde(default)]
    pub focus_timestamp: Option<Timestamp>,
    pub layout: WindowLayout,
}

/// `ipc::WindowLayout` — triton only needs `tile_size` for the
/// fullscreen approximation; niri's other layout fields are skipped by
/// serde during deserialization.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct WindowLayout {
    pub tile_size: (f64, f64),
    #[serde(default)]
    pub tile_pos_in_workspace_view: Option<(f64, f64)>,
}

/// `ipc::Event` — every variant niri 26.04 emits, so known events
/// never hit the unknown-line debug path. Variants triton ignores carry
/// `serde_json::Value` payloads.
#[derive(Debug, Deserialize)]
pub enum Event {
    WorkspacesChanged {
        workspaces: Vec<Workspace>,
    },
    WorkspaceUrgencyChanged {
        id: u64,
        urgent: bool,
    },
    WorkspaceActivated {
        id: u64,
        focused: bool,
    },
    WorkspaceActiveWindowChanged {
        workspace_id: u64,
        active_window_id: Option<u64>,
    },
    WindowsChanged {
        windows: Vec<Window>,
    },
    WindowOpenedOrChanged {
        window: Window,
    },
    WindowClosed {
        id: u64,
    },
    WindowFocusChanged {
        id: Option<u64>,
    },
    WindowFocusTimestampChanged {
        id: u64,
        focus_timestamp: Option<Timestamp>,
    },
    WindowUrgencyChanged {
        id: u64,
        urgent: bool,
    },
    WindowLayoutsChanged {
        changes: Vec<(u64, WindowLayout)>,
    },
    KeyboardLayoutsChanged {
        keyboard_layouts: KeyboardLayouts,
    },
    KeyboardLayoutSwitched {
        idx: u8,
    },
    OverviewOpenedOrClosed {
        is_open: bool,
    },
    ConfigLoaded {
        failed: bool,
    },
    ScreenshotCaptured {
        path: Option<String>,
    },
    CastsChanged {
        casts: Vec<Cast>,
    },
    CastStartedOrChanged {
        cast: Cast,
    },
    CastStopped {
        stream_id: u64,
    },
}

/// `ipc::Cast` (the target is not shown).
#[derive(Debug, Deserialize)]
pub struct Cast {
    pub stream_id: u64,
    pub session_id: u64,
    pub kind: String,
}

impl Cast {
    pub fn known(&self) -> crate::state::ScreenCast {
        crate::state::ScreenCast {
            stream_id: self.stream_id,
            session_id: self.session_id,
            stoppable: self.kind == "PipeWire",
        }
    }
}
