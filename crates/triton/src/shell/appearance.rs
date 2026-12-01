//! The light and dark schedule, and the cursor and icon themes.

use std::time::Instant;

use jiff::Zoned;
use triton_design::color::Variant;
use triton_engine::AppCommand;

use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::niri_config;
use crate::schedule::Schedule;
use crate::state::{BackendMode, ShellEvent};
use crate::themes::{self, Installed};

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// Switch between light and dark when day turns to night or back; a change
    /// by hand lasts until the next turn.
    pub(super) fn follow_schedule(&mut self, now: Instant) -> Commands {
        let day = self.state.theme_schedule.is_day(&Zoned::now());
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
        self.handle_event(event, now)
    }

    pub(super) fn set_schedule(&mut self, schedule: Schedule, now: Instant) -> Commands {
        self.state.theme_schedule = schedule;
        self.was_day = None;
        self.remember_prefs();
        self.follow_schedule(now)
    }

    /// What the Appearance page offers and holds.
    pub(super) fn read_themes(&mut self) {
        self.state.themes = Installed::read();
        if let Some(dir) = self.niri_dir() {
            self.state.cursor = niri_config::read_cursor(&dir);
        }
        if self.state.backend == BackendMode::RealServices {
            let names = triton_services::icons::Theme::current().names;
            self.state.icon_theme = names.into_iter().next();
        }
    }

    pub(super) fn set_cursor(&mut self, theme: String, size: u8, now: Instant) -> Commands {
        let mut cmds = Vec::new();
        if let Some(dir) = self.niri_dir() {
            let name = theme.clone();
            let write = move || niri_config::write_cursor(&dir, &name, size);
            cmds = self.write_niri("Could not save the cursor", write, now);
            themes::set_gsettings("cursor-theme", theme.clone());
            themes::set_gsettings("cursor-size", size.to_string());
        }
        self.state.cursor = (theme, size);
        cmds
    }

    pub(super) fn set_icon_theme(&mut self, name: String) -> Commands {
        if self.state.backend == BackendMode::RealServices
            && let Some(sync) = &self.theme_sync
        {
            if !themes::write_gtk_icon_theme(&sync.config_root, &name) {
                self.unsaid.push("Could not set the icon theme");
            }
            themes::set_gsettings("icon-theme", name.clone());
        }
        self.state.icon_theme = Some(name);
        self.state.pictures.forget_icons();
        self.refresh_pictures();
        vec![AppCommand::RedrawAll]
    }
}
