//! What is being typed on the Users, Date & Time and Region pages.

use triton_engine::Key;
use triton_kit::{TextInputAction, TextInputState};
use triton_services::{Command, Secret};

use crate::keys::KeyPress;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    Old,
    New,
    Again,
    Zone,
    Language,
    Formats,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SystemMsg {
    Typed(Field, KeyPress),
    /// Keep the typed name.
    Rename,
    /// Open the password form, or close it.
    PasswordForm,
    Reveal,
    ChangePassword,
    /// Open one of the long lists, or close it.
    List(Field),
}

#[derive(Clone, Default)]
pub struct PasswordForm {
    pub old: TextInputState,
    pub new: TextInputState,
    pub again: TextInputState,
    pub revealed: bool,
    pub waiting: bool,
}

impl PasswordForm {
    /// What stops it being sent, if anything.
    pub fn problem(&self) -> Option<&'static str> {
        let (new, again) = (&self.new.value, &self.again.value);
        if !again.is_empty() && new != again {
            return Some("The new passwords do not match");
        }
        (!new.is_empty() && *new == self.old.value).then_some("The new password is the old one")
    }

    pub fn ready(&self) -> bool {
        !self.old.value.is_empty()
            && !self.new.value.is_empty()
            && self.new.value == self.again.value
            && self.problem().is_none()
            && !self.waiting
    }
}

#[derive(Clone, Default)]
pub struct Draft {
    /// The name as typed, once typing starts.
    pub name: Option<TextInputState>,
    pub password: Option<PasswordForm>,
    /// How the last password change went.
    pub outcome: Option<bool>,
    pub list: Option<Field>,
    pub filter: TextInputState,
}

// Typed passwords stay out of logs.
impl std::fmt::Debug for Draft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Draft")
            .field("list", &self.list)
            .field("outcome", &self.outcome)
            .finish_non_exhaustive()
    }
}

impl Draft {
    /// Take a choice; what to ask of the system, if anything. `held` is the
    /// name as it is.
    pub fn update(&mut self, msg: SystemMsg, held: &str) -> Option<Command> {
        match msg {
            SystemMsg::PasswordForm => {
                self.outcome = None;
                self.password = self.password.is_none().then(PasswordForm::default);
                None
            }
            SystemMsg::Reveal => {
                let form = self.password.as_mut()?;
                form.revealed = !form.revealed;
                None
            }
            SystemMsg::ChangePassword => {
                let form = self.password.as_mut().filter(|f| f.ready())?;
                form.waiting = true;
                self.outcome = None;
                Some(Command::ChangePassword {
                    old: Secret::new(form.old.value.clone()),
                    new: Secret::new(form.new.value.clone()),
                })
            }
            SystemMsg::List(field) => {
                self.list = (self.list != Some(field)).then_some(field);
                self.filter = TextInputState::new("");
                None
            }
            SystemMsg::Rename => {
                let name = self.name.take()?.value.trim().to_owned();
                (!name.is_empty() && name != held).then_some(Command::SetRealName(name))
            }
            SystemMsg::Typed(field, press) => self.typed(field, &press, held),
        }
    }

    fn typed(&mut self, field: Field, press: &KeyPress, held: &str) -> Option<Command> {
        let input = match field {
            Field::Name => self
                .name
                .get_or_insert_with(|| TextInputState::new(held.to_owned())),
            Field::Old => &mut self.password.as_mut()?.old,
            Field::New => &mut self.password.as_mut()?.new,
            Field::Again => &mut self.password.as_mut()?.again,
            Field::Zone | Field::Language | Field::Formats => &mut self.filter,
        };
        if press.key == Key::Escape {
            match field {
                Field::Name => self.name = None,
                Field::Old | Field::New | Field::Again => self.password = None,
                Field::Zone | Field::Language | Field::Formats => self.list = None,
            }
            return None;
        }
        match input.apply_key(&press.to_event()) {
            Some(TextInputAction::Submit) if field == Field::Name => {
                self.update(SystemMsg::Rename, held)
            }
            Some(TextInputAction::Submit) => self.update(SystemMsg::ChangePassword, held),
            _ => None,
        }
    }

    /// `passwd` answered.
    pub fn password_changed(&mut self, changed: bool) {
        self.outcome = Some(changed);
        if changed {
            self.password = None;
        } else if let Some(form) = &mut self.password {
            form.waiting = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_is_sent_only_when_it_is_typed_twice_alike() {
        let mut draft = Draft::default();
        draft.update(SystemMsg::PasswordForm, "");
        let form = draft.password.as_mut().expect("form");
        form.old = TextInputState::new("old one".to_owned());
        form.new = TextInputState::new("new one".to_owned());
        form.again = TextInputState::new("new on".to_owned());
        assert!(draft.update(SystemMsg::ChangePassword, "").is_none());
        draft.password.as_mut().expect("form").again = TextInputState::new("new one".to_owned());
        assert!(draft.update(SystemMsg::ChangePassword, "").is_some());
        // Not twice while the first is still being checked.
        assert!(draft.update(SystemMsg::ChangePassword, "").is_none());
        draft.password_changed(true);
        assert!(draft.password.is_none());
    }
}
