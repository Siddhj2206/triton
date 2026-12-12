use super::*;
/// What idle dimming and the battery have asked of the power service.
#[derive(Debug, Default)]
pub(in crate::shell) struct PowerWatch {
    /// The lowest battery level warned about this discharge.
    pub(in crate::shell) battery_warned: Option<u8>,
    /// The last hold on power saver asked for, until the service answers.
    pub(in crate::shell) saver_asked: Option<bool>,
    /// The brightness to go back to after idle dimming.
    pub(in crate::shell) dimmed_from: Option<u8>,
}

impl TritonShell {
    /// Dim, then lock and screens off, then suspend, each when Settings says;
    /// the light comes back on the first input.
    pub(super) fn idle(&mut self, step: Idle) -> Commands {
        let mut cmds = Vec::new();
        let lock_later = TimerTag::AutoLock;
        match step {
            // Once locked, the screens go off sooner, whatever holds idling off.
            Idle::Waited(minutes)
                if self.lock_state().is_locked() && minutes == self.locked_off() =>
            {
                self.niri_action(NiriAction::PowerOffMonitors);
            }
            Idle::Waited(_) if self.state.prefs.keep_awake.on() => {}
            Idle::Waited(minutes) => {
                if minutes == self.state.prefs.dim_after
                    && let Some(level) = self.state.system.brightness
                    && self.power.dimmed_from.is_none()
                {
                    self.power.dimmed_from = Some(level);
                    self.backlight((level * 3 / 10).max(1));
                }
                if minutes == self.state.prefs.blank_after {
                    if self.state.prefs.auto_lock && self.state.prefs.lock_delay == 0 {
                        cmds.extend(self.lock_screen().unwrap_or_default());
                    } else if self.state.prefs.auto_lock {
                        cmds.push(AppCommand::ScheduleTimer {
                            tag: lock_later,
                            delay: Duration::from_secs(u64::from(self.state.prefs.lock_delay)),
                        });
                    }
                    self.niri_action(NiriAction::PowerOffMonitors);
                }
                let on_battery = (self.state.system.power.battery.as_ref())
                    .is_some_and(|battery| !battery.charging);
                let after = self.state.prefs.suspend;
                let wanted = if on_battery {
                    after.battery
                } else {
                    after.mains
                };
                if minutes == wanted {
                    // logind says it is about to sleep, and that locks.
                    self.tell(Command::Session(SessionAction::Suspend));
                }
            }
            // niri turns the screens back on by itself.
            Idle::Active => {
                cmds.push(AppCommand::CancelTimer(lock_later));
                if let Some(level) = self.power.dimmed_from.take() {
                    self.backlight(level);
                }
            }
        }
        cmds
    }

    /// Minutes idle on the lock screen before the screens go off, for the
    /// power the machine is on; 0 for never sooner than usual.
    fn locked_off(&self) -> u32 {
        let on_battery = (self.state.system.power.battery.as_ref()).is_some_and(|b| !b.charging);
        let after = self.state.prefs.locked_off;
        if on_battery {
            after.battery
        } else {
            after.mains
        }
    }

    /// Set the brightness without the OSD that a user's change gets.
    fn backlight(&mut self, level: u8) {
        self.state.system.brightness = Some(level);
        self.tell(Command::SetBrightness(level));
    }
}
impl TritonShell {
    /// GNOME's Automatic Power Saver: hold power saver while the battery is
    /// low and not charging, and let go once it charges, which brings the
    /// mode before back.
    pub(in crate::shell) fn hold_saver(&mut self) {
        let power = &self.state.system.power;
        let low = power
            .battery
            .is_some_and(|b| !b.charging && b.percent <= LOW_BATTERY);
        let wanted = self.state.prefs.low_battery_saver
            && low
            && power.profiles.contains(&PowerProfile::PowerSaver);
        if wanted != power.saver_held && self.power.saver_asked != Some(wanted) {
            self.power.saver_asked = Some(wanted);
            self.tell(Command::HoldPowerSaver(wanted));
        }
    }

    /// The first reading counts: logging in on an empty battery should say so.
    pub(super) fn watch_battery(&mut self) -> Commands {
        self.hold_saver();
        let battery = self.state.system.power.battery;
        if let Some(warning) = battery_warning(&mut self.power.battery_warned, battery) {
            self.play(Sound::LowBattery);
            return self.show_osd(warning, None);
        }
        let plugged = battery.is_none_or(|b| b.charging);
        if plugged && self.osd_shows(|p| matches!(p, OsdPayload::LowBattery { .. })) {
            return self.hide_osd();
        }
        Vec::new()
    }
}
