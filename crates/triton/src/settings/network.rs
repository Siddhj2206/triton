//! The Network page's form for a network that has to be typed in: one that
//! hides its name, or wants more than a password.

use triton_engine::Key;
use triton_kit::{TextInputAction, TextInputState};
use triton_services::{Command, Secret, WifiSecurity};

use crate::keys::KeyPress;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    Open,
    Password,
    /// 802.1X by PEAP.
    Peap,
    /// 802.1X by TTLS.
    Ttls,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiField {
    Name,
    Identity,
    Password,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NetworkMsg {
    /// Open the form, or close it.
    Form,
    Security(Security),
    Typed(WifiField, KeyPress),
    Reveal,
    Join,
    Vpn(String, bool),
}

#[derive(Clone)]
pub struct Form {
    pub name: TextInputState,
    pub identity: TextInputState,
    pub password: TextInputState,
    pub security: Security,
    pub revealed: bool,
    /// The name last sent off, to say how it went.
    pub sent: Option<String>,
}

// The typed password stays out of logs.
impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Form")
            .field("security", &self.security)
            .field("sent", &self.sent)
            .finish_non_exhaustive()
    }
}

impl Default for Form {
    fn default() -> Self {
        Self {
            name: TextInputState::new(""),
            identity: TextInputState::new(""),
            password: TextInputState::new(""),
            security: Security::Password,
            revealed: false,
            sent: None,
        }
    }
}

impl Form {
    pub fn enterprise(&self) -> bool {
        matches!(self.security, Security::Peap | Security::Ttls)
    }

    /// What joining would ask for, once enough is filled in.
    pub fn request(&self) -> Option<Command> {
        let ssid = self.name.value.clone();
        let password = Secret::new(self.password.value.clone());
        let typed = !self.password.value.is_empty();
        let security = match self.security {
            Security::Open => WifiSecurity::Open,
            Security::Password if typed => WifiSecurity::Password(password),
            Security::Peap | Security::Ttls if typed && !self.identity.value.is_empty() => {
                WifiSecurity::Enterprise {
                    identity: self.identity.value.clone(),
                    password,
                    ttls: self.security == Security::Ttls,
                }
            }
            _ => return None,
        };
        (!ssid.is_empty()).then_some(Command::JoinWifi {
            ssid,
            // Asking for it by name also finds one that is not hidden.
            hidden: true,
            security,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub form: Option<Form>,
}

impl Draft {
    /// Take a choice; what to ask of the system, if anything.
    pub fn update(&mut self, msg: NetworkMsg) -> Option<Command> {
        match msg {
            NetworkMsg::Form => {
                self.form = self.form.is_none().then(Form::default);
                None
            }
            NetworkMsg::Vpn(id, on) => Some(Command::SetVpn(id, on)),
            NetworkMsg::Security(security) => {
                self.form.as_mut()?.security = security;
                None
            }
            NetworkMsg::Reveal => {
                let form = self.form.as_mut()?;
                form.revealed = !form.revealed;
                None
            }
            NetworkMsg::Typed(field, press) => {
                let form = self.form.as_mut()?;
                if press.key == Key::Escape {
                    self.form = None;
                    return None;
                }
                let input = match field {
                    WifiField::Name => &mut form.name,
                    WifiField::Identity => &mut form.identity,
                    WifiField::Password => &mut form.password,
                };
                match input.apply_key(&press.to_event()) {
                    Some(TextInputAction::Submit) => self.update(NetworkMsg::Join),
                    _ => None,
                }
            }
            NetworkMsg::Join => {
                let form = self.form.as_mut()?;
                let request = form.request()?;
                form.sent = Some(form.name.value.clone());
                Some(request)
            }
        }
    }

    /// Close the form once its network is up.
    pub fn joined(&mut self, connected: Option<&str>) {
        let sent = self.form.as_ref().and_then(|f| f.sent.as_deref());
        if sent.is_some() && sent == connected {
            self.form = None;
        }
    }
}
