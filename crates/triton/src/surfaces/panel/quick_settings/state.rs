use super::*;
/// Which page of the panel is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Main,
    Wifi,
    Bluetooth,
    Sound,
    Power,
    Caffeinate,
    Vpn,
}

/// The password prompt for a secured network that is not saved yet.
#[derive(Debug, Clone)]
pub struct Join {
    pub ssid: String,
    /// The user name, for an enterprise network.
    pub identity: Option<TextInputState>,
    pub input: TextInputState,
    pub revealed: bool,
    /// A password was sent and the answer is pending.
    pub submitted: bool,
    /// Rejected attempts, which replays the shake.
    pub failures: u64,
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub page: Page,
    pub join: Option<Join>,
    /// The Bluetooth device shown at length.
    pub device: Option<String>,
    /// A network's QR code was asked for and is shown when it arrives.
    pub sharing: bool,
    /// The saved network whose settings are open, though it is not in use.
    pub network: Option<String>,
}

/// Interaction messages from the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QsMessage {
    Show(Page),
    /// Open the power menu.
    Power,
    /// Open the Settings window.
    Settings,
    ToggleWifi,
    ToggleBluetooth,
    ToggleMute,
    ToggleNightLight,
    ToggleDarkMode,
    ToggleAirplane,
    /// Follow the accelerometer, or keep the screen as it is.
    ToggleAutoRotate,
    /// Off if one is on, else the first.
    ToggleVpn,
    SelectVpn(String),
    /// Between balanced and saving power.
    TogglePowerMode,
    SelectPowerProfile(PowerProfile),
    ToggleKeepAwake,
    /// Caffeinate for this many minutes, or until turned off for none.
    KeepAwakeFor(u32),
    KeepAwakeLid(bool),
    SetBrightness(u8),
    /// A monitor's bus and its level.
    SetMonitorBrightness(u8, u8),
    /// The keyboard light as a share of its range.
    SetKeyboardLight(u8),
    SetVolume(u8),
    SetMicVolume(u8),
    ToggleMicMute,
    Scan,
    SelectNetwork(String),
    /// Open or close a saved network's settings without joining it.
    NetworkOptions(String),
    JoinKey(KeyPress),
    /// Typed into the user name of an enterprise network.
    JoinIdentity(KeyPress),
    JoinSubmit,
    JoinReveal,
    JoinCancel,
    Disconnect,
    Forget(String),
    /// Show a saved network (or the hotspot) as a QR code; `None` puts it away.
    ShareWifi(Option<String>),
    SetAutoconnect(String, bool),
    SetHotspot(bool),
    /// Open the network's login page.
    OpenPortal,
    ToggleDevice(String),
    /// Show a Bluetooth device at length, or go back to the list.
    DeviceDetails(Option<String>),
    TrustDevice(String, bool),
    ForgetDevice(String),
    /// A sound card's profile: card, then profile.
    SetCardProfile(String, String),
    /// A connector: of an input, the device, the port.
    SetPort(bool, String, String),
    SelectOutput(String),
    SelectInput(String),
}

/// Focus and hit-test key of the Wi-Fi password field.
pub fn identity_key() -> NodeKey {
    NodeKey::named("qs-wifi-identity")
}

pub fn password_key() -> NodeKey {
    NodeKey::named("qs-wifi-password")
}

fn service(command: Command) -> Effect {
    Effect::Service(command)
}

impl State {
    /// Apply `message` and say what the shell must do about it.
    pub(crate) fn update(&mut self, message: QsMessage, system: &SystemState) -> Vec<Effect> {
        match message {
            QsMessage::Show(page) => self.show(page, system),
            // The shell handles these before this page sees them.
            QsMessage::Power
            | QsMessage::Settings
            | QsMessage::ToggleKeepAwake
            | QsMessage::KeepAwakeFor(_)
            | QsMessage::KeepAwakeLid(_)
            | QsMessage::ToggleAutoRotate
            | QsMessage::ToggleDarkMode => Vec::new(),
            QsMessage::ToggleWifi => {
                self.join = None;
                vec![service(Command::SetWifi(!system.network.wifi_enabled))]
            }
            QsMessage::ToggleBluetooth => {
                let on = !system.bluetooth.powered;
                let mut effects = vec![service(Command::SetBluetooth(on))];
                if on && self.page == Page::Bluetooth {
                    effects.push(service(Command::SetDiscovery(true)));
                }
                effects
            }
            QsMessage::ToggleMute => vec![service(Command::SetMuted(!system.audio.muted))],
            QsMessage::ToggleMicMute => {
                vec![service(Command::SetMicMuted(!system.audio.mic_muted))]
            }
            QsMessage::ToggleNightLight => system
                .night_light
                .map(|on| Effect::NightLight(!on))
                .into_iter()
                .collect(),
            QsMessage::ToggleAirplane => system
                .airplane
                .map(|on| service(Command::SetAirplane(!on)))
                .into_iter()
                .collect(),
            QsMessage::ToggleVpn => toggle_vpn(system),
            QsMessage::SelectVpn(id) => system
                .network
                .vpns
                .iter()
                .filter(|vpn| vpn.id == id)
                .map(|vpn| service(Command::SetVpn(id.clone(), vpn.state == LinkState::Idle)))
                .collect(),
            QsMessage::TogglePowerMode => {
                let profile = match system.power.active_profile {
                    Some(PowerProfile::Balanced) => PowerProfile::PowerSaver,
                    _ => PowerProfile::Balanced,
                };
                vec![service(Command::SetPowerProfile(profile))]
            }
            QsMessage::SelectPowerProfile(profile) => {
                vec![service(Command::SetPowerProfile(profile))]
            }
            QsMessage::SetBrightness(percent) => {
                vec![service(Command::SetBrightness(percent))]
            }
            QsMessage::SetMonitorBrightness(bus, percent) => {
                vec![service(Command::SetMonitorBrightness(bus, percent))]
            }
            // The keyboard has a few steps; the slider goes to the nearest.
            QsMessage::SetKeyboardLight(percent) => system
                .power
                .keyboard_light
                .map(|light| {
                    let step = (u32::from(percent) * u32::from(light.max) + 50) / 100;
                    u8::try_from(step).unwrap_or(light.max)
                })
                .filter(|step| Some(*step) != system.power.keyboard_light.map(|l| l.level))
                .map(|step| service(Command::SetKeyboardLight(step)))
                .into_iter()
                .collect(),
            // Dragging the level is also how you unmute.
            QsMessage::SetVolume(percent) => {
                let mut effects = vec![service(Command::SetVolume(percent))];
                if system.audio.muted {
                    effects.push(service(Command::SetMuted(false)));
                }
                effects
            }
            QsMessage::SetMicVolume(percent) => vec![service(Command::SetMicVolume(percent))],
            QsMessage::Scan => vec![service(Command::ScanWifi)],
            QsMessage::SelectNetwork(ssid) => self.select_network(ssid, system),
            QsMessage::NetworkOptions(ssid) => {
                self.network = (self.network.as_ref() != Some(&ssid)).then_some(ssid);
                Vec::new()
            }
            QsMessage::JoinKey(press) => self.join_key(&press),
            QsMessage::JoinSubmit => self.submit(),
            QsMessage::JoinIdentity(press) => self.identity_key_pressed(&press),
            QsMessage::JoinReveal => {
                if let Some(join) = &mut self.join {
                    join.revealed = !join.revealed;
                }
                Vec::new()
            }
            QsMessage::JoinCancel => {
                self.join = None;
                Vec::new()
            }
            QsMessage::Disconnect => vec![service(Command::DisconnectWifi)],
            QsMessage::Forget(ssid) => {
                if self.network.as_ref() == Some(&ssid) {
                    self.network = None;
                }
                vec![service(Command::ForgetWifi { ssid })]
            }
            QsMessage::ShareWifi(ssid) => {
                self.sharing = ssid.is_some();
                vec![service(Command::ShareWifi(ssid))]
            }
            QsMessage::SetAutoconnect(ssid, on) => {
                vec![service(Command::SetAutoconnect { ssid, on })]
            }
            QsMessage::SetHotspot(on) => vec![service(Command::SetHotspot(on))],
            // GNOME opens the connectivity check, which the portal redirects.
            QsMessage::OpenPortal => {
                let uri = system
                    .network
                    .portal_uri
                    .clone()
                    .unwrap_or_else(|| "http://nmcheck.gnome.org/".to_owned());
                vec![
                    Effect::Niri(crate::niri::ipc::NiriAction::Spawn(vec![
                        "xdg-open".to_owned(),
                        uri,
                    ])),
                    Effect::Close,
                ]
            }
            QsMessage::ToggleDevice(id) => Self::toggle_device(id, system),
            QsMessage::DeviceDetails(id) => {
                self.device = id;
                Vec::new()
            }
            QsMessage::TrustDevice(id, on) => vec![service(Command::TrustDevice(id, on))],
            QsMessage::ForgetDevice(id) => {
                self.device = None;
                vec![service(Command::ForgetDevice(id))]
            }
            QsMessage::SetCardProfile(card, profile) => {
                vec![service(Command::SetCardProfile { card, profile })]
            }
            QsMessage::SetPort(input, device, port) => vec![service(Command::SetPort {
                input,
                device,
                port,
            })],
            QsMessage::SelectOutput(id) => vec![service(Command::SetOutput(id))],
            QsMessage::SelectInput(id) => vec![service(Command::SetInput(id))],
        }
    }

    fn show(&mut self, page: Page, system: &SystemState) -> Vec<Effect> {
        let mut effects = self.leave();
        self.page = page;
        match page {
            Page::Wifi if system.network.wifi_enabled => {
                effects.push(service(Command::ScanWifi));
            }
            Page::Bluetooth if system.bluetooth.powered => {
                effects.push(service(Command::SetDiscovery(true)));
            }
            _ => {}
        }
        effects
    }

    /// `Esc`: put away a prompt, a QR code or a device, then go back to the
    /// tiles. `None` on the tiles, where `Esc` closes the panel.
    pub(crate) fn back(&mut self, system: &SystemState) -> Option<Vec<Effect>> {
        if self.join.take().is_some() || self.device.take().is_some() {
            return Some(Vec::new());
        }
        if std::mem::take(&mut self.sharing) {
            return Some(vec![service(Command::ShareWifi(None))]);
        }
        (self.page != Page::Main).then(|| self.show(Page::Main, system))
    }

    /// Undo what the current page started, as it is left or the panel closes.
    pub(crate) fn leave(&mut self) -> Vec<Effect> {
        self.join = None;
        self.device = None;
        let mut effects = Vec::new();
        // The key is not kept about once it is out of sight.
        if std::mem::take(&mut self.sharing) {
            effects.push(service(Command::ShareWifi(None)));
        }
        if self.page == Page::Bluetooth {
            effects.push(service(Command::SetDiscovery(false)));
        }
        effects
    }

    fn select_network(&mut self, ssid: String, system: &SystemState) -> Vec<Effect> {
        let Some(ap) = system
            .network
            .access_points
            .iter()
            .find(|ap| ap.ssid == ssid)
        else {
            return Vec::new();
        };
        if ap.state != LinkState::Idle {
            return Vec::new();
        }
        let failed = system.network.failed_ssid.as_ref() == Some(&ssid);
        // A saved profile that just failed has a stale password: ask again.
        if ap.secure && (!ap.saved || failed) {
            let first = if ap.enterprise {
                identity_key()
            } else {
                password_key()
            };
            self.join = Some(Join {
                identity: ap.enterprise.then(|| TextInputState::new("")),
                ssid,
                input: TextInputState::new(""),
                revealed: false,
                submitted: false,
                failures: 0,
            });
            return vec![Effect::Focus(first)];
        }
        self.join = None;
        vec![service(Command::ConnectWifi {
            ssid,
            password: None,
        })]
    }

    fn join_key(&mut self, press: &KeyPress) -> Vec<Effect> {
        let Some(join) = &mut self.join else {
            return Vec::new();
        };
        match join.input.apply_key(&press.to_event()) {
            Some(TextInputAction::Submit) => self.submit(),
            Some(TextInputAction::Escape) => {
                self.join = None;
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn identity_key_pressed(&mut self, press: &KeyPress) -> Vec<Effect> {
        let Some(identity) = self.join.as_mut().and_then(|j| j.identity.as_mut()) else {
            return Vec::new();
        };
        match identity.apply_key(&press.to_event()) {
            Some(TextInputAction::Submit) => vec![Effect::Focus(password_key())],
            _ => Vec::new(),
        }
    }

    fn submit(&mut self) -> Vec<Effect> {
        let Some(join) = self.join.as_mut().filter(|j| !j.input.value.is_empty()) else {
            return Vec::new();
        };
        let ssid = join.ssid.clone();
        let password = Secret::new(join.input.value.clone());
        let command = match &join.identity {
            Some(identity) if identity.value.is_empty() => {
                return vec![Effect::Focus(identity_key())];
            }
            Some(identity) => Command::JoinWifi {
                ssid,
                hidden: false,
                security: WifiSecurity::Enterprise {
                    identity: identity.value.clone(),
                    password,
                    ttls: false,
                },
            },
            None => Command::ConnectWifi {
                ssid,
                password: Some(password),
            },
        };
        join.submitted = true;
        vec![service(command)]
    }

    fn toggle_device(id: String, system: &SystemState) -> Vec<Effect> {
        let Some(device) = system.bluetooth.devices.iter().find(|d| d.id == id) else {
            return Vec::new();
        };
        match device.state {
            LinkState::Idle => vec![service(Command::ConnectDevice(id))],
            LinkState::Connected => vec![service(Command::DisconnectDevice(id))],
            LinkState::Connecting => Vec::new(),
        }
    }

    /// Follow the outcome of a join: close the prompt once connected, flag a
    /// rejected password.
    pub(crate) fn sync(&mut self, system: &SystemState) {
        let Some(join) = &mut self.join else {
            return;
        };
        let connected = system
            .network
            .access_points
            .iter()
            .any(|ap| ap.ssid == join.ssid && ap.state == LinkState::Connected);
        if connected {
            self.join = None;
        } else if join.submitted && system.network.failed_ssid.as_ref() == Some(&join.ssid) {
            join.submitted = false;
            join.failures += 1;
        }
    }
}

/// Disconnect what is on; with nothing on, connect the first.
fn toggle_vpn(system: &SystemState) -> Vec<Effect> {
    let vpns = &system.network.vpns;
    let on: Vec<Effect> = vpns
        .iter()
        .filter(|vpn| vpn.state != LinkState::Idle)
        .map(|vpn| service(Command::SetVpn(vpn.id.clone(), false)))
        .collect();
    if !on.is_empty() {
        return on;
    }
    vpns.first()
        .map(|vpn| service(Command::SetVpn(vpn.id.clone(), true)))
        .into_iter()
        .collect()
}
