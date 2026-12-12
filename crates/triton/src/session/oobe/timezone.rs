use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimezoneMsg {
    ToggleNtp,
    TzSearchKey(KeyPress),
    SelectTimezone(String),
}

pub(super) struct TimezoneState {
    pub(super) auto_ntp: bool,
    pub(super) zones: Vec<String>,
    pub(super) tz_search: TextInputState,
    pub(super) selected_tz: String,
}

impl OobeApp {
    pub(super) fn update_timezone(&mut self, msg: TimezoneMsg) -> bool {
        match msg {
            TimezoneMsg::ToggleNtp => {
                self.timezone.auto_ntp = !self.timezone.auto_ntp;
                (self.dispatch)(OobeTask::SetNtp(self.timezone.auto_ntp));
            }
            TimezoneMsg::TzSearchKey(press) => {
                self.timezone.tz_search.apply_key(&press.to_event());
            }
            TimezoneMsg::SelectTimezone(zone) => {
                self.timezone.selected_tz = zone.clone();
                (self.dispatch)(OobeTask::SetTimezone(zone));
            }
        }
        false
    }
}
