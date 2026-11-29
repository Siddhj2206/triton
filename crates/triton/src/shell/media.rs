//! Media: the players' updates, the popover's controls, media keys, and the
//! two timers (fading a long pause, moving the popover's clock).

use std::time::{Duration, Instant};

use triton_engine::AppCommand;
use triton_services::{Command, MediaAction, MediaPlayer};

use super::{SurfaceId, TritonShell};
use crate::media::{MediaMsg, PAUSE_FADE, next_repeat};
use crate::osd::OsdPayload;
use crate::panel::{PanelKind, media};
use crate::timer::TimerTag;

type Commands = Vec<AppCommand<SurfaceId>>;

/// The popover's clock moves this often.
const POSITION_TICK: Duration = Duration::from_secs(1);
/// A player takes a moment to report what a media key did.
const ANNOUNCE_AFTER: Duration = Duration::from_millis(250);

impl TritonShell {
    fn popover_open(&self) -> bool {
        self.state
            .panel
            .as_ref()
            .is_some_and(|p| p.is_open() && p.kind() == PanelKind::Media)
    }

    fn current_player(&self) -> Option<&MediaPlayer> {
        self.state.media.current(&self.state.system.media)
    }

    /// The players reported something new.
    pub(super) fn players_changed(&mut self, now: Instant) -> Commands {
        let was_faded = self.state.media.faded;
        self.state.media.sync(&self.state.system.media, now);
        let mut cmds = Vec::new();
        if self.popover_open() && self.state.system.media.is_empty() {
            cmds.extend(self.close_panel(now));
        }
        cmds.extend(self.arm_media_timers(was_faded));
        cmds
    }

    /// A pause starts the clock that takes the pill away; playing stops it.
    fn arm_media_timers(&mut self, was_faded: bool) -> Commands {
        let fade = TimerTag::MediaFade.to_u32();
        let (any, playing) = self
            .current_player()
            .map_or((false, false), |p| (true, p.playing));
        let mut cmds = Vec::new();
        if !any || playing {
            self.fade_armed = false;
            cmds.push(AppCommand::CancelTimer(fade));
        } else if !self.fade_armed && (!self.state.media.faded || was_faded) {
            self.fade_armed = true;
            cmds.push(AppCommand::ScheduleTimer {
                tag: fade,
                delay: PAUSE_FADE,
            });
        }
        let tick = TimerTag::MediaTick.to_u32();
        cmds.push(if playing && self.popover_open() {
            AppCommand::ScheduleTimer {
                tag: tick,
                delay: POSITION_TICK,
            }
        } else {
            AppCommand::CancelTimer(tick)
        });
        cmds
    }

    pub(super) fn media_faded(&mut self) -> Commands {
        self.fade_armed = false;
        let paused = self.current_player().is_some_and(|p| !p.playing);
        if paused && !self.popover_open() {
            self.state.media.faded = true;
        }
        vec![AppCommand::RedrawAll]
    }

    pub(super) fn media_ticked(&mut self) -> Commands {
        let mut cmds = self.arm_media_timers(self.state.media.faded);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// The popover opened: start its clock.
    pub(super) fn popover_opened(&mut self) -> Commands {
        self.arm_media_timers(self.state.media.faded)
    }

    pub(super) fn update_media(
        &mut self,
        id: Option<SurfaceId>,
        msg: MediaMsg,
        now: Instant,
    ) -> Commands {
        let command = match msg {
            MediaMsg::Open => {
                let output = id.and_then(|id| self.output_name(id.output).map(str::to_owned));
                // Nothing to show without a player.
                return if self.current_player().is_some() {
                    self.toggle_panel(PanelKind::Media, output, now)
                } else {
                    Vec::new()
                };
            }
            MediaMsg::Choose(player) => {
                self.state.media.choose(player);
                let mut cmds = self.arm_media_timers(true);
                self.refresh_pictures();
                cmds.push(AppCommand::RedrawAll);
                return cmds;
            }
            MediaMsg::Key(press) => {
                let message = self
                    .current_player()
                    .and_then(|player| media::key_message(&press, player));
                return match message {
                    Some(message) => self.update_media(id, message, now),
                    None => Vec::new(),
                };
            }
            MediaMsg::Act(player, action) => Some(Command::Media(player, action)),
            MediaMsg::Seek(player, permille) => {
                let length = self.player(&player).map(|p| p.length_us);
                length.map(|length| {
                    let position = length / 1000 * u64::from(permille);
                    Command::SeekMedia(player, position)
                })
            }
            MediaMsg::Shuffle(player) => {
                let on = self.player(&player).and_then(|p| p.shuffle);
                on.map(|on| Command::SetShuffle(player, !on))
            }
            MediaMsg::Repeat(player) => {
                let mode = self.player(&player).and_then(|p| p.repeat);
                mode.map(|mode| Command::SetRepeat(player, next_repeat(mode)))
            }
            MediaMsg::Volume(player, volume) => Some(Command::SetMediaVolume(player, volume)),
        };
        let mut cmds = command.map_or_else(Vec::new, |c| self.send(c, now));
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn player(&self, id: &str) -> Option<&MediaPlayer> {
        self.state.system.media.iter().find(|p| p.id == id)
    }

    /// A media key. The bar stays hidden, so the OSD says what is playing.
    pub(super) fn media_key(&mut self, action: MediaAction, now: Instant) -> Option<Commands> {
        let id = self.current_player()?.id.clone();
        let mut cmds = self.send(Command::Media(id, action), now);
        cmds.push(AppCommand::ScheduleTimer {
            tag: TimerTag::MediaAnnounce.to_u32(),
            delay: ANNOUNCE_AFTER,
        });
        Some(cmds)
    }

    pub(super) fn announce_track(&mut self, now: Instant) -> Commands {
        let Some(player) = self.current_player() else {
            return Vec::new();
        };
        let payload = OsdPayload::Track {
            title: player.title.clone(),
            artist: player.artist.clone(),
            playing: player.playing,
        };
        self.show_osd(payload, None, now)
    }
}
