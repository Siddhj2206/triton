//! The seam to the system: commands go out, updates come back, and changes
//! worth announcing raise the OSD.
//!
//! The fake backend answers its own commands so every control works without a
//! machine behind it.

use std::collections::HashSet;
use std::sync::Arc;
use std::thread;
use std::time::{Instant, SystemTime};

use tracing::warn;
use triton_engine::AppCommand;
use triton_services::{
    Audio, AudioDevice, Battery, ClipContent, Command, Event, Failure, Idle, KeyboardLight,
    LinkState, Locks, Notification, NotificationImage, Power, PowerProfile, SessionAction,
    SystemState, TrayIcon, Update, apps, fake, xdg,
};

use super::events::redraw;
use super::{Recorder, SurfaceId, TritonShell};
use crate::media;
use crate::niri::ipc::NiriAction;
use crate::pictures::{self, PictureKey};
use crate::settings::{self, Page};
use crate::sounds::Sound;
use crate::state::{BackendMode, ShellEvent};
use crate::surfaces::notifications::card;
use crate::surfaces::osd::{OsdPayload, Switch};
use crate::surfaces::panel::{PanelKind, PanelView};
use crate::timer::TimerTag;
use std::time::Duration;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// Charges that warn, once each per discharge.
const BATTERY_WARNINGS: [u8; 3] = [5, 10, 20];
/// `UPower`'s low battery, where GNOME turns power saver on.
const LOW_BATTERY: u8 = 20;

/// The OSD worth showing for the difference between `old` and `new`. Values
/// appearing for the first time are not news.
#[cfg(test)]
fn announcement(old: &SystemState, new: &SystemState) -> Option<OsdPayload> {
    announcement_from(
        Some(&old.audio),
        old.airplane,
        (
            old.power.active_profile,
            old.power.saver_held,
            old.power.keyboard_light,
        ),
        old.brightness,
        new,
    )
}

fn announcement_from(
    audio_before: Option<&Audio>,
    airplane_before: Option<bool>,
    power_before: (Option<PowerProfile>, bool, Option<KeyboardLight>),
    brightness_before: Option<u8>,
    new: &SystemState,
) -> Option<OsdPayload> {
    if let Some(was) = audio_before {
        let is = &new.audio;
        if was.available && is.available {
            if was.mic_muted != is.mic_muted {
                return Some(OsdPayload::Mic {
                    muted: is.mic_muted,
                });
            }
            if let (Some(was), Some(is)) = (default_output(was), default_output(is))
                && was.id != is.id
            {
                return Some(OsdPayload::Output {
                    name: is.label.clone(),
                    headphones: headphones(is),
                });
            }
            if (was.volume, was.muted) != (is.volume, is.muted) {
                return Some(OsdPayload::Volume {
                    level: f32::from(is.volume) / 100.0,
                    muted: is.muted,
                });
            }
            if was.mic_volume != is.mic_volume && !is.mic_muted {
                return Some(OsdPayload::MicLevel {
                    level: f32::from(is.mic_volume) / 100.0,
                });
            }
        }
    }
    if let (Some(was), Some(is)) = (airplane_before, new.airplane)
        && was != is
    {
        return Some(OsdPayload::Toggle {
            what: Switch::Airplane,
            on: is,
        });
    }
    // Power saver held for a low battery has its own warning.
    let (was_profile, was_saver_held, was_kbd) = power_before;
    let is = &new.power;
    if let (Some(from), Some(to)) = (was_profile, is.active_profile)
        && from != to
        && was_saver_held == is.saver_held
    {
        return Some(OsdPayload::PowerMode { mode: to.into() });
    }
    if let (Some(was), Some(is)) = (was_kbd, new.power.keyboard_light)
        && was != is
    {
        return Some(OsdPayload::KeyboardLight {
            level: f32::from(is.level) / f32::from(is.max),
        });
    }
    if let (Some(was), Some(is)) = (brightness_before, new.brightness)
        && was != is
    {
        return Some(OsdPayload::Brightness {
            level: f32::from(is) / 100.0,
        });
    }
    None
}

/// A lock key pressed: shown even over Quick Settings, which has no say in
/// them.
#[cfg(test)]
fn lock_news(old: &SystemState, new: &SystemState) -> Option<OsdPayload> {
    lock_news_from(old.locks, new.locks)
}

fn lock_news_from(was: Locks, is: Locks) -> Option<OsdPayload> {
    let changed = |was: Option<bool>, is: Option<bool>| match (was, is) {
        (Some(was), Some(is)) if was != is => Some(is),
        _ => None,
    };
    if let Some(on) = changed(was.caps, is.caps) {
        return Some(OsdPayload::Toggle {
            what: Switch::CapsLock,
            on,
        });
    }
    changed(was.num, is.num).map(|on| OsdPayload::Toggle {
        what: Switch::NumLock,
        on,
    })
}

fn default_output(audio: &Audio) -> Option<&AudioDevice> {
    audio.outputs.iter().find(|d| d.is_default)
}

/// Headphones or a headset, by what it or the port in use is called.
fn headphones(device: &AudioDevice) -> bool {
    let named = |s: &str| {
        let s = s.to_ascii_lowercase();
        s.contains("headphone") || s.contains("headset") || s.contains("earbud")
    };
    named(&device.label)
        || device
            .port
            .as_ref()
            .and_then(|p| device.ports.iter().find(|q| &q.name == p))
            .is_some_and(|p| named(&p.name) || named(&p.label))
}

/// The warning this reading calls for. `warned` is the lowest level already
/// warned about; the charger clears it.
fn battery_warning(warned: &mut Option<u8>, battery: Option<Battery>) -> Option<OsdPayload> {
    let Some(battery) = battery.filter(|b| !b.charging) else {
        *warned = None;
        return None;
    };
    let level = BATTERY_WARNINGS
        .into_iter()
        .find(|&level| battery.percent <= level && warned.is_none_or(|w| level < w))?;
    *warned = Some(level);
    Some(OsdPayload::LowBattery {
        percent: battery.percent,
        minutes: battery
            .seconds_left
            .filter(|&s| s > 0)
            .and_then(|s| u32::try_from(s.div_ceil(60)).ok()),
    })
}

/// What the machine is connected to, if anything.
fn joined(system: &SystemState) -> Option<Option<&str>> {
    let network = &system.network;
    let wifi = network
        .access_points
        .iter()
        .find(|ap| ap.state == LinkState::Connected)
        .map(|ap| ap.ssid.as_str());
    (network.wired_connected || wifi.is_some()).then_some(wifi)
}

#[derive(Default, PartialEq, Eq)]
struct Changes {
    stats: bool,
    processes: bool,
    media: bool,
    clipboard: bool,
    tray: bool,
    account: bool,
    network: bool,
    other: bool,
}
impl Changes {
    fn apply(system: &mut SystemState, updates: Vec<Update>) -> Self {
        let mut changes = Self::default();
        for update in updates {
            let flag = match &update {
                Update::Stats(_) => &mut changes.stats,
                Update::Processes(_) | Update::ProcessDetail(_) => &mut changes.processes,
                Update::Clipboard(_) => &mut changes.clipboard,
                Update::Media(_) => &mut changes.media,
                Update::Tray(_) => &mut changes.tray,
                Update::Account(_) => &mut changes.account,
                Update::Network(_) => &mut changes.network,
                _ => &mut changes.other,
            };
            *flag |= system.apply(update);
        }
        changes
    }
}

impl TritonShell {
    /// Ask the system to do something. The shell's own intents (night
    /// light's hours, the lock screen, answers to its own notes) have their
    /// own methods and never come through here.
    pub(super) fn send(&mut self, command: Command, now: Instant) -> Commands {
        if let Some(services) = self.runtime.services.clone() {
            // Sliders and switches follow the finger, and go back if the
            // service fails.
            let updates = self.state.system.predict(&command);
            for update in &updates {
                self.predicted.hold(update, &self.state.system);
            }
            services.send(command);
            return self.apply_updates(updates, now);
        }
        if self.runtime.simulated_services {
            let updates = fake::apply(&self.state.system, &command, SystemTime::now());
            Recorder::keep(&mut self.recorded.commands, command);
            return self.apply_updates(updates, now);
        }
        warn!(?command, "no services to run command");
        Vec::new()
    }

    pub(super) fn niri_action(&mut self, action: NiriAction) {
        if let Some(sink) = &self.runtime.niri_sink {
            sink.send(action);
        } else {
            // The pretend screens do as they are told; with no niri at all,
            // what would have been sent is kept for the tests.
            if self.state.backend == BackendMode::Fake
                && let NiriAction::ConfigureOutput { output, setup } = &action
                && let Some(display) = self.state.displays.iter_mut().find(|d| d.name == *output)
            {
                display.setup = *setup;
            }
            Recorder::keep(&mut self.recorded.actions, action);
        }
    }

    /// Remember which application new clipboard entries came from. What was
    /// already there when the shell started has none.
    fn note_sources(&mut self, before_ids: &HashSet<u64>) {
        let state = &mut self.state;
        let kept = state.system.clipboard.as_deref().unwrap_or_default();
        state
            .clip_sources
            .retain(|id, _| kept.iter().any(|e| e.id == *id));
        // Nothing is copied from another window while the picker is up.
        let picking = state
            .panel
            .as_ref()
            .is_some_and(|p| p.is_open() && p.kind() == PanelKind::Clipboard);
        let app = state
            .focused_window
            .as_ref()
            .and_then(|w| w.app_id.as_deref());
        let (false, false, Some(app)) = (picking, before_ids.is_empty(), app) else {
            return;
        };
        let name = apps::find_by_app_id(&state.apps, app).map_or(app, |a| a.name.as_str());
        for entry in kept {
            if !before_ids.contains(&entry.id) {
                state.clip_sources.insert(entry.id, name.to_owned());
            }
        }
    }

    pub(super) fn service_event(&mut self, event: Event, now: Instant) -> Commands {
        match event {
            Event::Update(Update::NightLight(ramp)) => {
                // The screen refused what it was just asked for.
                if ramp == Some(false) && self.night_applied {
                    self.night_applied = false;
                    self.state.prefs.night_light = false;
                    self.remember_prefs();
                }
                // What shows is the user's switch, warm now or not.
                let shown = ramp.map(|_| self.state.prefs.night_light);
                let cmds = self.apply_updates(vec![Update::NightLight(shown)], now);
                // Put night light back as it was once it can be had.
                self.follow_night();
                cmds
            }
            Event::Update(update) => {
                self.predicted.reported(&update);
                self.apply_updates(vec![update], now)
            }
            Event::MicLevel(level) => self.mic_level(level),
            Event::Imperial(imperial) => {
                self.state.imperial = imperial;
                redraw()
            }
            Event::LogOut => {
                self.niri_action(NiriAction::Quit);
                Vec::new()
            }
            Event::Notified(note) => self.notified(*note, now),
            Event::NotificationWithdrawn(id) => self.withdrawn(id, now),
            Event::Idle(step) => {
                let mut cmds = self.idle(step);
                cmds.extend(redraw());
                cmds
            }
            Event::LockRequested => self.lock_screen().unwrap_or_default(),
            Event::SleepPending => self.sleep_pending(),
            Event::Woke => {
                if !self.calendar_links.is_empty() {
                    self.tell(Command::RefreshCalendars);
                }
                self.refresh_weather();
                // The machine may have woken somewhere else.
                if self.state.prefs.auto_zone {
                    self.tell(Command::Locate);
                }
                // The time has jumped: draw it and re-aim the clock.
                let mut cmds = vec![self.next_minute(now), AppCommand::RedrawAll];
                // A Caffeinate time may have run out while asleep.
                cmds.extend(self.follow_keep_awake(now));
                cmds.extend(self.follow_dnd(now));
                cmds.extend(self.follow_schedule(now));
                self.follow_night();
                cmds
            }
            Event::PasswordChanged(changed) => {
                if let Some(open) = &mut self.state.settings {
                    open.system.password_changed(changed);
                }
                redraw()
            }
            Event::Located(at) => {
                self.located(at.latitude, at.longitude);
                self.weather_located(at.latitude, at.longitude);
                Vec::new()
            }
            Event::DriveAdded { path, label } => self.drive_added(path, label, now),
            Event::DriveRemoved(path) => self.drive_removed(&path, now),
            Event::DriveBusy { path, apps } => self.drive_busy(path, &apps, now),
            Event::ThunderboltAdded { uid, name, allowed } => {
                self.thunderbolt_added(uid, &name, allowed, now)
            }
            Event::DriveMounted(mountpoint) => {
                self.open_folder(mountpoint);
                Vec::new()
            }
            Event::Failed(failure) => {
                let back = self.predicted.failed(&failure);
                let mut cmds = self.apply_updates(back.into_iter().collect(), now);
                cmds.extend(self.failed(&failure, now));
                cmds
            }
        }
    }

    /// Say what did not happen, as a notification of the shell's own.
    fn failed(&mut self, failure: &Failure, now: Instant) -> Commands {
        let summary = match failure {
            Failure::Session(action) => {
                let what = match action {
                    SessionAction::Lock => "lock",
                    SessionAction::Suspend => "suspend",
                    SessionAction::LogOut => "log out",
                    SessionAction::Restart => "restart",
                    SessionAction::PowerOff => "shut down",
                };
                format!("Could not {what}")
            }
            Failure::BluetoothConnect(name) => format!("Could not connect {name}"),
            Failure::Account => "Could not change the account".to_owned(),
            Failure::Fingerprint => "Could not use the fingerprint reader".to_owned(),
            Failure::Time => "Could not change the time settings".to_owned(),
            Failure::DeviceName => "Could not rename the device".to_owned(),
            Failure::Printer => "Could not change the printer".to_owned(),
            Failure::Process => "Could not end the process".to_owned(),
            Failure::Location => "Could not find the location".to_owned(),
            Failure::Drive => "Could not use the drive".to_owned(),
            Failure::Network => "Could not change the network".to_owned(),
            Failure::VpnImport => "Could not import the VPN".to_owned(),
            Failure::Proxy => "Could not change the proxy".to_owned(),
            Failure::BluetoothSwitch => "Could not change Bluetooth".to_owned(),
            Failure::Airplane => "Could not change airplane mode".to_owned(),
            Failure::Sound => "Could not change the sound".to_owned(),
            Failure::PowerProfile => "Could not change the power mode".to_owned(),
            Failure::ChargeLimit => "Could not set the charge limit".to_owned(),
            Failure::Brightness => "Could not change the brightness".to_owned(),
            Failure::Thunderbolt => "Could not authorize the Thunderbolt device".to_owned(),
            Failure::Media => "The player did not respond".to_owned(),
            Failure::Tray => "The app did not respond".to_owned(),
        };
        self.system_note(summary, now)
    }

    /// Say what could not be done from where nothing can be returned.
    pub(super) fn say_failures(&mut self, now: Instant) -> Commands {
        std::mem::take(&mut self.unsaid)
            .into_iter()
            .flat_map(|summary| self.system_note(summary, now))
            .collect()
    }

    /// Something the shell itself has to say, as a notification.
    pub(super) fn system_note(&mut self, summary: impl Into<String>, now: Instant) -> Commands {
        let summary = summary.into();
        // A dragged slider fails many times over: one note says it.
        let said = self
            .own
            .last_said
            .as_ref()
            .filter(|(text, id)| *text == summary && self.state.inbox.get(*id).is_some())
            .map(|(_, id)| *id);
        let id = said.unwrap_or_else(|| {
            // Counted down from the top, clear of the ids the server hands out.
            self.own.next_id()
        });
        self.own.last_said = Some((summary.clone(), id));
        let note = Notification {
            id,
            app_name: "System".to_owned(),
            summary,
            transient: true,
            ..Notification::default()
        };
        self.notified(note, now)
    }

    /// Send a command whose outcome nothing on screen waits for.
    /// Set a key in GNOME's settings, which GTK and other apps follow.
    pub(super) fn desktop_setting(&mut self, schema: &str, key: &str, value: impl Into<String>) {
        self.tell(Command::SetDesktopSetting {
            schema: schema.to_owned(),
            key: key.to_owned(),
            value: value.into(),
        });
    }

    pub(super) fn tell(&mut self, command: Command) {
        if let Some(services) = &self.runtime.services {
            services.send(command);
        } else if self.runtime.simulated_services {
            Recorder::keep(&mut self.recorded.commands, command);
        }
    }

    fn apply_updates(&mut self, updates: Vec<Update>, now: Instant) -> Commands {
        if updates.is_empty() {
            return Vec::new();
        }
        let has_audio = updates.iter().any(|u| matches!(u, Update::Audio(_)));
        let has_clipboard = updates.iter().any(|u| matches!(u, Update::Clipboard(_)));
        let has_network = updates.iter().any(|u| matches!(u, Update::Network(_)));

        let before_audio = has_audio.then(|| self.state.system.audio.clone());
        let before_clip_ids: Option<HashSet<u64>> = has_clipboard.then(|| {
            self.state
                .system
                .clipboard
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(|e| e.id)
                .collect()
        });
        let before_joined =
            has_network.then(|| joined(&self.state.system).map(|w| w.map(str::to_owned)));

        let before_prompt = self.state.system.prompt().map(|r| r.id);
        let had_time = self.state.system.time.is_some();
        let before_orientation = self.state.system.orientation;
        let before_battery = self.state.system.power.battery;
        let before_locks = self.state.system.locks;
        let before_airplane = self.state.system.airplane;
        let before_power = (
            self.state.system.power.active_profile,
            self.state.system.power.saver_held,
            self.state.system.power.keyboard_light,
        );
        let before_brightness = self.state.system.brightness;

        let changes = Changes::apply(&mut self.state.system, updates);
        if changes == Changes::default() {
            return Vec::new();
        }
        if changes.stats
            && let Some(stats) = &self.state.system.stats
        {
            self.state.monitor.record(stats);
        }
        if changes.clipboard
            && let Some(ids) = &before_clip_ids
        {
            self.note_sources(ids);
        }
        let mut cmds = if changes.media {
            self.players_changed(now)
        } else {
            Vec::new()
        };
        if (changes.other || changes.network)
            && let Some(panel) = &mut self.state.panel
            && let PanelView::QuickSettings(view) = &mut panel.view
        {
            view.sync(&self.state.system);
        }
        if changes.network
            && let Some(open) = &mut self.state.settings
        {
            let net = &self.state.system.network;
            let connected = net
                .access_points
                .iter()
                .find(|ap| ap.state == triton_services::LinkState::Connected);
            open.network.joined(connected.map(|ap| ap.ssid.as_str()));
        }
        if changes.media || changes.clipboard || changes.tray || changes.account {
            self.refresh_pictures();
        }
        // Only a new or ended prompt moves the card; the rest just redraws.
        if before_prompt != self.state.system.prompt().map(|r| r.id) {
            cmds.extend(self.auth_changed(now));
        }
        // The first reading: the zone may be out of date since last time.
        if !had_time && self.state.system.time.is_some() && self.state.prefs.auto_zone {
            self.tell(Command::Locate);
        }
        if changes.tray {
            cmds.extend(self.tray_changed(now));
        }
        if before_orientation != self.state.system.orientation {
            self.follow_orientation();
        }
        if let Some(was_audio) = &before_audio
            && was_audio.cards != self.state.system.audio.cards
        {
            cmds.extend(self.follow_jacks(&was_audio.cards, now));
        }
        // Back online: what is fetched from the web is likely old.
        if let Some(was_joined) = &before_joined {
            let online = joined(&self.state.system);
            let was = was_joined.as_ref().map(|w| w.as_deref());
            if online.is_some() && was != online {
                self.refresh_weather();
                if !self.calendar_links.is_empty() {
                    self.tell(Command::RefreshCalendars);
                }
            }
        }

        // Quick Settings already shows the level being changed.
        let watching = self
            .state
            .panel
            .as_ref()
            .is_some_and(|p| p.is_open() && p.kind() == PanelKind::QuickSettings);
        if let (Some(was), Some(is)) = (before_battery, self.state.system.power.battery)
            && was.charging != is.charging
        {
            self.play(if is.charging {
                Sound::PluggedIn
            } else {
                Sound::Unplugged
            });
        }
        let news = lock_news_from(before_locks, self.state.system.locks).or_else(|| {
            announcement_from(
                before_audio.as_ref(),
                before_airplane,
                before_power,
                before_brightness,
                &self.state.system,
            )
            .filter(|_| !watching)
        });
        cmds.extend(news.map_or_else(Vec::new, |p| self.show_osd(p, None)));
        cmds.extend(self.watch_battery());

        cmds.extend(self.redraw_changes(&changes));
        cmds
    }

    fn redraw_changes(&self, changes: &Changes) -> Commands {
        let mut cmds = Vec::new();
        let only_monitor = !changes.other
            && !changes.network
            && !changes.media
            && !changes.tray
            && !changes.clipboard
            && !changes.account;
        if only_monitor {
            if changes.stats {
                cmds.extend(self.redraw_for_stats());
            } else if changes.processes {
                cmds.extend(self.redraw_for_processes());
            }
        } else {
            cmds.extend(redraw());
        }
        cmds
    }

    fn osd_shows(&self, kind: impl Fn(&OsdPayload) -> bool) -> bool {
        self.state.osd.as_ref().is_some_and(|o| kind(&o.payload))
    }

    pub(super) fn keyboard_layout_changed(
        &mut self,
        names: Vec<String>,
        current: usize,
    ) -> Commands {
        let Some(name) = names.get(current).cloned() else {
            return Vec::new();
        };
        // A new set of layouts is a change of settings, not a switch.
        let switched = self.state.layouts == names && self.state.layout != current;
        self.state.layouts = names;
        self.state.layout = current;
        let mut cmds = vec![AppCommand::RedrawAll];
        if switched {
            cmds.extend(self.show_osd(OsdPayload::KeyboardLayout { name }, None));
        }
        cmds
    }

    /// Read the installed applications off the UI thread. The fake backend
    /// keeps its own set.
    pub(super) fn scan_apps(&self) {
        if self.state.backend != BackendMode::RealServices {
            return;
        }
        let Some(sender) = self.runtime.event_sender.clone() else {
            return;
        };
        let spawned = thread::Builder::new()
            .name("triton-apps".to_owned())
            .spawn(move || {
                let env = apps::Environment::current();
                let _ = sender.send(ShellEvent::AppsScanned {
                    apps: apps::scan_in(&xdg::data_dirs(), &env),
                    terminal: env.terminal(),
                });
            });
        if let Err(err) = spawned {
            warn!(%err, "failed to spawn the application scan");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_change_goes_back_to_what_the_service_last_said() {
        let system = fake::state();
        let mut predicted = Predicted::default();
        let louder = system.predict(&Command::SetVolume(90));
        assert_eq!(louder.len(), 1);
        predicted.hold(&louder[0], &system);
        // A drag: the next prediction keeps the first pre-image.
        let mut moved = system.clone();
        for update in louder {
            moved.apply(update);
        }
        let more = moved.predict(&Command::SetVolume(95));
        predicted.hold(&more[0], &moved);
        // The service took a step of it on the way.
        let said = system.predict(&Command::SetVolume(70)).remove(0);
        predicted.reported(&said);
        assert_eq!(predicted.failed(&Failure::PowerProfile), None);
        assert_eq!(predicted.failed(&Failure::Sound), Some(said));
        assert_eq!(predicted.failed(&Failure::Sound), None, "once");
    }

    #[test]
    fn a_failed_power_mode_goes_back() {
        let system = fake::state();
        let mut predicted = Predicted::default();
        let wanted = PowerProfile::Performance;
        let changed = system.predict(&Command::SetPowerProfile(wanted));
        for update in &changed {
            predicted.hold(update, &system);
        }
        assert_eq!(
            predicted.failed(&Failure::PowerProfile),
            Some(Update::Power(system.power.clone()))
        );
    }

    #[test]
    fn first_readings_are_not_announced() {
        assert_eq!(announcement(&SystemState::default(), &fake::state()), None);
    }

    #[test]
    fn changes_are_announced_once_each() {
        let old = fake::state();
        assert_eq!(announcement(&old, &old), None);

        let mut new = old.clone();
        new.audio.volume = 40;
        assert_eq!(
            announcement(&old, &new),
            Some(OsdPayload::Volume {
                level: 0.4,
                muted: false
            })
        );

        let mut new = old.clone();
        new.brightness = Some(10);
        assert_eq!(
            announcement(&old, &new),
            Some(OsdPayload::Brightness { level: 0.1 })
        );
    }

    #[test]
    fn modes_radios_and_the_output_are_announced() {
        let old = fake::state();
        let mut new = old.clone();
        new.airplane = old.airplane.map(|on| !on);
        if new.airplane.is_some() {
            assert!(matches!(
                announcement(&old, &new),
                Some(OsdPayload::Toggle {
                    what: Switch::Airplane,
                    ..
                })
            ));
        }

        let mut old = fake::state();
        old.power.active_profile = Some(PowerProfile::Balanced);
        let mut new = old.clone();
        new.power.active_profile = Some(PowerProfile::Performance);
        assert_eq!(
            announcement(&old, &new),
            Some(OsdPayload::PowerMode {
                mode: crate::surfaces::osd::PowerMode::Performance
            })
        );
        // Held for a low battery: the battery warning says so.
        new.power.active_profile = Some(PowerProfile::PowerSaver);
        new.power.saver_held = true;
        assert_eq!(announcement(&old, &new), None);

        let mut old = fake::state();
        old.audio.outputs = vec![
            AudioDevice {
                id: "speakers".into(),
                label: "Speakers".into(),
                is_default: true,
                ..AudioDevice::default()
            },
            AudioDevice {
                id: "phones".into(),
                label: "Headphones".into(),
                ..AudioDevice::default()
            },
        ];
        let mut new = old.clone();
        new.audio.outputs[0].is_default = false;
        new.audio.outputs[1].is_default = true;
        assert_eq!(
            announcement(&old, &new),
            Some(OsdPayload::Output {
                name: "Headphones".into(),
                headphones: true
            })
        );

        let mut new = old.clone();
        new.audio.mic_volume = 30;
        new.audio.mic_muted = false;
        assert_eq!(
            announcement(&old, &new),
            Some(OsdPayload::MicLevel { level: 0.3 })
        );
    }

    #[test]
    fn lock_keys_are_announced_once_their_lights_are_known() {
        let old = fake::state();
        let mut new = old.clone();
        new.locks.caps = Some(true);
        assert_eq!(lock_news(&old, &new), None, "first reading");
        let old = new.clone();
        new.locks.caps = Some(false);
        new.locks.num = Some(true);
        assert_eq!(
            lock_news(&old, &new),
            Some(OsdPayload::Toggle {
                what: Switch::CapsLock,
                on: false
            })
        );
    }

    #[test]
    fn each_battery_level_warns_once_until_plugged_in() {
        let mut warned = None;
        let mut at = |percent, charging| {
            let battery = Battery {
                percent,
                charging,
                seconds_left: Some(2400),
            };
            battery_warning(&mut warned, Some(battery)).is_some()
        };
        assert!(!at(50, false));
        assert!(at(20, false));
        assert!(!at(18, false), "already said");
        assert!(at(9, false));
        assert!(!at(9, true));
        assert!(at(9, false), "a new discharge");
    }
}
mod artwork;
mod power;
mod predicted;
pub(super) use power::PowerWatch;
pub(super) use predicted::Predicted;
