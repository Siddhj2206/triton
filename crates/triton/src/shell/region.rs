//! Users, date and time, language and the alert sound.

use std::path::PathBuf;
use std::time::Instant;

use tracing::warn;
use triton_engine::AppCommand;
use triton_services::{Command, SoundSource, xdg};

use super::events::redraw;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::locale::{self, Locales, Measure};
use crate::settings::{OpenList, Page, SystemField, SystemHeld as Held, SystemMsg};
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
        let Some(events) = self.runtime.event_sender.clone() else {
            self.state.catalog.locales = Locales::read(&dir);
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
            Page::Users => self.state.catalog.faces = faces(),
            Page::DateTime => self.state.catalog.zones = schedule::zones(),
            Page::Region => self.read_locales(),
            Page::Sound => {
                self.state.catalog.alerts = alert::installed();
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
        let command = open.system.update(msg, held, &mut open.list);
        let focus = list.filter(|f| open.list == Some(OpenList::System(*f)));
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
        self.state.prefs.twelve_hour = on;
        self.state.clock.twelve_hour = on;
    }

    pub(super) fn set_twelve_hour(&mut self, on: bool) -> Commands {
        self.use_twelve_hour(on);
        let format = if on { "12h" } else { "24h" };
        self.desktop_setting("org.gnome.desktop.interface", "clock-format", format);
        self.remember_prefs();
        redraw()
    }

    pub(super) fn set_auto_zone(&mut self, on: bool) -> Commands {
        self.state.prefs.auto_zone = on;
        if on {
            if let Some(open) = &mut self.state.settings {
                open.list = None;
            }
            self.tell(Command::Locate);
        }
        self.remember_prefs();
        redraw()
    }

    /// GeoClue answered with where the machine is.
    pub(super) fn located(&mut self, latitude: f64, longitude: f64) {
        if !self.state.prefs.auto_zone {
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
            open.list = None;
        }
        self.state.catalog.locales.language = language;
        self.state.catalog.locales.formats = formats;
        self.save_locales(now)
    }

    pub(super) fn set_measure(&mut self, measure: Measure, now: Instant) -> Commands {
        self.state.catalog.locales.measure = measure;
        self.save_locales(now)
    }

    /// Keep the choice for the next sign-in; the shell's own units follow now.
    fn save_locales(&mut self, now: Instant) -> Commands {
        if self.state.backend == BackendMode::RealServices
            && let Some(dir) = xdg::config_home()
            && !self.state.catalog.locales.save(&dir)
        {
            return self.system_note("Could not save the language", now);
        }
        // The shell's own units follow now, answered by `Event::Imperial`.
        self.tell(Command::ReadMeasurement(Some(
            self.state.catalog.locales.measurement(),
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
}
