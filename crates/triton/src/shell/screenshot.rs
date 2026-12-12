//! The card after a screenshot: when it comes, how long it stays and what its
//! buttons do.

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Instant;

use tracing::warn;
use triton_engine::AppCommand;

use super::{SurfaceId, TritonShell};
use crate::niri::ipc::NiriAction;
use crate::state::{BackendMode, ShellEvent};
use crate::surfaces::screenshot::{SCREENSHOT_HOLD, Shot, ShotDetails, ShotMsg};
use crate::timer::TimerTag;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// What the fake backend says every capture measures.
const SAMPLE: ShotDetails = ShotDetails {
    width: 700,
    height: 480,
    bytes: 640_000,
};

impl TritonShell {
    pub(super) fn screenshot_taken(&mut self, path: Option<PathBuf>, now: Instant) -> Commands {
        let Some(output) = self.resolve_output(None) else {
            return Vec::new();
        };
        let clock = self.state.clock.format_time(now);
        let mut shot = Shot::new(path, output, &clock, now);
        if let Some(path) = shot.path.clone() {
            if self.state.backend == BackendMode::Fake {
                shot.details = Some(SAMPLE);
            } else {
                self.read_screenshot(path, &mut shot);
            }
        }
        self.state.screenshot = Some(shot);
        self.refresh_pictures();
        vec![
            AppCommand::ScheduleTimer {
                tag: TimerTag::ScreenshotHide,
                delay: SCREENSHOT_HOLD,
            },
            AppCommand::RedrawAll,
        ]
    }

    fn read_screenshot(&self, path: PathBuf, shot: &mut Shot) {
        let Some(sender) = self.runtime.event_sender.clone() else {
            shot.details = ShotDetails::read(&path);
            return;
        };
        let spawned = thread::Builder::new()
            .name("triton-screenshot".to_owned())
            .spawn(move || {
                if let Some(details) = ShotDetails::read(&path) {
                    let _ = sender.send(ShellEvent::ScreenshotRead { path, details });
                }
            });
        if let Err(err) = spawned {
            warn!(%err, "failed to read the screenshot");
        }
    }

    pub(super) fn screenshot_read(&mut self, path: &Path, details: ShotDetails) -> Commands {
        match &mut self.state.screenshot {
            Some(shot) if shot.path.as_deref() == Some(path) => {
                shot.details = Some(details);
                vec![AppCommand::RedrawAll]
            }
            _ => Vec::new(),
        }
    }

    /// The pointer resting on the card keeps it.
    pub(super) fn hold_screenshot(&mut self, held: bool, now: Instant) -> Commands {
        let Some(shot) = self.state.screenshot.as_mut().filter(|s| s.open) else {
            return Vec::new();
        };
        let tag = TimerTag::ScreenshotHide;
        let timer = if held {
            shot.hold(now);
            AppCommand::PauseTimer(tag)
        } else {
            shot.release(now);
            AppCommand::ResumeTimer(tag)
        };
        vec![timer, AppCommand::RedrawAll]
    }

    pub(super) fn hide_screenshot(&mut self) -> Commands {
        let Some(shot) = self.state.screenshot.as_mut().filter(|s| s.open) else {
            return Vec::new();
        };
        shot.open = false;
        vec![
            AppCommand::CancelTimer(TimerTag::ScreenshotHide),
            AppCommand::RedrawAll,
        ]
    }

    pub(super) fn update_screenshot(&mut self, msg: ShotMsg) -> Commands {
        let path = self.state.screenshot.as_ref().and_then(|s| s.path.clone());
        if let Some(path) = path {
            match msg {
                ShotMsg::Open => self.open_path(&path),
                ShotMsg::ShowFolder => {
                    if let Some(folder) = path.parent() {
                        self.open_path(folder);
                    }
                }
                ShotMsg::Delete => self.delete_screenshot(path),
                ShotMsg::Close => {}
            }
        }
        self.hide_screenshot()
    }

    fn open_path(&mut self, path: &Path) {
        self.niri_action(NiriAction::Spawn(vec![
            "xdg-open".to_owned(),
            path.display().to_string(),
        ]));
    }

    fn delete_screenshot(&self, path: PathBuf) {
        if self.state.backend != BackendMode::RealServices {
            return;
        }
        let events = self.runtime.event_sender.clone();
        let remove = move || {
            if let Err(err) = std::fs::remove_file(&path) {
                warn!(path = %path.display(), %err, "failed to delete the screenshot");
                if let Some(events) = events {
                    let _ = events.send(ShellEvent::NotSaved("Could not delete the screenshot"));
                }
            }
        };
        if let Err(err) = thread::Builder::new()
            .name("triton-delete".to_owned())
            .spawn(remove)
        {
            warn!(%err, "failed to delete the screenshot");
        }
    }
}
