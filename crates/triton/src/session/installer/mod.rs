//! `triton installer`: Mercury's Live ISO installer window.
//!
//! Runs as a normal xdg-shell desktop window inside the live Mercury session
//! and drives `/usr/libexec/mercury/mercury-install --json` through
//! `triton_services::mercury`. Supports `--mock` to exercise the complete
//! 3-step flow locally without touching real disks.

mod view;

use std::collections::VecDeque;
use std::thread;
use std::time::{Duration, Instant};

use thiserror::Error;
use triton_engine::{
    AppCommand, Element, EngineError, EventSender, Key, NodeKey, ShellApp, SurfaceSpec,
    ViewContext, WindowSpec, event_channel, run_with_events,
};
use triton_kit::{TextInputState, Theme};
use triton_services::Secret;
use triton_services::fake::mercury::{mock_disks, mock_install_stages};
use triton_services::mercury::{self, DiskInfo, InstallEvent, InstallRequest};

use crate::keys::KeyPress;
use crate::session::setup::{self, PowerAction};

/// Desktop-file id of the installer window, for window rules and launcher matching.
pub const APP_ID: &str = "org.triton.Installer";
pub(crate) const WINDOW_SIZE: (u32, u32) = (1040, 680);
const MIN_WINDOW_SIZE: (u32, u32) = (720, 520);
const MIN_PASSPHRASE_LEN: usize = 4;

#[derive(Debug, Clone, Default, PartialEq, Eq, clap::Args)]
pub struct InstallerOptions {
    /// Use simulated disks and a dry-run install without touching real storage.
    #[arg(long)]
    pub mock: bool,
}

#[derive(Debug, Error)]
pub enum InstallerError {
    #[error(transparent)]
    Engine(#[from] EngineError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Disk,
    Encryption,
    Progress,
    Complete {
        disk: String,
        encrypted: bool,
        wifi_profiles_copied: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusField {
    Hostname,
    Passphrase,
    Confirm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallerMsg {
    Key(KeyPress),
    HostnameKey(KeyPress),
    PassphraseKey(KeyPress),
    ConfirmKey(KeyPress),
    SelectDisk(usize),
    RefreshDisks,
    ToggleEncrypt,
    ToggleConfirmErase,
    ToggleReveal,
    Back,
    Next,
    StartInstall,
    Close,
    Restart,
}

#[derive(Debug)]
pub enum InstallerEvent {
    DisksLoaded(Result<Vec<DiskInfo>, String>),
    InstallProgress(InstallEvent),
    InstallFinished(Result<(), String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MockTick;

type Commands = Vec<AppCommand<u32, MockTick>>;
type DiskLoader = Box<dyn FnMut()>;
type InstallRunner = Box<dyn FnMut(InstallRequest)>;

pub struct InstallerApp {
    pub(super) mock: bool,
    pub(super) os_name: String,
    pub(super) step: Step,
    pub(super) disks: Vec<DiskInfo>,
    pub(super) selected_disk: Option<usize>,
    pub(super) loading_disks: bool,
    pub(super) hostname: TextInputState,
    pub(super) encrypt: bool,
    pub(super) confirm_erase: bool,
    pub(super) passphrase: TextInputState,
    pub(super) confirm: TextInputState,
    pub(super) revealed: bool,
    pub(super) focus: FocusField,
    pub(super) stage: String,
    pub(super) percent: u8,
    pub(super) status_message: String,
    pub(super) installing: bool,
    mock_queue: VecDeque<InstallEvent>,
    pub(super) error: Option<String>,
    pub(super) theme: Theme,
    load_disks: DiskLoader,
    run_install: InstallRunner,
}

impl std::fmt::Debug for InstallerApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstallerApp")
            .field("mock", &self.mock)
            .field("step", &self.step)
            .field("disks", &self.disks.len())
            .field("encrypt", &self.encrypt)
            .finish_non_exhaustive()
    }
}

pub(super) fn hostname_key() -> NodeKey {
    NodeKey::named("installer-hostname")
}

pub(super) fn passphrase_key() -> NodeKey {
    NodeKey::named("installer-passphrase")
}

pub(super) fn confirm_key() -> NodeKey {
    NodeKey::named("installer-confirm")
}

impl InstallerApp {
    pub fn new(mock: bool, load_disks: DiskLoader, run_install: InstallRunner) -> Self {
        let theme = setup::load_theme();
        Self {
            mock,
            os_name: setup::os_name(mock),
            step: Step::Disk,
            disks: Vec::new(),
            selected_disk: None,
            loading_disks: true,
            hostname: TextInputState::new("mercury"),
            encrypt: false,
            confirm_erase: false,
            passphrase: TextInputState::new(""),
            confirm: TextInputState::new(""),
            revealed: false,
            focus: FocusField::Hostname,
            stage: String::new(),
            percent: 0,
            status_message: "Preparing installation…".to_owned(),
            installing: false,
            mock_queue: VecDeque::new(),
            error: None,
            theme,
            load_disks,
            run_install,
        }
    }

    /// Pre-populated sample for headless snapshots (`--snap --surface installer`).
    pub fn sample() -> Self {
        Self::sample_at(None)
    }

    /// Pre-populated sample at a specific step (`disk`, `encryption`, `progress`,
    /// or `complete`) for multi-step visual verification.
    pub fn sample_at(step: Option<&str>) -> Self {
        let mut app = Self::new(true, Box::new(|| {}), Box::new(|_| {}));
        app.disks = mock_disks();
        app.selected_disk = Some(0);
        app.loading_disks = false;
        match step {
            Some("encryption") => {
                app.step = Step::Encryption;
                app.encrypt = true;
                app.passphrase = TextInputState::new("correct-horse-9");
                app.confirm = TextInputState::new("correct-horse-9");
            }
            Some("progress") => {
                app.step = Step::Progress;
                app.encrypt = true;
                app.installing = true;
                app.stage = "install".to_owned();
                app.percent = 50;
                app.status_message = "Installing the Mercury image".to_owned();
            }
            Some("complete") => {
                app.encrypt = true;
                app.percent = 100;
                app.step = Step::Complete {
                    disk: "/dev/nvme0n1".to_owned(),
                    encrypted: true,
                    wifi_profiles_copied: 1,
                };
            }
            _ => {}
        }
        app
    }

    pub fn selected(&self) -> Option<&DiskInfo> {
        self.selected_disk.and_then(|idx| self.disks.get(idx))
    }

    pub fn hostname_valid(&self) -> bool {
        let h = self.hostname.value.trim();
        if h.is_empty() {
            return true;
        }
        h.len() <= 63
            && !h.starts_with('-')
            && !h.ends_with('-')
            && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }

    pub fn passphrase_issue(&self) -> Option<&'static str> {
        if !self.encrypt {
            return None;
        }
        if self.passphrase.value.len() < MIN_PASSPHRASE_LEN {
            return Some("Passphrase must be at least 4 characters.");
        }
        if self.passphrase.value.ends_with('\r') {
            return Some("Passphrase cannot end with a carriage return.");
        }
        if self.passphrase.value != self.confirm.value {
            return Some("Passphrases do not match.");
        }
        None
    }

    pub fn can_continue_disk(&self) -> bool {
        !self.loading_disks && self.selected().is_some() && self.hostname_valid()
    }

    pub fn can_start_install(&self) -> bool {
        self.selected().is_some()
            && self.hostname_valid()
            && self.passphrase_issue().is_none()
            && self.confirm_erase
    }

    fn focus_cmd(&self) -> Commands {
        let target = match self.step {
            Step::Disk => Some(hostname_key()),
            Step::Encryption if self.encrypt => Some(match self.focus {
                FocusField::Confirm => confirm_key(),
                _ => passphrase_key(),
            }),
            _ => None,
        };
        target.map_or_else(Vec::new, |key| vec![AppCommand::Focus(0, key)])
    }

    fn begin_install(&mut self) -> Commands {
        let Some(disk) = self.selected().cloned() else {
            return Vec::new();
        };
        if let Some(issue) = self.passphrase_issue() {
            self.error = Some(issue.to_owned());
            return Vec::new();
        }
        let trimmed = self.hostname.value.trim();
        let hostname = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
        let passphrase = if self.encrypt {
            Some(Secret::new(self.passphrase.value.clone()))
        } else {
            None
        };
        self.error = None;
        self.step = Step::Progress;
        self.installing = true;
        self.stage = "prepare".to_owned();
        self.percent = 0;
        self.status_message = format!("Starting installation on {}…", disk.path);
        if self.mock {
            self.mock_queue = mock_install_stages()
                .into_iter()
                .filter(|ev| {
                    self.encrypt
                        || !matches!(ev, InstallEvent::Stage { stage, .. } if stage == "encrypt")
                })
                .map(|ev| match ev {
                    InstallEvent::Stage {
                        stage,
                        percent,
                        message: _,
                    } if stage == "partition" => InstallEvent::Stage {
                        stage,
                        percent,
                        message: format!("Partitioning {}", disk.path),
                    },
                    InstallEvent::Complete {
                        wifi_profiles_copied,
                        ..
                    } => InstallEvent::Complete {
                        disk: disk.path.clone(),
                        encrypted: self.encrypt,
                        wifi_profiles_copied,
                    },
                    other => other,
                })
                .collect();
            return vec![AppCommand::ScheduleTimer {
                tag: MockTick,
                delay: Duration::from_millis(320),
            }];
        }
        (self.run_install)(InstallRequest {
            disk: disk.path,
            hostname,
            encrypt: self.encrypt,
            passphrase,
        });
        Vec::new()
    }

    pub fn handle_event(&mut self, event: InstallerEvent, _now: Instant) -> Commands {
        match event {
            InstallerEvent::DisksLoaded(Ok(disks)) => {
                self.loading_disks = false;
                self.error = None;
                self.disks = disks;
                if self.disks.is_empty() {
                    self.selected_disk = None;
                } else if self.selected_disk.is_none_or(|i| i >= self.disks.len()) {
                    self.selected_disk = Some(0);
                }
            }
            InstallerEvent::DisksLoaded(Err(err)) => {
                self.loading_disks = false;
                self.error = Some(err);
            }
            InstallerEvent::InstallProgress(ev) => match ev {
                InstallEvent::Stage {
                    stage,
                    percent,
                    message,
                } => {
                    self.stage = stage;
                    self.percent = percent.min(100);
                    self.status_message = message;
                }
                InstallEvent::Complete {
                    disk,
                    encrypted,
                    wifi_profiles_copied,
                } => {
                    self.installing = false;
                    self.percent = 100;
                    self.step = Step::Complete {
                        disk,
                        encrypted,
                        wifi_profiles_copied,
                    };
                }
                InstallEvent::Error { stage, message } => {
                    self.installing = false;
                    self.error = Some(format!("{stage}: {message}"));
                }
            },
            InstallerEvent::InstallFinished(Ok(())) => {
                self.installing = false;
            }
            InstallerEvent::InstallFinished(Err(err)) => {
                self.installing = false;
                if self.error.is_none() {
                    self.error = Some(err);
                }
            }
        }
        vec![AppCommand::RedrawAll]
    }
}

impl ShellApp for InstallerApp {
    type SurfaceId = u32;
    type Message = InstallerMsg;
    type Timer = MockTick;

    fn surfaces(&self) -> Vec<(u32, SurfaceSpec)> {
        vec![(
            0,
            SurfaceSpec::window(
                WindowSpec {
                    title: format!("Install {}", self.os_name),
                    app_id: APP_ID.to_owned(),
                    min_size: Some(MIN_WINDOW_SIZE),
                },
                WINDOW_SIZE,
            ),
        )]
    }

    fn view(&self, _id: u32, ctx: &mut ViewContext<'_>) -> Element<InstallerMsg> {
        view::screen(self, ctx)
    }

    fn update(&mut self, _id: u32, msg: InstallerMsg, _now: Instant) -> Commands {
        let mut refocus = false;
        let mut extra = Vec::new();
        match msg {
            InstallerMsg::Key(press) => {
                if press.key == Key::Escape {
                    if matches!(self.step, Step::Encryption) {
                        self.step = Step::Disk;
                        self.error = None;
                        refocus = true;
                    }
                } else if press.key == Key::Enter {
                    match self.step {
                        Step::Disk if self.can_continue_disk() => {
                            self.step = Step::Encryption;
                            self.error = None;
                            refocus = true;
                        }
                        Step::Complete { .. } => {
                            setup::run_power_action(PowerAction::Restart, self.mock);
                            if self.mock {
                                return vec![AppCommand::Quit];
                            }
                        }
                        _ => {}
                    }
                }
            }
            InstallerMsg::HostnameKey(press) => {
                if press.key == Key::Enter {
                    if self.can_continue_disk() {
                        self.step = Step::Encryption;
                        self.error = None;
                        refocus = true;
                    }
                } else {
                    self.hostname.apply_key(&press.to_event());
                }
            }
            InstallerMsg::PassphraseKey(press) => {
                if press.key == Key::Tab || press.key == Key::Enter {
                    self.focus = FocusField::Confirm;
                    refocus = true;
                } else {
                    self.passphrase.apply_key(&press.to_event());
                    self.error = None;
                }
            }
            InstallerMsg::ConfirmKey(press) => {
                if press.key == Key::Tab {
                    self.focus = FocusField::Passphrase;
                    refocus = true;
                } else if press.key == Key::Enter && self.can_start_install() {
                    extra = self.begin_install();
                } else {
                    self.confirm.apply_key(&press.to_event());
                    self.error = None;
                }
            }
            InstallerMsg::SelectDisk(idx) => {
                if idx < self.disks.len() {
                    if self.selected_disk != Some(idx) {
                        self.confirm_erase = false;
                    }
                    self.selected_disk = Some(idx);
                    self.error = None;
                }
            }
            InstallerMsg::RefreshDisks => {
                self.loading_disks = true;
                self.error = None;
                (self.load_disks)();
            }
            InstallerMsg::ToggleEncrypt => {
                self.encrypt = !self.encrypt;
                self.error = None;
                if self.encrypt {
                    self.focus = FocusField::Passphrase;
                    refocus = true;
                }
            }
            InstallerMsg::ToggleConfirmErase => {
                self.confirm_erase = !self.confirm_erase;
                self.error = None;
            }
            InstallerMsg::ToggleReveal => {
                self.revealed = !self.revealed;
            }
            InstallerMsg::Back => {
                if matches!(self.step, Step::Encryption)
                    || (matches!(self.step, Step::Progress) && !self.installing)
                {
                    if matches!(self.step, Step::Progress) {
                        self.confirm_erase = false;
                    }
                    self.step = Step::Disk;
                    self.error = None;
                    refocus = true;
                }
            }
            InstallerMsg::Next => {
                if matches!(self.step, Step::Disk) && self.can_continue_disk() {
                    self.step = Step::Encryption;
                    self.error = None;
                    refocus = true;
                }
            }
            InstallerMsg::StartInstall => {
                if matches!(self.step, Step::Encryption) && self.can_start_install() {
                    extra = self.begin_install();
                }
            }
            InstallerMsg::Close => {
                if !self.installing {
                    return vec![AppCommand::Quit];
                }
            }
            InstallerMsg::Restart => {
                setup::run_power_action(PowerAction::Restart, self.mock);
                if self.mock {
                    return vec![AppCommand::Quit];
                }
            }
        }
        let mut cmds = if refocus {
            self.focus_cmd()
        } else {
            Vec::new()
        };
        cmds.extend(extra);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn is_animating(&self, _id: u32, _now: Instant) -> bool {
        self.installing || self.loading_disks
    }

    fn on_start(&mut self, _now: Instant) -> Commands {
        (self.load_disks)();
        self.focus_cmd()
    }

    fn on_close_requested(&mut self, _id: u32, _now: Instant) -> Commands {
        if self.installing {
            Vec::new()
        } else {
            vec![AppCommand::Quit]
        }
    }

    fn on_timer(&mut self, _: MockTick, now: Instant) -> Commands {
        let Some(ev) = self.mock_queue.pop_front() else {
            return Vec::new();
        };
        let mut cmds = self.handle_event(InstallerEvent::InstallProgress(ev), now);
        if !self.mock_queue.is_empty() {
            cmds.push(AppCommand::ScheduleTimer {
                tag: MockTick,
                delay: Duration::from_millis(320),
            });
        }
        cmds
    }
}

fn spawn_disk_loader(mock: bool, tx: EventSender<InstallerEvent>) -> DiskLoader {
    Box::new(move || {
        let tx = tx.clone();
        thread::spawn(move || {
            let result = if mock {
                Ok(mock_disks())
            } else {
                mercury::list_disks_blocking()
            };
            let _ = tx.send(InstallerEvent::DisksLoaded(result));
        });
    })
}

fn spawn_install_runner(tx: EventSender<InstallerEvent>) -> InstallRunner {
    Box::new(move |req: InstallRequest| {
        let tx = tx.clone();
        thread::spawn(move || {
            let progress_tx = tx.clone();
            let result = mercury::run_install_blocking(req, move |ev| {
                let _ = progress_tx.send(InstallerEvent::InstallProgress(ev));
            });
            let _ = tx.send(InstallerEvent::InstallFinished(result));
        });
    })
}

/// Launch the Live ISO installer window.
pub fn run(options: &InstallerOptions) -> Result<(), InstallerError> {
    let (tx, rx) = event_channel::<InstallerEvent>();
    let loader = spawn_disk_loader(options.mock, tx.clone());
    let runner = if options.mock {
        Box::new(|_| {})
    } else {
        spawn_install_runner(tx)
    };
    let app = InstallerApp::new(options.mock, loader, runner);
    run_with_events(app, rx, InstallerApp::handle_event)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_hostname_and_encryption_passphrase() {
        let mut app = InstallerApp::sample();
        assert!(app.can_continue_disk());

        app.hostname = TextInputState::new("-bad");
        assert!(!app.hostname_valid());
        assert!(!app.can_continue_disk());

        app.hostname = TextInputState::new("mercury-laptop");
        assert!(app.hostname_valid());
        assert!(app.can_continue_disk());

        app.encrypt = true;
        assert!(app.passphrase_issue().is_some());
        assert!(!app.can_start_install());

        app.passphrase = TextInputState::new("correct-horse");
        app.confirm = TextInputState::new("wrong-horse");
        assert_eq!(app.passphrase_issue(), Some("Passphrases do not match."));

        app.confirm = TextInputState::new("correct-horse");
        assert_eq!(app.passphrase_issue(), None);
        assert!(!app.can_start_install());
        app.confirm_erase = true;
        assert!(app.can_start_install());
    }

    #[test]
    fn advances_through_progress_to_complete() {
        let mut app = InstallerApp::sample();
        let now = Instant::now();
        app.handle_event(
            InstallerEvent::InstallProgress(InstallEvent::Stage {
                stage: "copy".into(),
                percent: 60,
                message: "Copying system image".into(),
            }),
            now,
        );
        assert_eq!(app.percent, 60);
        assert_eq!(app.stage, "copy");

        app.handle_event(
            InstallerEvent::InstallProgress(InstallEvent::Complete {
                disk: "/dev/nvme0n1".into(),
                encrypted: true,
                wifi_profiles_copied: 1,
            }),
            now,
        );
        assert_eq!(
            app.step,
            Step::Complete {
                disk: "/dev/nvme0n1".into(),
                encrypted: true,
                wifi_profiles_copied: 1,
            }
        );
    }

    #[test]
    fn closes_when_idle_and_blocks_close_while_installing() {
        let mut app = InstallerApp::sample();
        let now = Instant::now();
        assert_eq!(app.surfaces().len(), 1);
        assert!(app.on_close_requested(0, now).contains(&AppCommand::Quit));
        assert!(
            app.update(0, InstallerMsg::Close, now)
                .contains(&AppCommand::Quit)
        );

        app.installing = true;
        assert!(app.on_close_requested(0, now).is_empty());
        assert!(
            !app.update(0, InstallerMsg::Close, now)
                .contains(&AppCommand::Quit)
        );
    }
}
