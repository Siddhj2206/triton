//! What went into a combo jack. A jack that cannot tell headphones from a
//! headset or a microphone asks, as GNOME's `audioDeviceSelection.js` does
//! when gvc says so: here a note offering each, which goes once the plug is
//! out again.

use std::time::Instant;

use triton_services::{Command, JackUse, Notification, SystemState};

use super::TritonShell;
use super::events::Commands;

const CHOICES: [(&str, &str, JackUse); 3] = [
    ("headphones", "Headphones", JackUse::Headphones),
    ("headset", "Headset", JackUse::Headset),
    ("microphone", "Microphone", JackUse::Microphone),
];

impl TritonShell {
    /// Ask about each jack just plugged; let go of the notes of those
    /// unplugged. A card seen for the first time is not asked about, as gvc
    /// does not.
    pub(super) fn follow_jacks(&mut self, before: &SystemState, now: Instant) -> Commands {
        let plugged = |state: &SystemState, name: &str| {
            state
                .audio
                .cards
                .iter()
                .find(|c| c.name == name)
                .and_then(|c| c.jack)
                .map(|j| j.plugged)
        };
        let mut cmds = Vec::new();
        let out: Vec<u32> = self
            .jack_notes
            .iter()
            .filter(|(_, card)| plugged(&self.state.system, card) != Some(true))
            .map(|(id, _)| *id)
            .collect();
        for id in out {
            self.jack_notes.remove(&id);
            cmds.extend(self.withdrawn(id, now));
        }
        let asking: Vec<(String, triton_services::ComboJack)> = self
            .state
            .system
            .audio
            .cards
            .iter()
            .filter_map(|c| Some((c.name.clone(), c.jack?)))
            .filter(|(name, jack)| jack.plugged && plugged(before, name) == Some(false))
            .collect();
        for (card, jack) in asking {
            let actions = CHOICES
                .iter()
                .filter(|(_, _, what)| match what {
                    JackUse::Headphones => true,
                    JackUse::Headset => jack.headset,
                    JackUse::Microphone => jack.mic,
                })
                .map(|(key, label, _)| ((*key).to_owned(), (*label).to_owned()))
                .collect();
            self.own_notes = self.own_notes.wrapping_sub(1);
            let id = self.own_notes;
            self.jack_notes.insert(id, card);
            let note = Notification {
                id,
                app_name: "System".to_owned(),
                summary: "Select audio device".to_owned(),
                body: "Something was plugged into the audio jack. What is it?".to_owned(),
                actions,
                ..Notification::default()
            };
            cmds.extend(self.notified(note, now));
        }
        cmds
    }

    /// Whether `command` was about a jack note, which is the shell's own and
    /// never the notification service's. A choice is passed on and the note
    /// goes.
    pub(super) fn answered_jack(&mut self, command: &Command, now: Instant) -> Option<Commands> {
        match command {
            Command::InvokeAction(id, key) => {
                let card = self.jack_notes.remove(id)?;
                if let Some((_, _, what)) = CHOICES.iter().find(|(k, _, _)| k == key) {
                    self.tell(Command::UseJack { card, what: *what });
                }
                Some(self.withdrawn(*id, now))
            }
            Command::CloseNotification(id, _) => self.jack_notes.remove(id).map(|_| Vec::new()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use triton_services::{ComboJack, Event, Update, fake};

    use super::*;
    use crate::state::BackendMode;

    fn plug(shell: &mut TritonShell, plugged: bool, now: Instant) {
        let mut audio = shell.state.system.audio.clone();
        audio.cards[0].jack = Some(ComboJack {
            plugged,
            headset: true,
            mic: false,
        });
        shell.service_event(Event::Update(Update::Audio(audio)), now);
    }

    #[test]
    fn plugging_a_combo_jack_asks_what_it_is_and_unplugging_withdraws() {
        let now = Instant::now();
        let mut shell = TritonShell::new(BackendMode::Fake);
        shell.state.system = fake::state();
        plug(&mut shell, true, now);
        let (&id, _) = shell.jack_notes.iter().next().expect("asked");
        let note = shell.state.inbox.get(id).expect("shown");
        let keys: Vec<&str> = note.note.actions.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["headphones", "headset"]);
        plug(&mut shell, false, now);
        assert!(shell.jack_notes.is_empty());
        assert!(shell.state.inbox.history().all(|e| e.note.id != id));

        plug(&mut shell, true, now);
        let (&id, _) = shell.jack_notes.iter().next().expect("asked again");
        shell.send(Command::InvokeAction(id, "headset".to_owned()), now);
        assert!(shell.jack_notes.is_empty());
        assert!(shell.state.inbox.history().all(|e| e.note.id != id));
    }
}
