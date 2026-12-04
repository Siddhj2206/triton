//! Caffeinate: nothing dims, locks or suspends for being idle, until turned
//! off or for a while, and if asked not with the lid closed either
//! (dux-shell's keep awake, `SessionService.qml`).

use std::time::{Duration, Instant};

use triton_engine::AppCommand;

use super::events::redraw;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::prefs::Timed;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// Unix seconds now, by the shell's clock.
    fn wall_now(&self, now: Instant) -> i64 {
        self.state.clock.timestamp(now).as_second()
    }

    pub(super) fn set_keep_awake(&mut self, wanted: Timed, now: Instant) -> Commands {
        let wanted = wanted.at(self.wall_now(now));
        let was = self.state.prefs.keep_awake;
        self.state.prefs.keep_awake = wanted;
        if was.on() != wanted.on() {
            self.hold_keys();
        }
        self.remember_prefs();
        let mut cmds = self.follow_keep_awake(now);
        cmds.extend(redraw());
        cmds
    }

    /// For `minutes`, or until turned off for none.
    pub(super) fn keep_awake_for(&mut self, minutes: u32, now: Instant) -> Commands {
        self.state.keep_awake_chosen = Some(minutes);
        let wanted = if minutes == 0 {
            Timed::On
        } else {
            Timed::Until(self.wall_now(now) + i64::from(minutes) * 60)
        };
        self.set_keep_awake(wanted, now)
    }

    /// The tile: off if on, else on until turned off.
    pub(super) fn toggle_keep_awake(&mut self, now: Instant) -> Commands {
        let wanted = if self.state.prefs.keep_awake.on() {
            Timed::Off
        } else {
            Timed::On
        };
        self.set_keep_awake(wanted, now)
    }

    pub(super) fn set_keep_awake_lid(&mut self, on: bool) -> Commands {
        self.state.prefs.keep_awake_lid = on;
        self.hold_keys();
        self.remember_prefs();
        redraw()
    }

    /// Turn Caffeinate off if its time is up, else look again when it is.
    /// A timer does not count time asleep, so waking looks again too.
    pub(super) fn follow_keep_awake(&mut self, now: Instant) -> Commands {
        let Timed::Until(end) = self.state.prefs.keep_awake else {
            return Vec::new();
        };
        let left = end - self.wall_now(now);
        if left <= 0 {
            return self.set_keep_awake(Timed::Off, now);
        }
        let left = Duration::from_secs(u64::try_from(left).unwrap_or(0));
        vec![AppCommand::ScheduleTimer {
            tag: TimerTag::KeepAwake,
            delay: left,
        }]
    }
}

#[cfg(test)]
mod tests {
    use triton_engine::ShellApp;
    use triton_services::Command;

    use super::*;
    use crate::BackendMode;
    use crate::clock::Clock;

    #[test]
    fn a_set_time_runs_out_and_the_lid_is_held_meanwhile() {
        let start = Instant::now();
        let mut shell = TritonShell::new(BackendMode::Fake);
        shell.set_bar_clock(Clock::fixed(1_796_100_000, 0, 0, start));
        let _ = shell.set_keep_awake_lid(true);
        let cmds = shell.keep_awake_for(30, start);
        assert_eq!(
            shell.state.prefs.keep_awake,
            Timed::Until(1_796_100_000 + 30 * 60)
        );
        assert!(cmds.contains(&AppCommand::ScheduleTimer {
            tag: TimerTag::KeepAwake,
            delay: Duration::from_secs(30 * 60),
        }));
        assert!(shell.sent_commands().contains(&Command::HoldKeys {
            power: false,
            lid: true
        }));
        // Still on a minute in; off once the half hour is up.
        let _ = shell.on_timer(TimerTag::KeepAwake, start + Duration::from_secs(60));
        assert!(shell.state.prefs.keep_awake.on());
        let _ = shell.on_timer(TimerTag::KeepAwake, start + Duration::from_secs(31 * 60));
        assert_eq!(shell.state.prefs.keep_awake, Timed::Off);
        assert_eq!(
            shell.sent_commands().last(),
            Some(&Command::HoldKeys {
                power: false,
                lid: false
            })
        );
    }

    #[test]
    fn the_tile_turns_it_on_until_turned_off() {
        let now = Instant::now();
        let mut shell = TritonShell::new(BackendMode::Fake);
        let _ = shell.toggle_keep_awake(now);
        assert_eq!(shell.state.prefs.keep_awake, Timed::On);
        let _ = shell.toggle_keep_awake(now);
        assert_eq!(shell.state.prefs.keep_awake, Timed::Off);
    }

    #[test]
    fn do_not_disturb_for_a_while_ends_and_is_kept_meanwhile() {
        let start = Instant::now();
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("dnd");
        let mut shell = TritonShell::new(BackendMode::Fake);
        shell.set_bar_clock(Clock::fixed(1_796_100_000, 0, 0, start));
        shell.set_dnd_file(file.clone());
        let cmds = shell.dnd_for(
            crate::surfaces::notifications::card::DndFor::Minutes(60),
            start,
        );
        assert!(shell.state.inbox.dnd);
        assert!(cmds.contains(&AppCommand::ScheduleTimer {
            tag: TimerTag::DndEnds,
            delay: Duration::from_secs(3600),
        }));
        let end = 1_796_100_000 + 3600;
        assert_eq!(shell.state.dnd_until, Some(end));
        assert_eq!(
            std::fs::read_to_string(&file).expect("kept"),
            format!("until {end}")
        );
        // A restart picks it up again.
        let mut again = TritonShell::new(BackendMode::Fake);
        again.set_dnd_file(file.clone());
        assert_eq!(again.state.dnd_until, Some(end));
        let _ = shell.on_timer(TimerTag::DndEnds, start + Duration::from_secs(3601));
        assert!(!shell.state.inbox.dnd);
        assert_eq!(std::fs::read_to_string(&file).expect("kept"), "off");
    }

    #[test]
    fn the_morning_is_the_next_eight_oclock() {
        let now = Instant::now();
        // 1_796_100_000 is 04:40 UTC.
        let clock = Clock::fixed(1_796_100_000, 0, 0, now);
        assert_eq!(
            clock.next_at_hour(8, now),
            1_796_100_000 + (3 * 3600 + 20 * 60)
        );
        let late = Clock::fixed(1_796_100_000 + 6 * 3600, 0, 0, now);
        assert_eq!(
            late.next_at_hour(8, now),
            1_796_100_000 + (27 * 3600 + 20 * 60)
        );
    }
}
