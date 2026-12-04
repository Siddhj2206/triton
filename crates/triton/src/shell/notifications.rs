//! Notifications: what arrives, what the user does with it, and the timer that
//! takes toasts down.

use crate::notice_apps::NoticeApp;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use triton_engine::{AppCommand, Key, OutputInfo, SurfaceSpec};
use triton_kit::{TextInputAction, TextInputState};
use triton_services::{CloseReason, Command, Notification, apps};

use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::keys::KeyPress;
use crate::niri::ipc::NiriAction;
use crate::state::{BarMode, SurfaceRole};
use crate::surfaces::notifications::card::{DndFor, NotifyMsg};
use crate::surfaces::notifications::toasts;
use crate::surfaces::panel::{PanelKind, PanelView};
use crate::timer::TimerTag;
use crate::util::fs_util;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// The notes the shell raises itself, and what each one is about. Their ids
/// count down from the top, clear of the ids the server hands out.
#[derive(Debug, Default)]
pub(super) struct OwnNotes {
    /// The id last handed out.
    pub(super) last_id: u32,
    /// The latest note said, to say it once while it is up.
    pub(super) last_said: Option<(String, u32)>,
    /// The drive each note offers to open or eject.
    pub(super) drives: HashMap<u32, String>,
    /// What each drive told about is called, by path.
    pub(super) drive_names: HashMap<String, String>,
    /// The note asking what went into each combo jack, by note, with its card.
    pub(super) jacks: HashMap<u32, String>,
    /// The note each window asking for attention has, by window.
    pub(super) attention: HashMap<u64, u32>,
}

impl OwnNotes {
    pub(super) fn next_id(&mut self) -> u32 {
        self.last_id = self.last_id.wrapping_sub(1);
        self.last_id
    }
}

impl TritonShell {
    /// Turned off, what the application has waiting goes too, as GNOME's
    /// switch does.
    pub(super) fn set_notice_app(&mut self, choice: NoticeApp, now: Instant) -> Commands {
        let off = !choice.enabled;
        let name = choice.name.clone();
        self.state.notice_apps.set(choice);
        self.save_notice_apps();
        if off {
            let commands = self.state.inbox.clear(&name, now);
            return self.after_inbox(commands, now);
        }
        vec![AppCommand::RedrawAll]
    }

    fn center_open(&self) -> bool {
        self.state
            .panel
            .as_ref()
            .is_some_and(|p| p.is_open() && p.kind() == PanelKind::Notifications)
    }

    pub(super) fn notified(&mut self, mut note: Notification, now: Instant) -> Commands {
        // niri announces its own screenshots; the card already does.
        if note.app_name == "niri" && note.summary == "Screenshot captured" {
            let close = Command::CloseNotification(note.id, CloseReason::Dismissed);
            return self.send(close, now);
        }
        // The shell's own notes are not an application's to switch off.
        if note.app_name != "System" {
            let name = if note.app_name.is_empty() {
                "App"
            } else {
                &note.app_name
            };
            let new = self.state.notice_apps.get(name).is_none();
            let app = self.state.notice_apps.seen(name);
            if new {
                self.save_notice_apps();
            }
            if !app.enabled {
                let close = Command::CloseNotification(note.id, CloseReason::Dismissed);
                return self.send(close, now);
            }
            if app.banners {
                self.state.inbox.quiet.remove(name);
            } else {
                self.state.inbox.quiet.insert(name.to_owned());
            }
            if let Some(urgency) = app.urgency {
                note.urgency = urgency;
            }
            // Gone with its banner, as a passing note is.
            if !app.history {
                note.transient = true;
            }
        }
        let watched = self.center_open();
        let urgent = note.urgency == triton_services::Urgency::Critical;
        let quiet = self.state.inbox.quiet.contains(note.app_name.as_str());
        if urgent {
            self.play(crate::sounds::Sound::Urgent);
        } else if !self.state.inbox.dnd && !quiet {
            self.play(crate::sounds::Sound::Notification);
        }
        let commands = self.state.inbox.receive(note, watched, now);
        self.after_inbox(commands, now)
    }

    pub(super) fn withdrawn(&mut self, id: u32, now: Instant) -> Commands {
        self.state.inbox.withdraw(id, now);
        self.after_inbox(Vec::new(), now)
    }

    pub(super) fn toasts_elapsed(&mut self, now: Instant) -> Commands {
        let commands = self.state.inbox.tick(now);
        self.after_inbox(commands, now)
    }

    /// The center opened: everything has been seen.
    pub(super) fn center_opened(&mut self, now: Instant) -> Commands {
        let commands = self.state.inbox.seen_all();
        self.after_inbox(commands, now)
    }

    /// On until turned off, or off.
    pub(super) fn set_dnd(&mut self, dnd: bool, now: Instant) -> Commands {
        self.state.inbox.dnd = dnd;
        self.state.dnd_until = None;
        self.after_inbox(Vec::new(), now)
    }

    /// On for a while, as the centre's menu offers.
    pub(super) fn dnd_for(&mut self, choice: DndFor, now: Instant) -> Commands {
        self.state.dnd_chosen = Some(choice);
        let clock = self.state.clock;
        let start = clock.timestamp(now).as_second();
        let end = match choice {
            DndFor::UntilOff => {
                self.with_center(|view| view.dnd_menu = false);
                return self.set_dnd(true, now);
            }
            DndFor::Minutes(m) => start + i64::from(m) * 60,
            DndFor::Morning => clock.next_at_hour(8, now),
        };
        self.state.inbox.dnd = true;
        self.state.dnd_until = Some(end);
        self.with_center(|view| view.dnd_menu = false);
        let mut cmds = self.after_inbox(Vec::new(), now);
        cmds.extend(self.follow_dnd(now));
        cmds
    }

    /// Turn Do Not Disturb off once its time is up, else look again when it
    /// is. A timer does not count time asleep, so waking looks again too.
    pub(super) fn follow_dnd(&mut self, now: Instant) -> Commands {
        let Some(end) = self.state.dnd_until.filter(|_| self.state.inbox.dnd) else {
            return Vec::new();
        };
        let left = end - self.state.clock.timestamp(now).as_second();
        if left <= 0 {
            return self.set_dnd(false, now);
        }
        let left = Duration::from_secs(u64::try_from(left).unwrap_or(0));
        vec![AppCommand::ScheduleTimer {
            tag: TimerTag::DndEnds,
            delay: left,
        }]
    }

    /// Keep Do Not Disturb across restarts, in `file`: `on`, `off`, or
    /// `until` and the moment it ends.
    pub fn set_dnd_file(&mut self, file: PathBuf) {
        let held = std::fs::read_to_string(&file).unwrap_or_default();
        let mut words = held.split_whitespace();
        let (dnd, until) = match (words.next(), words.next().and_then(|w| w.parse().ok())) {
            (Some("on"), _) => (true, None),
            (Some("until"), Some(end)) => (true, Some(end)),
            _ => (false, None),
        };
        self.state.inbox.dnd = dnd;
        self.state.dnd_until = until;
        self.files.dnd = Some((file, dnd_word(dnd, until)));
    }

    /// Write down the choices for each application.
    pub(super) fn save_notice_apps(&mut self) {
        let Some((file, text)) = self.state.notice_apps.to_save() else {
            return;
        };
        let to = file.clone();
        let work = move || {
            fs_util::atomic_write(&to, &text, "notices")
                .map_err(|(op, _, err)| format!("{op}: {err}"))
        };
        self.write(
            Target::Other,
            file,
            "Could not save the notification choice",
            work,
        );
    }

    fn remember_dnd(&mut self) {
        let word = dnd_word(self.state.inbox.dnd, self.state.dnd_until);
        let Some((file, held)) = &mut self.files.dnd else {
            return;
        };
        if *held == word {
            return;
        }
        held.clone_from(&word);
        let file = file.clone();
        let to = file.clone();
        let work = move || {
            fs_util::atomic_write(&to, &word, "dnd").map_err(|(op, _, err)| format!("{op}: {err}"))
        };
        self.write(
            Target::Other,
            file,
            "Could not remember Do Not Disturb",
            work,
        );
    }

    /// Answer the services, place the toasts and re-arm their timer.
    pub(super) fn after_inbox(&mut self, commands: Vec<Command>, now: Instant) -> Commands {
        self.remember_dnd();
        self.tell_lock_screen();
        let mut cmds = Vec::new();
        for command in commands {
            cmds.extend(self.answer_note(command, now));
        }
        // The stack stays on the output it appeared on until it is empty.
        let connected = self
            .toasts_output
            .as_ref()
            .is_some_and(|name| self.state.outputs.iter().any(|o| o.name == *name));
        if !self.state.inbox.has_toasts() {
            self.toasts_output = None;
        } else if !connected {
            self.toasts_output = self.resolve_output(None);
        }
        let tag = TimerTag::Toasts;
        cmds.push(match self.state.inbox.next_tick(now) {
            Some(delay) => AppCommand::ScheduleTimer { tag, delay },
            None => AppCommand::CancelTimer(tag),
        });
        self.refresh_pictures();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn update_notifications(&mut self, msg: NotifyMsg, now: Instant) -> Commands {
        match msg {
            NotifyMsg::Activate(id) => return self.activate_notification(id, now),
            NotifyMsg::Act(id, key) => {
                let commands = self
                    .state
                    .inbox
                    .answer(id, Command::InvokeAction(id, key), now);
                return self.raising(id, commands, now);
            }
            _ => {}
        }
        let inbox = &mut self.state.inbox;
        let commands = match msg {
            NotifyMsg::Activate(_) | NotifyMsg::Act(..) => Vec::new(),
            NotifyMsg::Dismiss(id) => inbox.dismiss(id, now),
            NotifyMsg::Reply(id, press) => return self.reply_key(id, &press, now),
            NotifyMsg::SendReply(id) => self.send_reply(id, now),
            NotifyMsg::Clear(app) => inbox.clear(&app, now),
            NotifyMsg::ToggleDnd => {
                inbox.dnd = !inbox.dnd;
                self.state.dnd_until = None;
                Vec::new()
            }
            NotifyMsg::DndMenu => {
                self.with_center(|view| view.dnd_menu = !view.dnd_menu);
                return vec![AppCommand::RedrawAll];
            }
            NotifyMsg::DndFor(choice) => return self.dnd_for(choice, now),
            NotifyMsg::Fold(app) => {
                self.with_center(|view| view.fold(app));
                Vec::new()
            }
            NotifyMsg::ShowAll(app) => {
                self.with_center(|view| view.show_all(app));
                Vec::new()
            }
            NotifyMsg::Key(press) => return self.center_key(&press, now),
            NotifyMsg::AppMenu(app) => {
                self.with_center(|view| view.app_menu(app));
                return vec![AppCommand::RedrawAll];
            }
            NotifyMsg::AppChoice(choice) => {
                self.with_center(|view| view.menu = None);
                return self.set_notice_app(choice, now);
            }
            // Under the pointer the list holds still: what arrives waits
            // behind a count in the header, so nothing moves under a click.
            NotifyMsg::CenterPointer(inside) => {
                let held = inside.then(|| self.state.inbox.listed_ids());
                self.with_center(|view| view.held = held);
                return vec![AppCommand::RedrawAll];
            }
            NotifyMsg::ShowNew => {
                let held = self.state.inbox.listed_ids();
                self.with_center(|view| {
                    if view.held.is_some() {
                        view.held = Some(held);
                    }
                });
                return vec![AppCommand::RedrawAll];
            }
            NotifyMsg::Hold(id, held) => {
                inbox.hold(id, held, now);
                Vec::new()
            }
            NotifyMsg::OpenCenter => {
                let output = self.toasts_output.clone();
                return self.open_panel(PanelKind::Notifications, output, now);
            }
        };
        self.after_inbox(commands, now)
    }

    /// A click on a card: its default action, or else its application is
    /// brought up, as GNOME does.
    fn activate_notification(&mut self, id: u32, now: Instant) -> Commands {
        if self.attend(id) {
            let commands = self.state.inbox.dismiss(id, now);
            let mut cmds = self.after_inbox(commands, now);
            if self.center_open() {
                cmds.extend(self.close_panel(now));
            }
            return cmds;
        }
        // Only an application that named its desktop entry is guessed at.
        let sender = self
            .state
            .inbox
            .get(id)
            .filter(|entry| !entry.note.default_action)
            .and_then(|entry| entry.note.desktop_entry.clone());
        let commands = self.state.inbox.activate(id, now);
        let invoked = commands
            .iter()
            .any(|c| matches!(c, Command::InvokeAction(..)));
        let raised = sender.is_some_and(|entry| self.raise_app(&entry));
        // Opening something takes the user away from the center.
        let leaving = (invoked || raised) && self.center_open();
        let mut cmds = if invoked {
            self.raising(id, commands, now)
        } else {
            self.after_inbox(commands, now)
        };
        if leaving {
            cmds.extend(self.close_panel(now));
        }
        cmds
    }

    /// Send `commands` once there is a token for the application to raise
    /// itself with. The request goes first, while what was clicked is there.
    fn raising(&mut self, id: u32, commands: Vec<Command>, now: Instant) -> Commands {
        if commands.is_empty() {
            return self.after_inbox(commands, now);
        }
        let request = u64::from(id);
        self.awaiting_token.insert(request, (id, commands));
        let mut cmds = vec![AppCommand::RequestActivation(request)];
        cmds.extend(self.after_inbox(Vec::new(), now));
        cmds
    }

    pub(super) fn activation_token(
        &mut self,
        request: u64,
        token: Option<String>,
        now: Instant,
    ) -> Commands {
        let Some((id, commands)) = self.awaiting_token.remove(&request) else {
            return Vec::new();
        };
        let mut cmds = Vec::new();
        if let Some(token) = token
            && !self.own.drives.contains_key(&id)
        {
            cmds.extend(self.send(Command::ActivationToken(id, token), now));
        }
        for command in commands {
            cmds.extend(self.answer_note(command, now));
        }
        cmds
    }

    /// What the inbox says to tell a notification's sender. The shell's own
    /// notes (drives, windows asking for attention, combo jacks) are answered
    /// here; the rest go to the notification server.
    pub(super) fn answer_note(&mut self, command: Command, now: Instant) -> Commands {
        if self.answered_drive(&command) || self.answered_attention(&command) {
            return Vec::new();
        }
        if let Some(cmds) = self.answered_jack(&command, now) {
            return cmds;
        }
        self.send(command, now)
    }

    /// Focus a window of the application with desktop entry `entry`, or start
    /// it. `false` when there is no such application.
    fn raise_app(&mut self, entry: &str) -> bool {
        let Some(app) = apps::find_by_app_id(&self.state.apps, entry) else {
            return false;
        };
        let open = self.state.windows.iter().find(|window| {
            window.app_id.as_deref().is_some_and(|app_id| {
                apps::find_by_app_id(&self.state.apps, app_id).is_some_and(|a| a.id == app.id)
            })
        });
        let action = match open {
            Some(window) => NiriAction::FocusWindow(window.id),
            None => match app.command(None, self.state.terminal.as_deref()) {
                Some(command) => NiriAction::Spawn(command),
                None => return false,
            },
        };
        self.niri_action(action);
        true
    }

    fn with_center(
        &mut self,
        change: impl FnOnce(&mut crate::surfaces::panel::notifications::State),
    ) {
        if let Some(PanelView::Notifications(view)) = self.state.panel.as_mut().map(|p| &mut p.view)
        {
            change(view);
        }
    }

    fn center_key(&mut self, press: &KeyPress, now: Instant) -> Commands {
        let Some(panel) = self.state.panel.as_mut().filter(|p| p.is_open()) else {
            return Vec::new();
        };
        let PanelView::Notifications(view) = &mut panel.view else {
            return Vec::new();
        };
        let effects = view.key(press, &self.state.inbox);
        let mut cmds = self.run_effects(effects, now);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn reply_key(&mut self, id: u32, press: &KeyPress, now: Instant) -> Commands {
        if press.key == Key::Escape {
            let held = self.state.inbox.replies.remove(&id).is_some();
            if !held && self.center_open() {
                return self.close_panel(now);
            }
            return self.after_inbox(Vec::new(), now);
        }
        let input = self
            .state
            .inbox
            .replies
            .entry(id)
            .or_insert_with(|| TextInputState::new(""));
        let commands = match input.apply_key(&press.to_event()) {
            Some(TextInputAction::Submit) => self.send_reply(id, now),
            _ => Vec::new(),
        };
        self.after_inbox(commands, now)
    }

    fn send_reply(&mut self, id: u32, now: Instant) -> Vec<Command> {
        let typed = self.state.inbox.replies.get(&id);
        let text = typed.map_or_else(String::new, |r| r.value.trim().to_owned());
        if text.is_empty() {
            return Vec::new();
        }
        self.state.inbox.replies.remove(&id);
        let reply = Command::ReplyToNotification(id, text);
        self.state.inbox.answer(id, reply, now)
    }

    pub(super) fn toast_surface(&self) -> Option<(SurfaceId, SurfaceSpec)> {
        let output = self.toasts_output.as_deref()?;
        let id = self.surface_id(SurfaceRole::Toasts, output)?;
        let height = self
            .state
            .outputs
            .iter()
            .find(|o| o.name == output)
            .map(output_height)?;
        let keyboard = self.state.inbox.wants_keyboard();
        Some((id, toasts::surface_spec(output, height, keyboard)))
    }

    /// Space above the first toast: under an Autohide bar that is showing,
    /// which covers windows rather than moving them.
    pub(super) fn toast_top(&self, id: SurfaceId) -> f32 {
        let covered =
            self.state.prefs.bar_mode == BarMode::Autohide && self.bar.is_revealed(id.output);
        if covered {
            triton_design::metric::popover::TOP
        } else {
            triton_design::metric::bar::SIDE
        }
    }
}

fn output_height(output: &OutputInfo) -> u32 {
    output.logical_size.map_or(1080, |(_, height)| height)
}

fn dnd_word(dnd: bool, until: Option<i64>) -> String {
    match (dnd, until) {
        (false, _) => "off".to_owned(),
        (true, None) => "on".to_owned(),
        (true, Some(end)) => format!("until {end}"),
    }
}
