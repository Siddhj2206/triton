//! Triton desktop shell daemon library.
//!
//! Single-process `ShellApp` host (`TritonShell`) with declarative
//! `(SurfaceRole, OutputName)` surface reconciliation, typed `ShellEvent`s,
//! `triton msg` Unix-socket IPC, and CLI parsing.
//!
//! Builds surfaces from `triton-kit` components and engine layout, with design values from
//! `triton-design`.

#![forbid(unsafe_code)]

pub mod accessibility;
mod alert;
pub mod clock;
pub mod crash;
pub mod display_profiles;
pub mod doctor;
pub mod housekeeping;
pub mod init;
mod ipc;
mod keys;
mod locale;
pub mod media;
pub mod metric;
pub mod migrate;
pub mod monitor;
mod pictures;
mod presence;
mod shell;
pub mod sounds;
mod timer;
mod weather;

pub mod cli;
pub mod displays;
pub mod headless;
pub mod keyboard;
pub mod niri;
pub mod notice_apps;
pub mod pointer;
pub mod prefs;
pub mod schedule;
pub mod session;
pub mod settings;
pub mod state;
pub mod surfaces;
pub mod system_monitor;
pub mod theme;
pub(crate) mod util;
pub mod worst_case;
mod writer;

pub use cli::{CliCommand, DaemonArgs, MsgArgs, parse_args};
pub use headless::HeadlessArgs;
pub use ipc::{IpcCommand, IpcError, IpcResponse, IpcServer, resolve_socket_path, send_command};
pub use niri::ipc::NiriIpc;
pub use shell::{ShellMessage, SurfaceId, TritonShell};
pub use state::{BackendMode, ShellEvent};
pub use theme::pipeline::ThemeSyncConfig;
pub use timer::TimerTag;

/// What the integration tests in `tests/` reach into beside the shell's own
/// interface above. Nothing else should use it.
#[doc(hidden)]
pub mod testing {
    pub use crate::ipc::{
        BarCommand, LevelKey, MediaKey, PanelCommand, SwitchCommand, ThemeCommand,
    };
    pub use crate::keys::KeyPress;
    pub use crate::media::MediaMsg;
    pub use crate::niri::ipc::NiriAction;
    pub use crate::state::{
        BarMode, FocusedWindow, OutputKey, ScreenCast, ShellStatusSnapshot, SurfaceRole,
        WindowInfo, WorkspaceInfo,
    };
    pub use crate::surfaces::notifications::TOAST_TIMEOUT;
    pub use crate::surfaces::notifications::card::NotifyMsg;
    pub use crate::surfaces::osd::{OsdPayload, Switch};
    pub use crate::surfaces::panel::auth::AuthMsg;
    pub use crate::surfaces::panel::centre::{CentreMsg, CentreView};
    pub use crate::surfaces::panel::clipboard::{ClipFilter, ClipMsg};
    pub use crate::surfaces::panel::keep_display::TrialMsg;
    pub use crate::surfaces::panel::launcher::Scope;
    pub use crate::surfaces::panel::quick_settings::{Page, QsMessage};
    pub use crate::surfaces::panel::rename::RenameMsg;
    pub use crate::surfaces::panel::stats::StatsMsg;
    pub use crate::surfaces::panel::{Panel, PanelKind, PanelView};
    pub use crate::surfaces::preview::{PREVIEW_DWELL, PREVIEW_LINGER, PreviewMsg};
    pub use crate::surfaces::screenshot::{SCREENSHOT_HOLD, ShotMsg};
    pub use crate::surfaces::switcher::{SwitcherMsg, SwitcherStep};
    pub use crate::system_monitor::{MonitorMsg, Page as MonitorPage};
    pub use crate::theme::pipeline::{
        color_scheme, extract_scheme, extract_source_color, render_gtk3_css, render_gtk4_css,
        scheme_from_seed, sync_config_files, write_gtk_css,
    };
    pub use crate::theme::wallpaper::{
        BRIGHT_BACKDROP_THRESHOLD, WallpaperImage, mean_relative_luminance,
    };
}
