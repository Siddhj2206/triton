//! The calendar links: kept in a file of their own, as each one is a secret,
//! and handed to the service that reads them.

use std::path::PathBuf;
use std::time::Instant;

use triton_engine::AppCommand;
use triton_services::{Command, Secret, calendar_link};

use super::events::redraw;
use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::settings::{CalendarMsg, calendar_links};
use crate::util::fs_util;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

fn follow(links: &[String]) -> Command {
    Command::SetCalendars(links.iter().map(Secret::new).collect())
}

impl TritonShell {
    /// Read the links kept in `file`, and keep them there from now on.
    pub fn set_calendars_file(&mut self, file: PathBuf) {
        self.calendar_links = std::fs::read_to_string(&file)
            .map(|held| held.lines().filter_map(calendar_link).collect())
            .unwrap_or_default();
        self.files.calendars = Some(file);
    }

    /// Start reading them, once the services are up.
    pub fn follow_calendars(&mut self) {
        if !self.calendar_links.is_empty() {
            let command = follow(&self.calendar_links);
            self.tell(command);
        }
    }

    pub(super) fn update_calendar_links(&mut self, msg: CalendarMsg, now: Instant) -> Commands {
        let copied = calendar_links::copied(&self.state).map(str::to_owned);
        let before = self.calendar_links.clone();
        if let CalendarMsg::Remove(at) = msg {
            if at < self.calendar_links.len() {
                self.calendar_links.remove(at);
            }
        } else if let Some(open) = &mut self.state.settings
            && let Some(link) = open.calendar.update(msg, copied.as_deref())
            && !self.calendar_links.contains(&link)
        {
            self.calendar_links.push(link);
        }
        if self.calendar_links == before {
            return redraw();
        }
        if let Some(file) = self.files.calendars.clone() {
            let contents = self.calendar_links.join("\n");
            let to = file.clone();
            let work = move || {
                fs_util::private_write(&to, &contents)
                    .map_err(|(op, _, err)| format!("{op}: {err}"))
            };
            self.write(
                Target::Other,
                file,
                "Could not save the calendar links",
                work,
            );
        }
        let command = follow(&self.calendar_links);
        self.send(command, now)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::state::BackendMode;

    #[test]
    fn links_are_kept_for_the_user_alone_and_read_back() {
        let now = Instant::now();
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("calendars");
        let mut shell = TritonShell::new(BackendMode::Fake);
        shell.set_calendars_file(file.clone());
        shell.open_settings(None, now);
        shell.state.system.calendars.clear();
        let open = shell.state.settings.as_mut().expect("settings");
        open.calendar.link.value = "webcal://host.test/a.ics".to_owned();
        shell.update_calendar_links(CalendarMsg::Add, now);
        let mode = std::fs::metadata(&file).expect("kept").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(shell.state.system.calendars[0].name, "host.test");

        let mut again = TritonShell::new(BackendMode::Fake);
        again.set_calendars_file(file.clone());
        assert_eq!(again.calendar_links, ["https://host.test/a.ics"]);

        shell.update_calendar_links(CalendarMsg::Remove(0), now);
        assert_eq!(std::fs::read_to_string(&file).expect("kept"), "");
    }
}
