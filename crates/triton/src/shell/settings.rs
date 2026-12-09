//! The Settings window: opening it, and doing what is chosen on its pages.

use super::writes::Target;
use crate::niri::layout::Layout;
use crate::niri::owned;
use crate::niri::window_rules::WindowRule;
use std::path::PathBuf;
use std::time::Instant;

use triton_engine::AppCommand;
use triton_services::Command;

use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::keys::KeyPress;
use crate::settings::{self, Page, SettingsMsg, closes, nav_key};
use crate::settings::{OpenList, Picking};
use crate::state::{OutputKey, ShellEvent, SurfaceRole};
use crate::surfaces::panel::PanelKind;
use crate::surfaces::panel::quick_settings::{self, QsMessage};

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// The window belongs to the compositor to place, not to an output.
pub(super) const WINDOW: SurfaceId = SurfaceId {
    role: SurfaceRole::Settings,
    output: OutputKey(0),
};

impl TritonShell {
    /// niri takes the new file up by itself.
    pub(super) fn keep_layout(&mut self, layout: Layout) -> Commands {
        if layout == self.state.window_layout {
            return Vec::new();
        }
        self.state.window_layout = layout.clone();
        let write = move |dir: PathBuf| owned::write_layout(&dir, &layout);
        let failed = "Could not save the window setting";
        self.write_niri(Target::Niri, "settings.kdl", failed, write);
        Vec::new()
    }

    pub(super) fn keep_window_rules(&mut self, rules: Vec<WindowRule>) -> Commands {
        if rules == self.state.window_rules.rules {
            return Vec::new();
        }
        self.state.window_rules.rules = rules.clone();
        let write = move |dir: PathBuf| owned::write_window_rules(&dir, &rules);
        let failed = "Could not save the window rules";
        self.write_niri(Target::Niri, "window-rules.kdl", failed, write);
        Vec::new()
    }

    /// Show the window on `page`, or where it was left.
    pub(crate) fn open_settings(&mut self, page: Option<Page>, now: Instant) -> Commands {
        let mut cmds = self.close_panel(now);
        let first = self.state.settings.is_none();
        let was = self
            .state
            .settings
            .get_or_insert_with(settings::State::new)
            .page;
        // Opening the page runs what it starts, so a first open counts too.
        // Settings opens where it was left, as GNOME's does.
        let was = if first {
            self.state.prefs.settings_page
        } else {
            was
        };
        let page = page.unwrap_or(was);
        if first || page != was {
            cmds.extend(self.show_page(page, now));
        }
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn close_settings(&mut self, now: Instant) -> Commands {
        let stop = self.stop_recording();
        let Some(mut open) = self.state.settings.take() else {
            return Vec::new();
        };
        let effects = open.controls.leave();
        if open.mic_level.is_some() {
            self.tell(Command::WatchMicLevel(false));
        }
        if open.page == Page::Printers {
            self.tell(Command::WatchPrinters(false));
        }
        let mut cmds = self.run_effects(effects, now);
        cmds.extend(stop);
        // Where to open next time.
        self.remember_prefs();
        self.refresh_pictures();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn show_page(&mut self, page: Page, now: Instant) -> Commands {
        let stop = self.stop_recording();
        // Printers are read again and again only while their page is up.
        let left = self.state.settings.as_ref().map(|open| open.page);
        if left == Some(Page::Printers) && page != Page::Printers {
            self.tell(Command::WatchPrinters(false));
        }
        if page == Page::Printers && left != Some(Page::Printers) {
            self.tell(Command::WatchPrinters(true));
        }
        self.read_page(page);
        let system = &self.state.system;
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        open.page = page;
        self.state.prefs.settings_page = page;
        open.browsing = false;
        // A list left open stays behind with its page.
        open.list = None;
        open.window_rules.close_modal();
        open.shortcuts.leave_subpage();
        open.query = triton_kit::TextInputState::new("");
        // Scanning and discovery run only while their page is up.
        let wanted = match page {
            Page::Network => quick_settings::Page::Wifi,
            Page::Bluetooth => quick_settings::Page::Bluetooth,
            _ => quick_settings::Page::Main,
        };
        let effects = open.controls.update(QsMessage::Show(wanted), system);
        // The microphone is metered only while the Sound page is up.
        let metering = page == Page::Sound;
        let meter = (open.mic_level.is_some() != metering).then(|| {
            open.mic_level = metering.then_some(0);
            Command::WatchMicLevel(metering)
        });
        if let Some(meter) = meter {
            self.tell(meter);
        }
        let mut cmds = self.run_effects(effects, now);
        cmds.extend(stop);
        self.refresh_pictures();
        cmds.push(AppCommand::ScrollIntoView(WINDOW, nav_key(page)));
        cmds
    }

    /// Read what `page` shows from niri and the system, as it opens.
    fn read_page(&mut self, page: Page) {
        match page {
            Page::Displays => {
                self.read_displays();
                self.read_color_profiles();
            }
            Page::Keyboard | Page::Pointer | Page::Accessibility => self.read_input(),
            Page::Power => {
                self.read_input();
                // What keeps the machine awake, as of now.
                self.tell(Command::Refresh);
            }
            Page::Shortcuts | Page::Windows => self.read_niri(),
            Page::Appearance => self.read_themes(),
            Page::Apps => self.read_default_apps(),
            Page::Users | Page::DateTime | Page::Region | Page::Sound => {
                self.read_system_page(page);
            }
            // Kept in GNOME's settings, where anything may change it.
            Page::Network => self.tell(Command::ReadProxy),
            Page::Bluetooth
            | Page::Bar
            | Page::Calendar
            | Page::Notifications
            | Page::Privacy
            | Page::Printers
            | Page::About => {}
        }
    }

    /// Close the open inline list, whichever it is.
    pub(super) fn close_list(&mut self) {
        if let Some(open) = &mut self.state.settings {
            open.list = None;
        }
    }

    pub(super) fn update_settings(&mut self, msg: SettingsMsg, now: Instant) -> Commands {
        let mut cmds = match msg {
            SettingsMsg::Show(page) => self.show_page(page, now),
            SettingsMsg::Browse => {
                if let Some(open) = &mut self.state.settings {
                    open.browsing = true;
                    open.query = triton_kit::TextInputState::new("");
                }
                Vec::new()
            }
            SettingsMsg::Key(press, narrow) => self.settings_key(&press, narrow, now),
            SettingsMsg::Variant(variant) => self.dispatch_event(
                ShellEvent::ApplyTheme {
                    scheme: None,
                    variant: Some(variant),
                    mean_luminance: None,
                },
                now,
            ),
            SettingsMsg::Accent(accent) => self.set_accent(accent),
            SettingsMsg::Schedule(schedule) => self.set_schedule(schedule, now),
            SettingsMsg::Toggle(list) => {
                if let Some(open) = &mut self.state.settings {
                    OpenList::toggle(&mut open.list, list);
                }
                Vec::new()
            }
            SettingsMsg::CursorTheme(theme) => {
                self.close_list();
                self.set_cursor(theme, self.state.cursor.1)
            }
            SettingsMsg::CursorSize(size) => self.set_cursor(self.state.cursor.0.clone(), size),
            SettingsMsg::IconTheme(name) => {
                self.close_list();
                self.set_icon_theme(name)
            }
            SettingsMsg::ChooseWallpaper => self.open_panel(PanelKind::Wallpapers, None, now),
            SettingsMsg::ReduceMotion(on) => self.set_reduce_motion(on, now),
            SettingsMsg::BarMode(mode) => self.set_bar_mode(mode, now),
            SettingsMsg::RevealDelay(delay) => self.set_reveal(delay),
            SettingsMsg::KeyHints(on) => {
                self.state.prefs.key_hints = on;
                self.remember_prefs();
                vec![AppCommand::RedrawAll]
            }
            SettingsMsg::BarPlace(item, section) => {
                self.state.prefs.bar_layout.place(item, section);
                self.remember_prefs();
                let mut cmds = self.follow_monitor(now);
                cmds.push(AppCommand::RedrawAll);
                cmds
            }
            SettingsMsg::QsTile(tile, on) => {
                self.state.prefs.qs_tiles.show(tile, on);
                self.remember_prefs();
                let mut cmds = self.follow_monitor(now);
                cmds.push(AppCommand::RedrawAll);
                cmds
            }
            SettingsMsg::QsTileRaise(tile) => {
                self.state.prefs.qs_tiles.raise(tile);
                self.remember_prefs();
                vec![AppCommand::RedrawAll]
            }
            SettingsMsg::BarRaise(item) => {
                self.state.prefs.bar_layout.raise(item);
                self.remember_prefs();
                vec![AppCommand::RedrawAll]
            }
            SettingsMsg::BarStats(shown) => {
                self.state.prefs.bar_stats = shown;
                self.remember_prefs();
                let mut cmds = self.follow_monitor(now);
                cmds.push(AppCommand::RedrawAll);
                cmds
            }
            SettingsMsg::SuspendAfter(suspend) => self.set_suspend(suspend),
            SettingsMsg::DoNotDisturb(on) => self.set_dnd(on, now),
            SettingsMsg::Idle(dim, blank) => self.set_idle(dim, blank),
            SettingsMsg::LidSuspends(on) => self.set_lid(on),
            SettingsMsg::LockedOff(after) => {
                self.state.prefs.locked_off = after;
                self.remember_prefs();
                vec![AppCommand::RedrawAll]
            }
            SettingsMsg::Sounds(sounds) => {
                self.state.prefs.sounds = sounds;
                self.remember_prefs();
                vec![AppCommand::RedrawAll]
            }
            SettingsMsg::A11y(change) => self.set_a11y(change),
            SettingsMsg::HoverFocus(on) => self.set_hover_focus(on, now),
            SettingsMsg::LowBatterySaver(on) => {
                self.state.prefs.low_battery_saver = on;
                self.remember_prefs();
                self.hold_saver();
                vec![AppCommand::RedrawAll]
            }
            SettingsMsg::PowerKey(choice) => self.set_power_key(choice, now),
            SettingsMsg::ChargeLimit(percent) => {
                self.send(triton_services::Command::SetChargeLimit(percent), now)
            }
            SettingsMsg::PowerProfile(profile) => {
                self.send(triton_services::Command::SetPowerProfile(profile), now)
            }
            SettingsMsg::Shortcut(msg) => self.update_shortcuts(msg),
            SettingsMsg::Keyboard(msg) => self.update_keyboard(msg, now),
            SettingsMsg::Network(msg) => {
                let network = &self.state.system.network;
                let command = self
                    .state
                    .settings
                    .as_mut()
                    .and_then(|open| open.network.update(msg, network));
                match command {
                    Some(command) => self.send(command, now),
                    None => Vec::new(),
                }
            }
            SettingsMsg::NightSchedule(schedule) => self.set_night_schedule(schedule),
            SettingsMsg::NightTemperature(kelvin) => self.set_night_temperature(kelvin),
            SettingsMsg::NoticeApp(choice) => self.set_notice_app(choice, now),
            SettingsMsg::Privacy(choice) => self.set_privacy(choice),
            SettingsMsg::Layout(layout) => self.keep_layout(*layout),
            SettingsMsg::WindowRules(rules) => {
                let before = self.state.window_rules.rules.len();
                // A rule stays open while it is changed; a new one starts open.
                if let Some(open) = &mut self.state.settings {
                    let after = rules.len();
                    open.list = match open.list {
                        _ if after > before => Some(Picking::EditRule(after - 1)),
                        Some(OpenList::Pick(Picking::EditRule(at))) if after == before => {
                            Some(Picking::EditRule(at))
                        }
                        _ => None,
                    }
                    .map(OpenList::Pick);
                }
                self.keep_window_rules(rules)
            }
            SettingsMsg::WindowRule(msg) => {
                let next = self.state.settings.as_mut().and_then(|open| {
                    open.window_rules
                        .update(msg, &self.state.window_rules.rules)
                });
                match next {
                    Some(rules) => self.keep_window_rules(rules),
                    None => Vec::new(),
                }
            }
            SettingsMsg::Apps(choice) => {
                self.close_list();
                self.choose_app(choice, now)
            }
            SettingsMsg::System(msg) => self.update_system(msg, now),
            SettingsMsg::Service(command) => {
                if matches!(command, triton_services::Command::SetTimezone(_))
                    && let Some(open) = &mut self.state.settings
                {
                    open.list = None;
                }
                self.send(command, now)
            }
            SettingsMsg::AutoZone(on) => self.set_auto_zone(on),
            SettingsMsg::TwelveHour(on) => self.set_twelve_hour(on),
            SettingsMsg::Locale(language, formats) => self.set_locale(language, formats, now),
            SettingsMsg::Measure(measure) => self.set_measure(measure, now),
            SettingsMsg::Alert(sound) => self.set_alert(sound, now),
            SettingsMsg::OverAmplify(on) => self.set_over_amplify(on, now),
            SettingsMsg::ForgetArrangement(at) => self.forget_arrangement(at),
            SettingsMsg::Calendar(msg) => self.update_calendar_links(msg, now),
            SettingsMsg::Weather(msg) => self.update_weather(msg, now),
            SettingsMsg::ColorProfile(screen, profile) => {
                self.set_color_profile(screen, profile, now)
            }
            SettingsMsg::Pointer(device, change) => self.change_pointer(device, change, now),
            SettingsMsg::PrimaryButton(left) => self.set_primary_button(left, now),
            SettingsMsg::MiddlePaste(on) => self.set_middle_paste(on),
            SettingsMsg::PointerTest(hit) => self.pointer_test(hit, now),
            SettingsMsg::Display(msg) => {
                let wanted = self.state.settings.as_mut().and_then(|open| {
                    open.displays
                        .update(msg, &self.state.displays, &mut open.list)
                });
                match wanted {
                    Some(wanted) => self.apply_displays(wanted, now),
                    None => Vec::new(),
                }
            }
        };
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn settings_key(&mut self, press: &KeyPress, narrow: bool, now: Instant) -> Commands {
        if closes(press) {
            return self.close_settings(now);
        }
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        if open.page == Page::Windows && open.window_rules.has_modal() {
            if press.key == triton_engine::Key::Escape {
                open.window_rules.close_modal();
            }
            return Vec::new();
        }
        if open.page == Page::Shortcuts && open.shortcuts.in_subpage_or_modal() {
            if press.key == triton_engine::Key::Escape {
                open.shortcuts.step_back();
            }
            return Vec::new();
        }
        match open.key(press, narrow) {
            Some(page) => self.show_page(page, now),
            None => Vec::new(),
        }
    }

    /// A control the window shares with Quick Settings.
    pub(super) fn update_settings_controls(&mut self, msg: QsMessage, now: Instant) -> Commands {
        let system = &self.state.system;
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        let effects = open.controls.update(msg, system);
        let mut cmds = Vec::new();
        for effect in effects {
            match effect {
                // The password field is in this window, not a panel.
                crate::surfaces::panel::Effect::Focus(key) => {
                    cmds.push(AppCommand::Focus(WINDOW, key))
                }
                other => cmds.extend(self.run_effects(vec![other], now)),
            }
        }
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn set_over_amplify(&mut self, on: bool, now: Instant) -> Commands {
        self.state.prefs.over_amplify = on;
        self.remember_prefs();
        // As GNOME's slider does, the volume comes down to the new top.
        let max = self.state.max_volume();
        let audio = &self.state.system.audio;
        if audio.available && audio.volume > max {
            return self.send(Command::SetVolume(max), now);
        }
        Vec::new()
    }

    /// A reading of the microphone's level for the Sound page.
    pub(super) fn mic_level(&mut self, level: u8) -> Commands {
        match &mut self.state.settings {
            Some(open) if open.page == Page::Sound && open.mic_level.is_some() => {
                open.mic_level = Some(level);
                vec![AppCommand::Redraw(WINDOW)]
            }
            _ => Vec::new(),
        }
    }
}
