//! The light and dark schedule, and the cursor and icon themes.

use std::path::PathBuf;
use std::time::Instant;

use jiff::Zoned;
use triton_design::color::Variant;
use triton_engine::AppCommand;

use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::niri::owned;
use crate::schedule::Schedule;
use crate::state::{BackendMode, ShellEvent};
use crate::theme::installed::{self, Installed};

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// Switch between light and dark when day turns to night or back; a change
    /// by hand lasts until the next turn.
    pub(super) fn follow_schedule(&mut self, now: Instant) -> Commands {
        let day = self.state.prefs.theme_schedule.is_day(&Zoned::now());
        if day == self.was_day {
            return Vec::new();
        }
        self.was_day = day;
        let Some(day) = day else {
            return Vec::new();
        };
        let variant = if day { Variant::Light } else { Variant::Dark };
        if variant == self.state.theme.variant {
            return Vec::new();
        }
        let event = ShellEvent::ApplyTheme {
            scheme: None,
            variant: Some(variant),
            mean_luminance: None,
        };
        self.dispatch_event(event, now)
    }

    pub(super) fn set_schedule(&mut self, schedule: Schedule, now: Instant) -> Commands {
        self.state.prefs.theme_schedule = schedule;
        self.was_day = None;
        self.remember_prefs();
        self.follow_schedule(now)
    }

    /// What the Appearance page offers and holds.
    pub(super) fn read_themes(&mut self) {
        self.state.catalog.themes = Installed::read();
        self.read_niri();
        if self.state.backend == BackendMode::RealServices {
            let names = triton_services::icons::Theme::current().names;
            self.state.icon_theme = names.into_iter().next();
        }
    }

    pub(super) fn set_cursor(&mut self, theme: String, size: u8) -> Commands {
        self.state.cursor = (theme.clone(), size);
        let interface = crate::accessibility::INTERFACE;
        self.desktop_setting(interface, "cursor-theme", theme.clone());
        self.desktop_setting(interface, "cursor-size", size.to_string());
        let write = move |dir: PathBuf| owned::write_cursor(&dir, &theme, size);
        self.write_niri(
            Target::Niri,
            "cursor.kdl",
            "Could not save the cursor",
            write,
        );
        Vec::new()
    }

    pub(super) fn set_icon_theme(&mut self, name: String) -> Commands {
        if self.state.backend == BackendMode::RealServices
            && let Some(sync) = &self.theme_sync
        {
            let root = sync.config_root.clone();
            let theme = name.clone();
            let work = move || {
                installed::write_gtk_icon_theme(&root, &theme)
                    .then_some(())
                    .ok_or_else(|| "not written".to_owned())
            };
            let key = sync.config_root.join("gtk-3.0").join("settings.ini");
            self.write(Target::Other, key, "Could not set the icon theme", work);
        }
        self.desktop_setting(crate::accessibility::INTERFACE, "icon-theme", name.clone());
        self.state.icon_theme = Some(name);
        self.state.pictures.forget_icons();
        self.refresh_pictures();
        vec![AppCommand::RedrawAll]
    }
}
