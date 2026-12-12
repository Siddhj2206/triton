//! Device state transitions, optimistic updates and command coalescing.

use super::*;

impl Bluetooth {
    pub fn connected(&self) -> impl Iterator<Item = &BluetoothDevice> {
        self.devices
            .iter()
            .filter(|d| d.state == LinkState::Connected)
    }

    pub fn sort(&mut self) {
        self.devices.sort_by(|a, b| {
            (b.state != LinkState::Idle)
                .cmp(&(a.state != LinkState::Idle))
                .then(b.paired.cmp(&a.paired))
                .then_with(|| a.name.cmp(&b.name))
        });
    }
}

impl Audio {
    pub fn default_output(&self) -> Option<&AudioDevice> {
        self.outputs.iter().find(|d| d.is_default)
    }

    /// Take in what `command` asks of the sound server, as it will answer.
    pub(crate) fn take(&mut self, command: &Command) {
        match command {
            Command::SetVolume(percent) => {
                self.volume = (*percent).min(150);
                self.muted = false;
            }
            Command::SetMuted(muted) => self.muted = *muted,
            Command::SetMicVolume(percent) => {
                self.mic_volume = (*percent).min(150);
                self.mic_muted = false;
            }
            Command::SetMicMuted(muted) => self.mic_muted = *muted,
            Command::SetBalance(balance) => self.balance = (*balance).clamp(-100, 100),
            Command::SetAlertVolume(percent) => self.alert_volume = (*percent).min(100),
            Command::SetOutput(id) => {
                for device in &mut self.outputs {
                    device.is_default = device.id == *id;
                }
            }
            Command::SetInput(id) => {
                for device in &mut self.inputs {
                    device.is_default = device.id == *id;
                }
            }
            Command::SetStreamVolume(index, volume) => {
                if let Some(s) = self.streams.iter_mut().find(|s| s.index == *index) {
                    s.volume = *volume;
                }
            }
            Command::SetStreamMuted(index, muted) => {
                if let Some(s) = self.streams.iter_mut().find(|s| s.index == *index) {
                    s.muted = *muted;
                }
            }
            Command::SetCardProfile { card, profile } => {
                for c in self.cards.iter_mut().filter(|c| c.name == *card) {
                    c.active.clone_from(profile);
                }
            }
            Command::SetPort {
                input,
                device,
                port,
            } => {
                let devices = if *input {
                    &mut self.inputs
                } else {
                    &mut self.outputs
                };
                for d in devices.iter_mut().filter(|d| d.id == *device) {
                    d.port = Some(port.clone());
                }
            }
            _ => {}
        }
    }

    /// The card a device belongs to.
    pub fn card_of(&self, device: &AudioDevice) -> Option<&AudioCard> {
        let name = device.card.as_ref()?;
        self.cards.iter().find(|c| &c.name == name)
    }

    /// The sound card of a Bluetooth device, by its address.
    pub fn bluetooth_card(&self, address: &str) -> Option<&AudioCard> {
        self.cards.iter().find(|c| {
            c.bluetooth
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(address))
        })
    }
}

impl PowerProfile {
    /// The `power-profiles-daemon` name.
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    pub fn from_wire(name: &str) -> Option<Self> {
        match name {
            "power-saver" => Some(Self::PowerSaver),
            "balanced" => Some(Self::Balanced),
            "performance" => Some(Self::Performance),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::PowerSaver => "Power saver",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
        }
    }
}

impl SystemState {
    /// What the system will say after `command`, for the commands whose
    /// outcome is certain enough to show before it does: sliders and
    /// switches follow the finger. Only the part touched is copied.
    pub fn predict(&self, command: &Command) -> Vec<Update> {
        match command {
            Command::SetVolume(_)
            | Command::SetMuted(_)
            | Command::SetMicVolume(_)
            | Command::SetMicMuted(_)
            | Command::SetOutput(_)
            | Command::SetInput(_)
            | Command::SetStreamVolume(..)
            | Command::SetStreamMuted(..)
            | Command::SetBalance(_)
            | Command::SetAlertVolume(_) => {
                let mut audio = self.audio.clone();
                audio.take(command);
                if audio == self.audio {
                    Vec::new()
                } else {
                    vec![Update::Audio(audio)]
                }
            }
            Command::SetBrightness(percent) => {
                let next = self.brightness.map(|_| (*percent).min(100));
                if next == self.brightness {
                    Vec::new()
                } else {
                    vec![Update::Brightness(next)]
                }
            }
            Command::SetPowerProfile(profile) if self.power.active_profile != Some(*profile) => {
                let mut power = self.power.clone();
                power.active_profile = Some(*profile);
                vec![Update::Power(power)]
            }
            _ => Vec::new(),
        }
    }

    /// The password prompt that should be on screen.
    pub fn prompt(&self) -> Option<&AuthRequest> {
        self.auth
            .as_ref()
            .or(self.network_auth.as_ref())
            .or(self.bluetooth_auth.as_ref())
            .or(self.drive_auth.as_ref())
            .or(self.keyring_auth.as_ref())
    }
}

impl Command {
    /// `true` when a newer command of the same kind makes this one pointless.
    pub fn supersedes(&self, older: &Self) -> bool {
        if let (Self::SetStreamVolume(new, _), Self::SetStreamVolume(old, _)) = (self, older) {
            return new == old;
        }
        if let (Self::SetMonitorBrightness(new, _), Self::SetMonitorBrightness(old, _)) =
            (self, older)
        {
            return new == old;
        }
        // The same player's, not another's.
        match (self, older) {
            (Self::SeekMedia(new, _), Self::SeekMedia(old, _))
            | (Self::SetMediaVolume(new, _), Self::SetMediaVolume(old, _)) => return new == old,
            _ => {}
        }
        matches!(
            (self, older),
            (Self::SetVolume(_), Self::SetVolume(_))
                | (
                    Self::SetNightLightTemperature(_),
                    Self::SetNightLightTemperature(_)
                )
                | (Self::SetMicVolume(_), Self::SetMicVolume(_))
                | (Self::SetBalance(_), Self::SetBalance(_))
                | (Self::SetAlertVolume(_), Self::SetAlertVolume(_))
                | (Self::WatchMicLevel(_), Self::WatchMicLevel(_))
                | (Self::SetBrightness(_), Self::SetBrightness(_))
                | (Self::SetKeyboardLight(_), Self::SetKeyboardLight(_))
        )
    }
}
