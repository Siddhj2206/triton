//! The weather: what Settings holds of it, kept in a file, and what the
//! service is asked for.

use std::path::PathBuf;
use std::time::Instant;

use triton_engine::AppCommand;
use triton_services::{Command, Place};

use super::events::redraw;
use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::fs_util;
use crate::settings::WeatherMsg;
use crate::state::BackendMode;
use crate::weather::WeatherPrefs;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// What a place found by GeoClue is called: it has no name.
const HERE: &str = "Current location";

impl TritonShell {
    /// Read the choices kept in `file`, and keep them there from now on.
    pub fn set_weather_file(&mut self, file: PathBuf) {
        if let Ok(held) = std::fs::read_to_string(&file) {
            self.state.weather = WeatherPrefs::parse(&held);
        }
        self.weather_file = Some(file);
    }

    /// Start reporting, once the services are up.
    pub fn follow_weather(&mut self) {
        let wanted = self.state.weather.wanted();
        if wanted.is_some() {
            self.tell(Command::SetWeather(wanted));
        }
        if self.state.weather.show && self.state.weather.automatic {
            self.tell(Command::Locate);
        }
    }

    /// Temperatures and wind as the locale measures them.
    pub fn use_locale_units(&mut self) {
        let chosen = triton_services::xdg::config_home()
            .and_then(|dir| crate::locale::chosen_measurement(&dir));
        self.state.imperial = crate::locale::imperial(chosen.as_deref());
    }

    /// The machine may have woken or reconnected somewhere else.
    pub(super) fn refresh_weather(&mut self) {
        if self.state.weather.wanted().is_some() {
            self.tell(Command::RefreshWeather);
        }
        if self.state.weather.show && self.state.weather.automatic {
            self.tell(Command::Locate);
        }
    }

    /// GeoClue answered with where the machine is.
    pub(super) fn weather_located(&mut self, latitude: f64, longitude: f64) {
        if !self.state.weather.automatic {
            return;
        }
        let place = Place {
            name: HERE.to_owned(),
            region: String::new(),
            latitude: (latitude * 1e4).round() as i32,
            longitude: (longitude * 1e4).round() as i32,
        };
        if self.state.weather.place.as_ref() != Some(&place) {
            self.state.weather.place = Some(place);
            self.keep_weather();
            let wanted = self.state.weather.wanted();
            self.tell(Command::SetWeather(wanted));
        }
    }

    fn keep_weather(&mut self) {
        if self.state.backend == BackendMode::RealServices
            && let Some(file) = self.weather_file.clone()
        {
            let contents = self.state.weather.write();
            let to = file.clone();
            let work = move || {
                fs_util::private_write(&to, &contents)
                    .map_err(|(op, _, err)| format!("{op}: {err}"))
            };
            self.write(
                Target::Other,
                file,
                "Could not save the weather settings",
                work,
            );
        }
    }

    pub(super) fn update_weather(&mut self, msg: WeatherMsg, now: Instant) -> Commands {
        let before = self.state.weather.clone();
        match msg {
            WeatherMsg::Show(on) => self.state.weather.show = on,
            WeatherMsg::Units(units) => self.state.weather.units = units,
            WeatherMsg::Automatic(on) => {
                self.state.weather.automatic = on;
                if on {
                    self.tell(Command::Locate);
                }
            }
            WeatherMsg::Choose(place) => {
                self.state.weather.place = Some(place);
                self.state.weather.automatic = false;
                if let Some(open) = &mut self.state.settings {
                    open.weather.clear();
                }
            }
            WeatherMsg::Typed(_) | WeatherMsg::Search => {
                let query = self
                    .state
                    .settings
                    .as_mut()
                    .and_then(|open| open.weather.update(msg));
                return match query {
                    Some(query) => self.send(Command::SearchPlaces(query), now),
                    None => redraw(),
                };
            }
        }
        if self.state.weather == before {
            return redraw();
        }
        self.keep_weather();
        if self.state.weather.wanted() == before.wanted() {
            return redraw();
        }
        let wanted = self.state.weather.wanted();
        let mut cmds = self.send(Command::SetWeather(wanted), now);
        cmds.extend(redraw());
        cmds
    }
}
