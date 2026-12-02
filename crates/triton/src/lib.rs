//! Triton desktop shell daemon library.
//!
//! Single-process `ShellApp` host (`TritonShell`) with declarative
//! `(SurfaceRole, OutputName)` surface reconciliation, typed `ShellEvent`s,
//! `triton msg` Unix-socket IPC, and CLI parsing.
//!
//! Builds surfaces from `triton-kit` components and engine layout, with design values from
//! `triton-design` (ADR-0006, ADR-0008).

#![forbid(unsafe_code)]

pub mod accessibility;
mod alert;
mod backdrop;
pub mod bar_layout;
mod calc;
pub mod clock;
pub mod crash;
mod display_label;
pub mod display_profiles;
pub mod doctor;
mod fs_util;
mod fuzzy;
mod history;
pub mod housekeeping;
mod ipc;
mod keys;
mod locale;
pub mod lock;
pub mod locker;
mod media;
pub mod monitor;
mod month;
mod niri_files;
mod niri_ipc;
mod notifications;
mod osd;
mod passwd;
mod pictures;
mod presence;
mod preview;
mod qr;
pub mod ready;
mod run;
mod screenshot;
mod shell;
mod signin;
pub mod sounds;
mod timer;
mod wallpaper;
mod weather;

pub mod bar;
pub mod cli;
pub mod displays;
pub mod greeter;
pub mod headless;
pub mod keyboard;
pub mod niri_config;
pub mod niri_input;
pub mod niri_layout;
pub mod notice_apps;
pub mod panel;
pub mod pointer;
pub mod prefs;
pub mod schedule;
pub mod settings;
pub mod shortcuts;
pub mod state;
pub mod switcher;
pub mod system_monitor;
mod theme_apps;
pub mod theme_pipeline;
mod themes;
mod wallpaper_library;

pub use cli::{CliCommand, DaemonArgs, MsgArgs, parse_args};
pub use headless::HeadlessArgs;
pub use ipc::{
    BarCommand, IpcCommand, IpcError, IpcResponse, IpcServer, LevelKey, MediaKey, PanelCommand,
    SwitchCommand, ThemeCommand, resolve_socket_path, send_command,
};
pub use keys::KeyPress;
pub use locale::Measure;
pub use media::{Media, MediaMsg, PAUSE_FADE};
pub use niri_ipc::{NiriAction, NiriIpc, NiriIpcError};
pub use notifications::card::NotifyMsg;
pub use notifications::{Inbox, TOAST_TIMEOUT, VISIBLE_TOASTS};
pub use osd::{OsdPayload, PowerMode, Switch};
pub use panel::auth::AuthMsg;
pub use panel::centre::{CentreMsg, CentreView};
pub use panel::clipboard::{ClipFilter, ClipMsg};
pub use panel::keep_display::TrialMsg;
pub use panel::launcher::{LauncherMsg, Scope};
pub use panel::power::{COUNTDOWN as POWER_COUNTDOWN, Greeting, PowerMsg};
pub use panel::quick_settings::{Page, QsMessage};
pub use panel::rename::RenameMsg;
pub use panel::stats::StatsMsg;
pub use panel::tray::TrayMsg;
pub use panel::wallpapers::WallpaperMsg;
pub use panel::{Panel, PanelKind, PanelView};
pub use pictures::{Decoded, PictureKey};
pub use preview::{PREVIEW_DWELL, PREVIEW_LINGER, Preview, PreviewMsg};
pub use screenshot::{SCREENSHOT_HOLD, Shot, ShotDetails, ShotMsg};
pub use shell::REVERT_AFTER as DISPLAY_REVERT_AFTER;
pub use shell::{ShellMessage, SurfaceId, TritonShell};
pub use state::{
    BackendMode, BarMode, FocusedWindow, NetworkGlyph, OutputKey, ScreenCast, ShellEvent,
    ShellStatusSnapshot, StatusSummary, SurfaceRole, WindowInfo, WorkspaceInfo,
};
pub use switcher::{Switcher, SwitcherMsg, SwitcherStep};
pub use system_monitor::{MonitorMsg, Page as MonitorPage};
pub use theme_pipeline::{
    ThemeSyncConfig, apply_gsettings, extract_scheme, extract_source_color,
    gsettings_color_scheme_args, render_gtk3_css, render_gtk4_css, scheme_from_seed,
    sync_config_files, write_gtk_css,
};
pub use timer::{NextMinute, TimerTag};
pub use wallpaper::{BRIGHT_BACKDROP_THRESHOLD, WallpaperImage, mean_relative_luminance};
pub use wallpaper_library::{Choice as WallpaperChoice, Folder as WallpaperFolder, Wallpaper};
