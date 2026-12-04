//! Night light: the user's switch, the hours it keeps and how warm it is.

use jiff::Zoned;
use triton_engine::AppCommand;
use triton_services::Command;

use super::events::redraw;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::schedule::Schedule;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// Warm the screen, or stop, as the switch and the hours say.
    pub(super) fn follow_night(&mut self) {
        if self.state.system.night_light.is_none() {
            return;
        }
        let night = match self.state.prefs.night_schedule {
            Schedule::Off => true,
            hours => hours.is_day(&Zoned::now()) == Some(false),
        };
        let wanted = self.state.prefs.night_light && night;
        if wanted == self.night_applied {
            return;
        }
        self.night_applied = wanted;
        if wanted {
            let kelvin = self.state.prefs.night_temperature;
            self.tell(Command::SetNightLightTemperature(kelvin));
        }
        self.tell(Command::SetNightLight(wanted));
    }

    /// The user's switch; the screen follows within its hours.
    pub(super) fn switch_night(&mut self, on: bool) -> Commands {
        if self.state.system.night_light.is_none() {
            return Vec::new();
        }
        self.state.prefs.night_light = on;
        self.state.system.night_light = Some(on);
        self.remember_prefs();
        self.follow_night();
        redraw()
    }

    pub(super) fn set_night_schedule(&mut self, schedule: Schedule) -> Commands {
        self.state.prefs.night_schedule = schedule;
        self.remember_prefs();
        self.follow_night();
        Vec::new()
    }

    pub(super) fn set_night_temperature(&mut self, kelvin: u32) -> Commands {
        self.state.prefs.night_temperature = kelvin;
        self.remember_prefs();
        self.tell(Command::SetNightLightTemperature(kelvin));
        Vec::new()
    }
}
