use super::*;
/// What the services last reported of each slice the shell changes ahead
/// of them ([`SystemState::predict`]), to go back to when the change fails.
/// A slice is held from its first prediction and follows every report after.
#[derive(Debug, Default)]
pub(in crate::shell) struct Predicted {
    audio: Option<Audio>,
    brightness: Option<Option<u8>>,
    power: Option<Power>,
}

impl Predicted {
    /// `update` is about to be shown before the service has done it.
    pub(super) fn hold(&mut self, update: &Update, system: &SystemState) {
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
    pub(super) fn reported(&mut self, update: &Update) {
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
    pub(super) fn failed(&mut self, failure: &Failure) -> Option<Update> {
        match failure {
            Failure::Sound => self.audio.take().map(Update::Audio),
            Failure::Brightness => self.brightness.take().map(Update::Brightness),
            Failure::PowerProfile => self.power.take().map(Update::Power),
            _ => None,
        }
    }
}
