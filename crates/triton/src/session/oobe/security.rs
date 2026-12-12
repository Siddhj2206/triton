use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityMsg {
    ToggleTpm2,
    ToggleSecureBoot,
    LuksPassKey(KeyPress),
}

pub(super) struct SecurityState {
    pub(super) enroll_tpm2: bool,
    pub(super) enroll_secure_boot: bool,
    pub(super) luks_passphrase: TextInputState,
}

impl OobeApp {
    pub(super) fn update_security(&mut self, msg: SecurityMsg) -> bool {
        let mut refocus = false;
        match msg {
            SecurityMsg::ToggleTpm2 => {
                self.security.enroll_tpm2 = !self.security.enroll_tpm2;
                self.error = None;
                if self.security.enroll_tpm2 {
                    refocus = true;
                }
            }
            SecurityMsg::ToggleSecureBoot => {
                self.security.enroll_secure_boot = !self.security.enroll_secure_boot;
                self.error = None;
            }
            SecurityMsg::LuksPassKey(press) => {
                if press.key == Key::Enter && self.can_advance() {
                    self.advance();
                    refocus = true;
                } else {
                    self.security.luks_passphrase.apply_key(&press.to_event());
                    self.error = None;
                }
            }
        }
        refocus
    }
}
