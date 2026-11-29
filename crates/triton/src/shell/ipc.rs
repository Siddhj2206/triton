//! `triton msg` commands.

use std::time::Instant;

use triton_design::color::Variant;
use triton_engine::AppCommand;
use triton_services::MediaAction;

use super::{SurfaceId, TritonShell};
use crate::ipc::{
    BarCommand, DndCommand, IpcCommand, IpcResponse, MediaKey, OsdCommand, PanelCommand,
    ThemeCommand,
};
use crate::panel::PanelKind;
use crate::state::{BarMode, ShellEvent, variant_as_str};

type Reply = (IpcResponse, Vec<AppCommand<SurfaceId>>);

impl TritonShell {
    pub(super) fn handle_ipc_command(&mut self, command: IpcCommand, now: Instant) -> Reply {
        match command {
            IpcCommand::Status => self.ipc_status(),
            IpcCommand::Bar { action } => self.ipc_bar(action, now),
            IpcCommand::Osd { action } => self.ipc_osd(action, now),
            IpcCommand::Wallpaper { path, output } => {
                let display = path.display().to_string();
                let cmds = self.handle_event(ShellEvent::SetWallpaper { path, output }, now);
                (
                    IpcResponse::ok(format!("wallpaper updated: {display}")),
                    cmds,
                )
            }
            IpcCommand::Theme { action } => self.ipc_theme(action, now),
            IpcCommand::Dnd { action } => self.ipc_dnd(action, now),
            IpcCommand::Media { action } => self.ipc_media(action, now),
            IpcCommand::Panel {
                panel,
                action,
                output,
            } => self.ipc_panel(panel, action, output, now),
            IpcCommand::Quit => (IpcResponse::ok("shutting down"), vec![AppCommand::Quit]),
        }
    }

    fn ipc_status(&self) -> Reply {
        let response = match serde_json::to_value(self.status_snapshot()) {
            Ok(data) => IpcResponse::ok_data(data),
            Err(err) => IpcResponse::error(format!("failed to serialize status: {err}")),
        };
        (response, Vec::new())
    }

    fn ipc_bar(&mut self, action: BarCommand, now: Instant) -> Reply {
        let event = match action {
            BarCommand::Autohide => ShellEvent::SetBarMode(BarMode::Autohide),
            BarCommand::Pinned => ShellEvent::SetBarMode(BarMode::Pinned),
            BarCommand::Hidden => ShellEvent::SetBarMode(BarMode::Hidden),
            BarCommand::Toggle => ShellEvent::ToggleBarHidden,
        };
        let cmds = self.handle_event(event, now);
        let mode = self.state.bar_mode;
        (IpcResponse::ok(format!("bar mode set to {mode:?}")), cmds)
    }

    fn ipc_osd(&mut self, action: OsdCommand, now: Instant) -> Reply {
        match action {
            OsdCommand::Show { payload, output } => {
                let cmds = self.handle_event(ShellEvent::ShowOsd { payload, output }, now);
                let response = if self.state.osd.is_some() {
                    IpcResponse::ok("osd shown")
                } else {
                    IpcResponse::error("no connected output for osd")
                };
                (response, cmds)
            }
            OsdCommand::Hide => {
                let cmds = self.handle_event(ShellEvent::HideOsd, now);
                (IpcResponse::ok("osd hidden"), cmds)
            }
        }
    }

    fn ipc_theme(&mut self, action: ThemeCommand, now: Instant) -> Reply {
        let variant = match action {
            ThemeCommand::Dark => Variant::Dark,
            ThemeCommand::Light => Variant::Light,
            ThemeCommand::ToggleVariant => match self.state.theme.variant {
                Variant::Dark => Variant::Light,
                Variant::Light => Variant::Dark,
            },
            ThemeCommand::ReduceMotion { enabled } => {
                let cmds = self.handle_event(ShellEvent::SetReduceMotion(enabled), now);
                return (IpcResponse::ok(format!("reduce_motion={enabled}")), cmds);
            }
        };
        let cmds = self.handle_event(
            ShellEvent::ApplyTheme {
                scheme: None,
                variant: Some(variant),
                mean_luminance: None,
            },
            now,
        );
        (
            IpcResponse::ok(format!("theme set to {}", variant_as_str(variant))),
            cmds,
        )
    }

    fn ipc_media(&mut self, key: MediaKey, now: Instant) -> Reply {
        let action = match key {
            MediaKey::PlayPause => MediaAction::PlayPause,
            MediaKey::Next => MediaAction::Next,
            MediaKey::Previous => MediaAction::Previous,
        };
        match self.media_key(action, now) {
            Some(cmds) => (IpcResponse::ok("sent to the player"), cmds),
            None => (IpcResponse::error("no media player"), Vec::new()),
        }
    }

    fn ipc_dnd(&mut self, action: DndCommand, now: Instant) -> Reply {
        let dnd = match action {
            DndCommand::On => true,
            DndCommand::Off => false,
            DndCommand::Toggle => !self.state.inbox.dnd,
        };
        let cmds = self.set_dnd(dnd, now);
        let word = if dnd { "on" } else { "off" };
        (IpcResponse::ok(format!("do not disturb {word}")), cmds)
    }

    fn ipc_panel(
        &mut self,
        kind: PanelKind,
        action: PanelCommand,
        output: Option<String>,
        now: Instant,
    ) -> Reply {
        let cmds = self.panel_command(kind, action, output, now);
        let open = self
            .state
            .panel
            .as_ref()
            .is_some_and(|p| p.kind() == kind && p.is_open());
        let word = if open { "open" } else { "closed" };
        (
            IpcResponse::ok(format!("{} {word}", kind.as_str().replace('-', " "))),
            cmds,
        )
    }
}
