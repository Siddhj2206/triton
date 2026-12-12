use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountMsg {
    RealNameKey(KeyPress),
    UsernameKey(KeyPress),
    PasswordKey(KeyPress),
    ConfirmKey(KeyPress),
    ToggleReveal,
}

pub(super) struct AccountState {
    pub(super) real_name: TextInputState,
    pub(super) username: TextInputState,
    pub(super) username_edited: bool,
    pub(super) password: TextInputState,
    pub(super) confirm: TextInputState,
    pub(super) revealed: bool,
    pub(super) account_focus: AccountField,
    pub(super) creating_account: bool,
    pub(super) pending_password: Option<Secret>,
    pub(super) created_username: Option<String>,
    pub(super) created_password: Option<Secret>,
}

impl OobeApp {
    pub(super) fn update_account(&mut self, msg: AccountMsg) -> bool {
        let mut refocus = false;
        match msg {
            AccountMsg::RealNameKey(press) => {
                if press.key == Key::Tab || press.key == Key::Enter {
                    self.account.account_focus = AccountField::Username;
                    refocus = true;
                } else {
                    self.account.real_name.apply_key(&press.to_event());
                    if !self.account.username_edited {
                        self.account.username =
                            TextInputState::new(slugify_username(&self.account.real_name.value));
                    }
                    self.error = None;
                }
            }
            AccountMsg::UsernameKey(press) => {
                if press.key == Key::Tab || press.key == Key::Enter {
                    self.account.account_focus = AccountField::Password;
                    refocus = true;
                } else {
                    self.account.username_edited = true;
                    self.account.username.apply_key(&press.to_event());
                    self.error = None;
                }
            }
            AccountMsg::PasswordKey(press) => {
                if press.key == Key::Tab || press.key == Key::Enter {
                    self.account.account_focus = AccountField::Confirm;
                    refocus = true;
                } else {
                    self.account.password.apply_key(&press.to_event());
                    self.error = None;
                }
            }
            AccountMsg::ConfirmKey(press) => {
                if press.key == Key::Tab {
                    self.account.account_focus = AccountField::RealName;
                    refocus = true;
                } else if press.key == Key::Enter {
                    if self.can_advance() {
                        self.advance();
                        refocus = true;
                    }
                } else {
                    self.account.confirm.apply_key(&press.to_event());
                    self.error = None;
                }
            }
            AccountMsg::ToggleReveal => {
                self.account.revealed = !self.account.revealed;
            }
        }
        refocus
    }
}
