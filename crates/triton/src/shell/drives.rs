//! Removable drives and Thunderbolt devices: the notes that say they came,
//! open them, eject them, and say who holds a busy one.

use std::time::Instant;

use triton_engine::AppCommand;
use triton_services::{Command, Notification, Urgency};

use super::{SurfaceId, TritonShell};
use crate::TimerTag;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    pub(super) fn drive_added(&mut self, path: String, label: String, now: Instant) -> Commands {
        self.own.drive_names.insert(path.clone(), label.clone());
        // Counted with the shell's other notes.
        let id = self.own.next_id();
        self.own.drives.insert(id, path);
        let note = Notification {
            id,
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
            .own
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
        let id = self.own.next_id();
        self.own.drives.insert(id, path);
        let note = Notification {
            id,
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
        let unlocked = self.lock_state() == crate::session::locker::LockState::Unlocked;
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
        let id = self.own.next_id();
        let note = Notification {
            id,
            app_name: "System".to_owned(),
            summary: summary.to_owned(),
            body,
            urgency: Urgency::Critical,
            ..Notification::default()
        };
        self.notified(note, now)
    }

    pub(super) fn drive_removed(&mut self, path: &str, now: Instant) -> Commands {
        self.own.drive_names.remove(path);
        let gone: Vec<u32> = self
            .own
            .drives
            .iter()
            .filter(|(_, held)| *held == path)
            .map(|(id, _)| *id)
            .collect();
        let mut cmds = Vec::new();
        for id in gone {
            self.own.drives.remove(&id);
            cmds.extend(self.withdrawn(id, now));
        }
        cmds
    }

    /// Whether `command` was about one of the drive notes, which are the
    /// shell's own and never the notification service's.
    pub(super) fn answered_drive(&mut self, command: &Command) -> bool {
        match command {
            Command::InvokeAction(id, key) => {
                let Some(path) = self.own.drives.get(id).cloned() else {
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
            Command::CloseNotification(id, _) => self.own.drives.remove(id).is_some(),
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

    use crate::state::BackendMode;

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
        let id = shell.own.last_id;
        shell.answer_note(Command::InvokeAction(id, "eject".to_owned()), now);
        shell.answer_note(Command::CloseNotification(id, CloseReason::Dismissed), now);
        assert_eq!(sent(&shell), [Command::EjectDrive("/drive".to_owned())]);
        assert!(shell.own.drives.is_empty());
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
        let id = shell.own.last_id;
        let note = &shell.state.inbox.get(id).expect("shown").note;
        assert_eq!(note.summary, "Stick is in use");
        assert_eq!(note.body, "eog and nautilus still have files open on it.");
        shell.answer_note(Command::InvokeAction(id, "eject-anyway".to_owned()), now);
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
