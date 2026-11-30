//! `triton msg` commands.

use std::time::Instant;

use triton_design::color::Variant;
use triton_engine::AppCommand;
use triton_services::{Command, MediaAction, SessionAction};

use super::{SurfaceId, TritonShell};
use crate::ipc::{
    BarCommand, DndCommand, IpcCommand, IpcResponse, LevelKey, MediaKey, OsdCommand, PanelCommand,
    ThemeCommand,
};
use crate::osd::OsdPayload;
use crate::panel::PanelKind;
use crate::settings::Page;
use crate::state::{BarMode, ShellEvent, variant_as_str};

type Reply = (IpcResponse, Vec<AppCommand<SurfaceId>>);

/// What one press of a volume or brightness key changes, in percent.
const KEY_STEP: u8 = 5;

fn stepped(level: u8, key: LevelKey) -> u8 {
    match key {
        LevelKey::Up => level.saturating_add(KEY_STEP).min(100),
        LevelKey::Down => level.saturating_sub(KEY_STEP),
        LevelKey::Set { value } => value.min(100),
        LevelKey::Mute => level,
    }
}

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
            IpcCommand::Volume { action } => self.ipc_volume(action, now),
            IpcCommand::Brightness { action } => self.ipc_brightness(action, now),
            IpcCommand::MicMute => self.ipc_mic_mute(now),
            IpcCommand::Switcher { step } => {
                let cmds = self.switcher_step(step, now);
                (IpcResponse::ok("switching"), cmds)
            }
            IpcCommand::Settings { page } => self.ipc_settings(page.as_deref(), now),
            IpcCommand::Lock => {
                let cmds = self.send(Command::Session(SessionAction::Lock), now);
                (IpcResponse::ok("locking"), cmds)
            }
            IpcCommand::Panel {
                panel,
                action,
                output,
            } => self.ipc_panel(panel, action, output, now),
            IpcCommand::Quit => (IpcResponse::ok("shutting down"), vec![AppCommand::Quit]),
        }
    }

    fn ipc_settings(&mut self, name: Option<&str>, now: Instant) -> Reply {
        let page = name.map(|name| Page::from_name(name).ok_or(name));
        match page.transpose() {
            Ok(page) => {
                let cmds = self.open_settings(page, now);
                (IpcResponse::ok("settings open"), cmds)
            }
            Err(name) => (
                IpcResponse::error(format!("no settings page called {name}")),
                Vec::new(),
            ),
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

    pub(super) fn ipc_volume(&mut self, key: LevelKey, now: Instant) -> Reply {
        let audio = &self.state.system.audio;
        if !audio.available {
            return (IpcResponse::error("no audio service"), Vec::new());
        }
        let (level, muted) = (audio.volume, audio.muted);
        let (level, muted) = match key {
            LevelKey::Mute => (level, !muted),
            // Turning it up is asking to hear it.
            LevelKey::Up => (stepped(level, key), false),
            _ => (stepped(level, key), muted),
        };
        let mut cmds = Vec::new();
        if muted != self.state.system.audio.muted {
            cmds.extend(self.send(Command::SetMuted(muted), now));
        }
        if level != self.state.system.audio.volume {
            cmds.extend(self.send(Command::SetVolume(level), now));
        }
        // Shown even when nothing changed, at either end of the range.
        let osd = OsdPayload::Volume {
            level: f32::from(level) / 100.0,
            muted,
        };
        cmds.extend(self.show_osd(osd, None));
        let word = if muted { ", muted" } else { "" };
        (IpcResponse::ok(format!("volume {level}%{word}")), cmds)
    }

    fn ipc_brightness(&mut self, key: LevelKey, now: Instant) -> Reply {
        let Some(level) = self.state.system.brightness else {
            return (IpcResponse::error("no backlight"), Vec::new());
        };
        // A key never turns the screen off altogether.
        let next = stepped(level, key).max(1);
        let mut cmds = Vec::new();
        if next != level {
            cmds.extend(self.send(Command::SetBrightness(next), now));
        }
        let osd = OsdPayload::Brightness {
            level: f32::from(next) / 100.0,
        };
        cmds.extend(self.show_osd(osd, None));
        (IpcResponse::ok(format!("brightness {next}%")), cmds)
    }

    fn ipc_mic_mute(&mut self, now: Instant) -> Reply {
        let audio = &self.state.system.audio;
        if !audio.available {
            return (IpcResponse::error("no audio service"), Vec::new());
        }
        let muted = !audio.mic_muted;
        let mut cmds = self.send(Command::SetMicMuted(muted), now);
        cmds.extend(self.show_osd(OsdPayload::Mic { muted }, None));
        let word = if muted { "muted" } else { "live" };
        (IpcResponse::ok(format!("microphone {word}")), cmds)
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
