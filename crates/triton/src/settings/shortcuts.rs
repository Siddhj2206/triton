//! The Shortcuts page: what is open, recording, or waiting on an answer.

use triton_engine::{Chord, Key};
use triton_kit::TextInputState;

use crate::keys::KeyPress;
use crate::niri::binds::shipped_binds;
use crate::niri::shortcuts::{Bind, Changes, Config, Entry, chord_key, is_one_action, key_id};

/// Which text field of the page a key went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Filter,
    Name,
    Command,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ShortcutMsg {
    Typed(Field, KeyPress),
    /// Show or hide what can be done with a shortcut.
    Open(String),
    /// Start the form for a new one.
    Add,
    /// The new one runs a command, or a niri action.
    Kind(bool),
    CancelForm,
    /// Press new keys for the shortcut on these.
    Move(String),
    /// Press the keys for the one in the form.
    Record,
    StopRecording,
    /// Take the keys from what has them.
    Replace,
    Leave,
    Remove(String),
    /// Back to what these keys did before any change.
    Reset(String),
    ResetAll,
}

/// The form for a shortcut of one's own.
#[derive(Debug, Clone, Default)]
pub struct Form {
    pub name: TextInputState,
    pub command: TextInputState,
    pub niri_action: bool,
}

impl Form {
    /// What it would bind to `key`.
    fn bind(&self, key: String) -> Option<Bind> {
        let what = self.command.value.trim();
        let name = self.name.value.trim();
        if what.is_empty() {
            return None;
        }
        if !self.niri_action {
            return Some(Bind::command(key, name, what));
        }
        let action = format!("{};", what.trim_end_matches(';'));
        is_one_action(&action).then(|| Bind {
            title: (!name.is_empty()).then(|| Some(name.to_owned())),
            ..Bind::new(key, action)
        })
    }

    pub fn ready(&self) -> bool {
        self.bind("Super+A".to_owned()).is_some()
    }
}

/// What the keys being recorded are for.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Move(Box<Entry>),
    New,
}

/// Keys that already do something, and what is waiting for them.
#[derive(Debug, Clone)]
pub struct Taken {
    bind: Bind,
    was: Option<Box<Entry>>,
    pub keys: String,
    pub by: String,
    /// The file that binds them has the last word.
    pub fixed: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub filter: TextInputState,
    /// The shortcut whose buttons show, by [`key_id`].
    pub open: Option<String>,
    pub form: Option<Form>,
    pub recording: Option<Target>,
    pub taken: Option<Taken>,
}

fn field_key(press: &KeyPress, field: &mut TextInputState) {
    if press.key == Key::Escape {
        *field = TextInputState::new("");
    } else {
        let _ = field.apply_key(&press.to_event());
    }
}

impl Draft {
    /// Take a choice; the new set of changes, if it makes any.
    pub fn update(
        &mut self,
        msg: ShortcutMsg,
        config: &Config,
        changes: &Changes,
    ) -> Option<Changes> {
        let shipped = shipped_binds();
        let (entries, _) = config.listing(&shipped, changes);
        let find = |key: &str| entries.iter().find(|e| key_id(&e.bind.key) == key_id(key));
        let mut next = changes.clone();
        match msg {
            ShortcutMsg::Typed(field, press) => {
                let target = match (field, &mut self.form) {
                    (Field::Filter, _) => &mut self.filter,
                    (Field::Name, Some(form)) => &mut form.name,
                    (Field::Command, Some(form)) => &mut form.command,
                    _ => return None,
                };
                field_key(&press, target);
            }
            ShortcutMsg::Open(key) => {
                let key = key_id(&key);
                self.open = (self.open.as_ref() != Some(&key)).then_some(key);
                self.recording = None;
                self.taken = None;
            }
            ShortcutMsg::Add => {
                self.form = Some(Form::default());
                self.recording = None;
                self.taken = None;
            }
            ShortcutMsg::Kind(niri_action) => {
                if let Some(form) = &mut self.form {
                    form.niri_action = niri_action;
                }
            }
            ShortcutMsg::CancelForm => {
                self.form = None;
                self.recording = None;
                self.taken = None;
            }
            ShortcutMsg::Move(key) => {
                self.taken = None;
                self.recording = find(&key).map(|e| Target::Move(Box::new(e.clone())));
            }
            ShortcutMsg::Record => {
                self.taken = None;
                self.recording = self
                    .form
                    .as_ref()
                    .filter(|f| f.ready())
                    .map(|_| Target::New);
            }
            ShortcutMsg::StopRecording => self.recording = None,
            ShortcutMsg::Replace => {
                let taken = self.taken.take().filter(|t| t.fixed.is_none())?;
                next.set(taken.bind, taken.was.as_deref(), &shipped);
                self.done();
            }
            ShortcutMsg::Leave => self.taken = None,
            ShortcutMsg::Remove(key) => {
                next.remove(find(&key)?, &shipped);
                self.open = None;
            }
            ShortcutMsg::Reset(key) => {
                next.reset(&key, &shipped);
                self.open = None;
            }
            ShortcutMsg::ResetAll => {
                next = Changes::default();
                self.open = None;
            }
        }
        (next != *changes).then_some(next)
    }

    fn done(&mut self) {
        self.open = None;
        self.form = None;
        self.recording = None;
        self.taken = None;
    }

    /// A key pressed while recording.
    pub fn chord(&mut self, chord: &Chord, config: &Config, changes: &Changes) -> Option<Changes> {
        let held = chord.modifiers;
        let plain = !(held.logo || held.ctrl || held.alt || held.shift);
        if plain && matches!(chord.key.as_str(), "Escape" | "BackSpace") {
            self.recording = None;
            return None;
        }
        // Not a usable shortcut: keep listening.
        let key = chord_key(chord)?;
        let target = self.recording.take()?;
        let (bind, was) = match target {
            Target::Move(entry) => {
                let mut bind = entry.bind.clone();
                bind.key = key;
                (bind, Some(entry))
            }
            Target::New => (self.form.as_ref()?.bind(key)?, None),
        };

        let shipped = shipped_binds();
        let (entries, _) = config.listing(&shipped, changes);
        let same = |a: &str, b: &str| key_id(a) == key_id(b);
        let holder = entries.iter().find(|e| {
            same(&e.bind.key, &bind.key)
                && !was.as_ref().is_some_and(|w| same(&w.bind.key, &bind.key))
        });
        if let Some(holder) = holder {
            let fixed = match (&holder.from, holder.fixed) {
                (crate::niri::shortcuts::Origin::File(file), true) => Some(file.clone()),
                _ => None,
            };
            self.taken = Some(Taken {
                keys: bind.key.clone(),
                by: holder.bind.name(),
                fixed,
                bind,
                was,
            });
            return None;
        }
        let mut next = changes.clone();
        next.set(bind, was.as_deref(), &shipped);
        self.done();
        (next != *changes).then_some(next)
    }
}

#[cfg(test)]
mod tests {
    use triton_engine::Modifiers;

    use super::*;

    fn chord(key: &str) -> Chord {
        Chord {
            key: key.to_owned(),
            modifiers: Modifiers {
                logo: true,
                ..Modifiers::default()
            },
        }
    }

    fn bound(changes: &Changes, key: &str) -> Option<String> {
        let (entries, _) = Config::default().listing(&shipped_binds(), changes);
        entries
            .iter()
            .find(|e| key_id(&e.bind.key) == key_id(key))
            .map(|e| e.bind.name())
    }

    fn typed(draft: &mut Draft, field: Field, text: &str) {
        for c in text.chars() {
            let press = KeyPress {
                key: Key::Char(c),
                utf8: Some(c.to_string()),
                ctrl: false,
                shift: false,
            };
            let msg = ShortcutMsg::Typed(field, press);
            draft.update(msg, &Config::default(), &Changes::default());
        }
    }

    #[test]
    fn taken_keys_ask_before_they_are_replaced() {
        let (config, none) = (Config::default(), Changes::default());
        let mut draft = Draft::default();
        draft.update(ShortcutMsg::Add, &config, &none);
        typed(&mut draft, Field::Name, "Term");
        typed(&mut draft, Field::Command, "foot");
        draft.update(ShortcutMsg::Record, &config, &none);
        assert_eq!(draft.chord(&chord("x"), &config, &none), None);
        assert_eq!(
            draft.taken.as_ref().map(|t| t.by.as_str()),
            Some("Power Menu")
        );
        let changes = draft
            .update(ShortcutMsg::Replace, &config, &none)
            .expect("replaced");
        assert_eq!(bound(&changes, "Super+X").as_deref(), Some("Term"));
        assert!(draft.form.is_none());
    }

    #[test]
    fn moving_a_shortcut_to_free_keys_applies_at_once() {
        let (config, none) = (Config::default(), Changes::default());
        let mut draft = Draft::default();
        draft.update(ShortcutMsg::Move("Super+X".to_owned()), &config, &none);
        let changes = draft.chord(&chord("p"), &config, &none).expect("moved");
        assert_eq!(bound(&changes, "Super+P").as_deref(), Some("Power Menu"));
        assert_eq!(bound(&changes, "Super+X"), None);
        assert!(draft.recording.is_none());
    }

    #[test]
    fn escape_stops_recording_and_a_bad_action_cannot_be_recorded() {
        let (config, none) = (Config::default(), Changes::default());
        let mut draft = Draft::default();
        draft.update(ShortcutMsg::Add, &config, &none);
        draft.update(ShortcutMsg::Record, &config, &none);
        assert!(draft.recording.is_none(), "nothing to run yet");
        typed(&mut draft, Field::Command, "foot");
        draft.update(ShortcutMsg::Record, &config, &none);
        let escape = Chord {
            key: "Escape".to_owned(),
            modifiers: Modifiers::default(),
        };
        assert_eq!(draft.chord(&escape, &config, &none), None);
        assert!(draft.recording.is_none());
    }
}
