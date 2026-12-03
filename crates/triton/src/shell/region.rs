//! Users, date and time, language, the alert sound and removable drives.

use std::path::PathBuf;
use std::time::Instant;

use tracing::warn;
use triton_engine::AppCommand;
use triton_services::{Command, Notification, SoundSource, Urgency, xdg};

use super::events::redraw;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::locale::{self, Locales, Measure};
use crate::settings::{Page, SystemField, SystemHeld as Held, SystemMsg};
use crate::state::{BackendMode, ShellEvent};
use crate::{alert, schedule};

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

const FACES: &str = "/usr/share/pixmaps/faces";

fn faces() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(FACES)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "jpg" || e == "png"))
        .collect();
    found.sort();
    found
}

impl TritonShell {
    /// List the installed languages: `localectl` runs on its own thread.
    fn read_locales(&mut self) {
        let Some(dir) = xdg::config_home() else {
            return;
        };
        let Some(events) = self.event_sender.clone() else {
            self.state.locales = Locales::read(&dir);
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("triton-locales".to_owned())
            .spawn(move || {
                let _ = events.send(ShellEvent::LocalesRead(Box::new(Locales::read(&dir))));
            });
        if let Err(err) = spawned {
            warn!(%err, "no thread to list the languages");
        }
    }

    /// What the Users, Date & Time, Region and Sound pages read as they open.
    pub(super) fn read_system_page(&mut self, page: Page) {
        match page {
            Page::Users => self.state.faces = faces(),
            Page::DateTime => self.state.zones = schedule::zones(),
            Page::Region => self.read_locales(),
            Page::Sound => {
                self.state.alerts = alert::installed();
                self.state.alert = xdg::data_home().and_then(|dir| alert::chosen(&dir));
            }
            _ => {}
        }
    }

    pub(super) fn update_system(&mut self, msg: SystemMsg, now: Instant) -> Commands {
        let system = &self.state.system;
        let held = Held {
            name: system.account.as_ref().map_or("", |a| a.name.as_str()),
            device: system.host.as_ref().map_or("", |h| h.name.as_str()),
        };
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        let list = match msg {
            SystemMsg::List(field) => Some(field),
            _ => None,
        };
        let command = open.system.update(msg, held);
        let focus = list.filter(|f| open.system.list == Some(*f));
        let mut cmds = command.map_or_else(Vec::new, |c| self.send(c, now));
        if let Some(field @ (SystemField::Zone | SystemField::Language | SystemField::Formats)) =
            focus
        {
            let key = triton_engine::NodeKey::named(&format!("settings-{field:?}"));
            cmds.push(AppCommand::Focus(super::settings::WINDOW, key));
        }
        cmds
    }

    /// Start the calendar's week where the locale does.
    pub fn use_locale_week(&mut self) {
        if let Some(day) = locale::week_start() {
            self.state.week_start = day;
        }
    }

    pub(super) fn use_twelve_hour(&mut self, on: bool) {
        self.state.twelve_hour = on;
        let mut clock = *self.bar.clock();
        clock.twelve_hour = on;
        self.bar.set_clock(clock);
    }

    pub(super) fn set_twelve_hour(&mut self, on: bool) -> Commands {
        self.use_twelve_hour(on);
        let format = if on { "12h" } else { "24h" };
        self.desktop_setting("org.gnome.desktop.interface", "clock-format", format);
        self.remember_prefs();
        redraw()
    }

    pub(super) fn set_auto_zone(&mut self, on: bool) -> Commands {
        self.state.auto_zone = on;
        if on {
            if let Some(open) = &mut self.state.settings {
                open.system.list = None;
            }
            self.tell(Command::Locate);
        }
        self.remember_prefs();
        redraw()
    }

    /// GeoClue answered with where the machine is.
    pub(super) fn located(&mut self, latitude: f64, longitude: f64) {
        if !self.state.auto_zone {
            return;
        }
        let Some(zone) = schedule::nearest_zone(latitude, longitude) else {
            return;
        };
        if self
            .state
            .system
            .time
            .as_ref()
            .is_some_and(|t| t.zone != zone)
        {
            self.tell(Command::SetTimezone(zone));
        }
    }

    pub(super) fn set_locale(
        &mut self,
        language: String,
        formats: String,
        now: Instant,
    ) -> Commands {
        if let Some(open) = &mut self.state.settings {
            open.system.list = None;
        }
        self.state.locales.language = language;
        self.state.locales.formats = formats;
        self.save_locales(now)
    }

    pub(super) fn set_measure(&mut self, measure: Measure, now: Instant) -> Commands {
        self.state.locales.measure = measure;
        self.save_locales(now)
    }

    /// Keep the choice for the next sign-in; the shell's own units follow now.
    fn save_locales(&mut self, now: Instant) -> Commands {
        if self.state.backend == BackendMode::RealServices
            && let Some(dir) = xdg::config_home()
            && !self.state.locales.save(&dir)
        {
            return self.system_note("Could not save the language", now);
        }
        // The shell's own units follow now, answered by `Event::Imperial`.
        self.tell(Command::ReadMeasurement(Some(
            self.state.locales.measurement(),
        )));
        redraw()
    }

    pub(super) fn set_alert(&mut self, sound: Option<PathBuf>, now: Instant) -> Commands {
        if self.state.backend == BackendMode::RealServices
            && let Some(dir) = xdg::data_home()
            && let Err(err) = alert::choose(&dir, sound.as_deref())
        {
            warn!(%err, "could not set the alert sound");
            return self.system_note("Could not set the alert sound", now);
        }
        // Tell GNOME's settings, and let the user hear it.
        let schema = "org.gnome.desktop.sound";
        self.desktop_setting(schema, "event-sounds", sound.is_some().to_string());
        if let Some(sound) = &sound {
            self.desktop_setting(schema, "theme-name", alert::THEME);
            self.tell(Command::PlaySound {
                sound: SoundSource::File(sound.clone()),
                volume: self.state.system.audio.alert_volume,
            });
        }
        self.state.alert = sound;
        redraw()
    }

    pub(super) fn drive_added(&mut self, path: String, label: String, now: Instant) -> Commands {
        self.drive_names.insert(path.clone(), label.clone());
        // Counted with the shell's other notes.
        self.own_notes = self.own_notes.wrapping_sub(1);
        self.drive_notes.insert(self.own_notes, path);
        let note = Notification {
            id: self.own_notes,
            app_name: "System".to_owned(),
            summary: format!("{label} connected"),
            actions: vec![
                ("open".to_owned(), "Open".to_owned()),
                ("eject".to_owned(), "Eject".to_owned()),
            ],
            ..Notification::default()
        };
        self.notified(note, now)
    }

    /// GNOME's "Drive in use": who has files open on it, and a way to eject
    /// it all the same.
    pub(super) fn drive_busy(&mut self, path: String, apps: &[String], now: Instant) -> Commands {
        let label = self
            .drive_names
            .get(&path)
            .cloned()
            .unwrap_or_else(|| "The drive".to_owned());
        let body = match apps {
            [] => "Something still has files open on it.".to_owned(),
            [one] => format!("{one} still has files open on it."),
            [rest @ .., last] => format!(
                "{} and {last} still have files open on it.",
                rest.join(", ")
            ),
        };
        self.own_notes = self.own_notes.wrapping_sub(1);
        self.drive_notes.insert(self.own_notes, path);
        let note = Notification {
            id: self.own_notes,
            app_name: "System".to_owned(),
            summary: format!("{label} is in use"),
            body,
            actions: vec![("eject-anyway".to_owned(), "Eject anyway".to_owned())],
            ..Notification::default()
        };
        self.notified(note, now)
    }

    /// GNOME's Thunderbolt authorisation: a new device is enrolled while the
    /// session is unlocked and polkit lets the user; otherwise a note says
    /// why it does not work yet.
    pub(super) fn thunderbolt_added(
        &mut self,
        uid: String,
        name: &str,
        allowed: bool,
        now: Instant,
    ) -> Commands {
        let unlocked = self.lock_state() == crate::locker::LockState::Unlocked;
        if unlocked && allowed {
            self.tell(Command::EnrollThunderbolt(uid));
            return Vec::new();
        }
        let (summary, body) = if unlocked {
            (
                "Unauthorized Thunderbolt device",
                format!("{name} was connected and needs to be authorized by an administrator."),
            )
        } else {
            (
                "Unknown Thunderbolt device",
                format!(
                    "{name} was connected while you were away. Disconnect and reconnect it to start using it."
                ),
            )
        };
        self.own_notes = self.own_notes.wrapping_sub(1);
        let note = Notification {
            id: self.own_notes,
            app_name: "System".to_owned(),
            summary: summary.to_owned(),
            body,
            urgency: Urgency::Critical,
            ..Notification::default()
        };
        self.notified(note, now)
    }

    pub(super) fn drive_removed(&mut self, path: &str, now: Instant) -> Commands {
        self.drive_names.remove(path);
        let gone: Vec<u32> = self
            .drive_notes
            .iter()
            .filter(|(_, held)| *held == path)
            .map(|(id, _)| *id)
            .collect();
        let mut cmds = Vec::new();
        for id in gone {
            self.drive_notes.remove(&id);
            cmds.extend(self.withdrawn(id, now));
        }
        cmds
    }

    /// Whether `command` was about one of the drive notes, which are the
    /// shell's own and never the notification service's.
    pub(super) fn answered_drive(&mut self, command: &Command) -> bool {
        match command {
            Command::InvokeAction(id, key) => {
                let Some(path) = self.drive_notes.get(id).cloned() else {
                    return false;
                };
                match key.as_str() {
                    "open" => self.tell(Command::OpenDrive(path)),
                    "eject" => self.tell(Command::EjectDrive(path)),
                    "eject-anyway" => self.tell(Command::ForceEjectDrive(path)),
                    _ => {}
                }
                true
            }
            Command::CloseNotification(id, _) => self.drive_notes.remove(id).is_some(),
            _ => false,
        }
    }

    pub(super) fn open_folder(&mut self, mountpoint: String) {
        self.tell(Command::OpenPath(mountpoint));
    }
}

#[cfg(test)]
mod tests {
    use triton_services::{CloseReason, Event};

    use super::*;

    /// What was sent, leaving out the sounds the notes play.
    fn sent(shell: &TritonShell) -> Vec<Command> {
        let sound = |c: &&Command| matches!(c, Command::PlaySound { .. });
        shell
            .sent_commands()
            .iter()
            .filter(|c| !sound(c))
            .cloned()
            .collect()
    }

    #[test]
    fn a_drive_note_opens_and_ejects_without_the_notification_service() {
        let now = Instant::now();
        let mut shell = TritonShell::new(BackendMode::Fake);
        shell.service_event(
            Event::DriveAdded {
                path: "/drive".to_owned(),
                label: "Stick".to_owned(),
            },
            now,
        );
        let id = shell.own_notes;
        shell.send(Command::InvokeAction(id, "eject".to_owned()), now);
        shell.send(Command::CloseNotification(id, CloseReason::Dismissed), now);
        assert_eq!(sent(&shell), [Command::EjectDrive("/drive".to_owned())]);
        assert!(shell.drive_notes.is_empty());
    }

    #[test]
    fn a_busy_drive_names_who_holds_it_and_can_go_anyway() {
        let now = Instant::now();
        let mut shell = TritonShell::new(BackendMode::Fake);
        let path = "/drive".to_owned();
        shell.service_event(
            Event::DriveAdded {
                path: path.clone(),
                label: "Stick".to_owned(),
            },
            now,
        );
        shell.service_event(
            Event::DriveBusy {
                path: path.clone(),
                apps: vec!["eog".to_owned(), "nautilus".to_owned()],
            },
            now,
        );
        let id = shell.own_notes;
        let note = &shell.state.inbox.get(id).expect("shown").note;
        assert_eq!(note.summary, "Stick is in use");
        assert_eq!(note.body, "eog and nautilus still have files open on it.");
        shell.send(Command::InvokeAction(id, "eject-anyway".to_owned()), now);
        assert_eq!(sent(&shell), [Command::ForceEjectDrive(path)]);
    }

    #[test]
    fn a_thunderbolt_device_is_enrolled_when_allowed_and_explained_when_not() {
        let now = Instant::now();
        let mut shell = TritonShell::new(BackendMode::Fake);
        let added = |allowed| Event::ThunderboltAdded {
            uid: "u1".to_owned(),
            name: "Dock".to_owned(),
            allowed,
        };
        shell.service_event(added(true), now);
        assert!(shell.state.inbox.history().next().is_none());
        shell.service_event(added(false), now);
        let note = shell.state.inbox.history().next().expect("a note");
        assert_eq!(note.note.summary, "Unauthorized Thunderbolt device");
        assert!(note.note.body.contains("Dock"));
    }
}
