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

/// What idle dimming and the battery have asked of the power service.
#[derive(Debug, Default)]
pub(super) struct PowerWatch {
    /// The lowest battery level warned about this discharge.
    pub(super) battery_warned: Option<u8>,
    /// The last hold on power saver asked for, until the service answers.
    pub(super) saver_asked: Option<bool>,
    /// The brightness to go back to after idle dimming.
    pub(super) dimmed_from: Option<u8>,
}

/// What the services last reported of each slice the shell changes ahead
/// of them ([`SystemState::predict`]), to go back to when the change fails.
/// A slice is held from its first prediction and follows every report after.
#[derive(Debug, Default)]
pub(super) struct Predicted {
    audio: Option<Audio>,
    brightness: Option<Option<u8>>,
    power: Option<Power>,
}

impl Predicted {
    /// `update` is about to be shown before the service has done it.
    fn hold(&mut self, update: &Update, system: &SystemState) {
        match update {
            Update::Audio(_) => {
                self.audio.get_or_insert_with(|| system.audio.clone());
            }
            Update::Brightness(_) => {
                self.brightness.get_or_insert(system.brightness);
            }
            Update::Power(_) => {
                self.power.get_or_insert_with(|| system.power.clone());
            }
            _ => {}
        }
    }

    /// A service said how things are.
    fn reported(&mut self, update: &Update) {
        match update {
            Update::Audio(audio) if self.audio.is_some() => self.audio = Some(audio.clone()),
            Update::Brightness(level) if self.brightness.is_some() => {
                self.brightness = Some(*level);
            }
            Update::Power(power) if self.power.is_some() => self.power = Some(power.clone()),
            _ => {}
        }
    }

    /// What to show again after `failure`.
    fn failed(&mut self, failure: &Failure) -> Option<Update> {
        match failure {
            Failure::Sound => self.audio.take().map(Update::Audio),
            Failure::Brightness => self.brightness.take().map(Update::Brightness),
            Failure::PowerProfile => self.power.take().map(Update::Power),
            _ => None,
        }
    }
}

impl TritonShell {
    /// Ask the system to do something. The shell's own intents (night
    /// light's hours, the lock screen, answers to its own notes) have their
    /// own methods and never come through here.
    pub(super) fn send(&mut self, command: Command, now: Instant) -> Commands {
        if let Some(services) = self.services.clone() {
            // Sliders and switches follow the finger, and go back if the
            // service fails.
            let updates = self.state.system.predict(&command);
            for update in &updates {
                self.predicted.hold(update, &self.state.system);
            }
            services.send(command);
            return self.apply_updates(updates, now);
        }
        if self.simulated_services {
            let updates = fake::apply(&self.state.system, &command, SystemTime::now());
            Recorder::keep(&mut self.recorded.commands, command);
            return self.apply_updates(updates, now);
        }
        warn!(?command, "no services to run command");
        Vec::new()
    }

    pub(super) fn niri_action(&mut self, action: NiriAction) {
        if let Some(sink) = &self.niri_sink {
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

    /// Dim, then lock and screens off, then suspend, each when Settings says;
    /// the light comes back on the first input.
    fn idle(&mut self, step: Idle) -> Commands {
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
        if let Some(services) = &self.services {
            services.send(command);
        } else if self.simulated_services {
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

        enum UpdateKind {
            Stats,
            Processes,
            Clipboard,
            Media,
            Tray,
            Account,
            Network,
            Other,
        }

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

        let mut changed = false;
        let mut stats_changed = false;
        let mut processes_changed = false;
        let mut clipboard_changed = false;
        let mut media_changed = false;
        let mut tray_changed = false;
        let mut account_changed = false;
        let mut network_changed = false;
        let mut other_changed = false;

        for update in updates {
            let kind = match &update {
                Update::Stats(_) => UpdateKind::Stats,
                Update::Processes(_) | Update::ProcessDetail(_) => UpdateKind::Processes,
                Update::Clipboard(_) => UpdateKind::Clipboard,
                Update::Media(_) => UpdateKind::Media,
                Update::Tray(_) => UpdateKind::Tray,
                Update::Account(_) => UpdateKind::Account,
                Update::Network(_) => UpdateKind::Network,
                _ => UpdateKind::Other,
            };
            if self.state.system.apply(update) {
                changed = true;
                match kind {
                    UpdateKind::Stats => stats_changed = true,
                    UpdateKind::Processes => processes_changed = true,
                    UpdateKind::Clipboard => clipboard_changed = true,
                    UpdateKind::Media => media_changed = true,
                    UpdateKind::Tray => tray_changed = true,
                    UpdateKind::Account => account_changed = true,
                    UpdateKind::Network => network_changed = true,
                    UpdateKind::Other => other_changed = true,
                }
            }
        }
        if !changed {
            return Vec::new();
        }
        if stats_changed && let Some(stats) = &self.state.system.stats {
            self.state.monitor.record(stats);
        }
        if clipboard_changed && let Some(ids) = &before_clip_ids {
            self.note_sources(ids);
        }
        let mut cmds = if media_changed {
            self.players_changed(now)
        } else {
            Vec::new()
        };
        if (other_changed || network_changed)
            && let Some(panel) = &mut self.state.panel
            && let PanelView::QuickSettings(view) = &mut panel.view
        {
            view.sync(&self.state.system);
        }
        if network_changed && let Some(open) = &mut self.state.settings {
            let net = &self.state.system.network;
            let connected = net
                .access_points
                .iter()
                .find(|ap| ap.state == triton_services::LinkState::Connected);
            open.network.joined(connected.map(|ap| ap.ssid.as_str()));
        }
        if media_changed || clipboard_changed || tray_changed || account_changed {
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
        if tray_changed {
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
        cmds.extend(news.map_or_else(Vec::new, |p| self.announce(p)));
        cmds.extend(self.watch_battery());

        let only_monitor = !other_changed
            && !network_changed
            && !media_changed
            && !tray_changed
            && !clipboard_changed
            && !account_changed;
        if only_monitor {
            if stats_changed {
                cmds.extend(self.redraw_for_stats());
            } else if processes_changed {
                cmds.extend(self.redraw_for_processes());
            }
        } else {
            cmds.extend(redraw());
        }
        cmds
    }

    /// Unmuting the microphone only takes its warning down.
    fn announce(&mut self, payload: OsdPayload) -> Commands {
        if payload == (OsdPayload::Mic { muted: false }) {
            return if self.osd_shows(|p| matches!(p, OsdPayload::Mic { muted: true })) {
                self.hide_osd()
            } else {
                Vec::new()
            };
        }
        self.show_osd(payload, None)
    }

    fn osd_shows(&self, kind: impl Fn(&OsdPayload) -> bool) -> bool {
        self.state.osd.as_ref().is_some_and(|o| kind(&o.payload))
    }

    /// GNOME's Automatic Power Saver: hold power saver while the battery is
    /// low and not charging, and let go once it charges, which brings the
    /// mode before back.
    pub(super) fn hold_saver(&mut self) {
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
    fn watch_battery(&mut self) -> Commands {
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
        let Some(sender) = self.event_sender.clone() else {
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

    /// Pictures some surface wants right now.
    fn wanted_pictures(&self) -> HashSet<PictureKey> {
        let mut wanted = HashSet::new();
        let real = self.state.backend == BackendMode::RealServices;
        let popover = self.state.panel.as_ref().is_some_and(
            |p| matches!(&p.view, PanelView::Centre(view) if view.view == crate::surfaces::panel::centre::CentreView::Music),
        );
        let players = &self.state.system.media;
        let current = self.state.media.current(players);
        let listed_players = if popover { players.as_slice() } else { &[] };
        wanted.extend(
            current
                .into_iter()
                .chain(listed_players)
                .filter_map(media::art_key),
        );
        let listed = self
            .state
            .panel
            .as_ref()
            .is_some_and(|p| p.kind() == PanelKind::Notifications);
        for entry in self.state.inbox.entries() {
            if listed || entry.on_screen(Instant::now()).is_some() {
                wanted.extend(card::pictures(entry, &self.state, real));
            }
        }
        wanted.extend(self.state.screenshot.as_ref().and_then(|s| s.picture(real)));
        let appearance = self
            .state
            .settings
            .as_ref()
            .is_some_and(|s| s.page == Page::Appearance);
        if appearance && real {
            wanted.extend(settings::hero_key(&self.state));
        }
        if let Some(panel) = &self.state.panel
            && let PanelView::Clipboard(view) = &panel.view
        {
            wanted.extend(view.pictures(&self.state));
        }
        let tray_open = self
            .state
            .panel
            .as_ref()
            .is_some_and(|p| p.kind() == PanelKind::Tray);
        if tray_open {
            // Named icons come from the host's theme, which the fake never has.
            wanted.extend(
                self.state
                    .system
                    .tray
                    .iter()
                    .filter_map(pictures::tray_key)
                    .filter(|k| real || matches!(k, PictureKey::TrayPixels(..))),
            );
        }
        if let Some(panel) = &self.state.panel
            && let PanelView::Wallpapers(view) = &panel.view
        {
            wanted.extend(view.pictures(&self.state));
        }
        let users = self
            .state
            .settings
            .as_ref()
            .is_some_and(|s| s.page == Page::Users);
        if users && real {
            let account = self.state.system.account.as_ref();
            wanted.extend(
                account
                    .and_then(|a| a.icon.clone())
                    .into_iter()
                    .chain(self.state.faces.iter().cloned())
                    .map(PictureKey::File),
            );
        }
        // The fake backend never reads the host's icon theme.
        if !real {
            return wanted;
        }
        if let Some(preview) = &self.state.preview {
            let windows = crate::surfaces::preview::windows_on(&self.state, preview.workspace);
            wanted.extend(
                windows
                    .iter()
                    .filter_map(|w| crate::surfaces::preview::icon_key(w, &self.state)),
            );
        }
        if let Some(app_id) = self
            .state
            .focused_window
            .as_ref()
            .and_then(|w| w.app_id.as_deref())
            && let Some(icon) =
                apps::find_by_app_id(&self.state.apps, app_id).and_then(|a| a.icon.clone())
        {
            wanted.insert(PictureKey::Icon(icon));
        }
        if let Some(panel) = &self.state.panel
            && let PanelView::Launcher(view) = &panel.view
        {
            wanted.extend(view.pictures(&self.state));
        }
        wanted
    }

    fn sent_pixels(&self, key: &PictureKey) -> Option<NotificationImage> {
        match key {
            &PictureKey::Pixels(id, _) => self.state.inbox.get(id)?.note.image.clone(),
            PictureKey::TrayPixels(..) => self.state.system.tray.iter().find_map(|app| match &app
                .icon
            {
                TrayIcon::Pixels(image) if pictures::tray_key(app).as_ref() == Some(key) => {
                    Some(image.clone())
                }
                _ => None,
            }),
            _ => None,
        }
    }

    /// The PNG behind a clipboard picture.
    fn clip_png(&self, key: &PictureKey) -> Option<Arc<[u8]>> {
        let &PictureKey::Clip(id) = key else {
            return None;
        };
        let entries = self.state.system.clipboard.as_deref()?;
        match &entries.iter().find(|e| e.id == id)?.content {
            ClipContent::Image { png, .. } => Some(Arc::clone(png)),
            _ => None,
        }
    }

    /// Decode any picture newly needed: on the [`Decoders`] when there is an
    /// event loop to report to, inline for headless runs.
    ///
    /// [`Decoders`]: crate::pictures::Decoders
    pub(super) fn refresh_pictures(&mut self) {
        let wanted = self.wanted_pictures();
        let mut new = self.state.pictures.retain(wanted);
        self.decode_shelf(&mut new);
        for key in new {
            // Pixels a notification carried need no file, only copying.
            let pixels = self.sent_pixels(&key);
            let png = self.clip_png(&key);
            let load = move || match (pixels, png) {
                (Some(image), _) => pictures::from_pixels(key, &image),
                (None, Some(png)) => pictures::from_png(key, &png),
                (None, None) => pictures::decode(key),
            };
            let Some(sender) = self.event_sender.clone() else {
                self.state.pictures.finish(load());
                continue;
            };
            if self.decoders.is_none() {
                self.decoders = crate::pictures::Decoders::start();
            }
            let queued = self.decoders.as_ref().is_some_and(|decoders| {
                decoders.run(move || {
                    let _ = sender.send(ShellEvent::PictureReady(load()));
                })
            });
            if !queued {
                warn!("no picture decoder is running; a picture stays undrawn");
                self.decoders = None;
            }
        }
    }

    /// A shelf can hold hundreds of wallpapers: take its thumbnails out of
    /// `new` and make them one after another on a single worker, from the
    /// cache when it has them, until the picker is gone.
    fn decode_shelf(&mut self, new: &mut Vec<PictureKey>) {
        let Some(sender) = self.event_sender.clone() else {
            return;
        };
        let Some(PanelView::Wallpapers(view)) = self.state.panel.as_ref().map(|p| &p.view) else {
            if let Some(stop) = self.shelf_stop.take() {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            return;
        };
        let mut asked: HashSet<_> = new.iter().cloned().collect();
        let shelf: Vec<_> = view
            .pictures(&self.state)
            .into_iter()
            .filter(|key| asked.remove(key))
            .collect();
        if shelf.is_empty() {
            return;
        }
        let taken: HashSet<_> = shelf.iter().cloned().collect();
        new.retain(|key| !taken.contains(key));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = std::sync::Arc::clone(&stop);
        if let Some(old) = self.shelf_stop.replace(stop) {
            old.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let cache = triton_services::xdg::cache_home().map(|c| c.join("triton/thumbnails"));
        let spawned = thread::Builder::new()
            .name("triton-thumbnails".to_owned())
            .spawn(move || {
                for key in shelf {
                    if stopped.load(std::sync::atomic::Ordering::Relaxed) {
                        return;
                    }
                    let decoded = match &key {
                        PictureKey::Thumbnail(path) => pictures::Decoded {
                            data: pictures::thumbnail(path, cache.as_deref()),
                            key,
                        },
                        _ => pictures::decode(key),
                    };
                    if sender.send(ShellEvent::PictureReady(decoded)).is_err() {
                        return;
                    }
                }
            });
        if let Err(err) = spawned {
            warn!(%err, "failed to spawn thumbnail decode");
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
