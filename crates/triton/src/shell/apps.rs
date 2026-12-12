//! The Apps page: the applications that open things and start with the
//! session.

use std::path::PathBuf;
use std::time::Instant;

use tracing::warn;
use triton_engine::AppCommand;
use triton_services::defaults::{self, Kind};
use triton_services::xdg;

use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::state::BackendMode;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// One choice on the Apps page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppChoice {
    Default(Kind, String),
    Autostart(String, bool),
    AddAutostart(String),
    RemoveAutostart(String),
}

impl TritonShell {
    /// The user's configuration directory, only when this is the real session.
    fn app_config(&self) -> Option<PathBuf> {
        if self.state.backend != BackendMode::RealServices {
            return None;
        }
        Some(self.theme_sync.as_ref()?.config_root.clone())
    }

    pub(super) fn read_default_apps(&mut self) {
        let Some(config) = self.app_config() else {
            return;
        };
        let lists = defaults::lists(&config, &xdg::data_dirs());
        self.state.catalog.default_apps = Kind::ALL
            .map(|kind| (kind, defaults::chosen(kind, &lists)))
            .to_vec();
        self.state.catalog.autostart = defaults::autostart(&config);
    }

    pub(super) fn choose_app(&mut self, choice: AppChoice, now: Instant) -> Commands {
        let Some(config) = self.app_config() else {
            return Vec::new();
        };
        let apps = self.state.apps.clone();
        let find = |id: &str| apps.iter().find(|app| app.id == id);
        let done = match &choice {
            AppChoice::Default(kind, id) => {
                find(id).map(|app| defaults::choose(&config, *kind, app))
            }
            AppChoice::Autostart(id, on) => Some(defaults::set_autostart(&config, id, *on)),
            AppChoice::AddAutostart(id) => {
                find(id).map(|app| defaults::add_autostart(&config, &xdg::data_dirs(), app))
            }
            AppChoice::RemoveAutostart(id) => Some(defaults::remove_autostart(&config, id)),
        };
        self.read_default_apps();
        match done {
            Some(Err(err)) => {
                warn!(%err, ?choice, "could not change the applications");
                self.system_note("Could not save the app setting", now)
            }
            _ => Vec::new(),
        }
    }
}
