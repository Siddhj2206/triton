//! The Network page's forms: a network that has to be typed in (one that
//! hides its name, or wants more than a password), a connection's details,
//! the proxy, and a VPN to import.

use crate::keys::KeyPress;
use std::path::{Path, PathBuf};
use triton_engine::Key;
use triton_kit::{TextInputAction, TextInputState};
use triton_services::{
    Command, Family, IpConfig, IpMethod, Link, LinkSettings, Metered, Network, Proxy, ProxyMode,
    Secret, WifiSecurity,
};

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
pub enum NetField {
    Name,
    Identity,
    Password,
    Address(Family),
    Gateway(Family),
    Dns(Family),
    ProxyUrl,
    ProxyHttp,
    ProxyHttps,
    ProxyFtp,
    ProxySocks,
    ProxyIgnore,
    ImportPath,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NetworkMsg {
    /// Open the form, or close it.
    Form,
    Security(Security),
    Typed(NetField, KeyPress),
    Reveal,
    Join,
    Vpn(String, bool),
    /// Open a connection's details by its id, or close them.
    Details(Option<String>),
    Metered(Metered),
    Method(Family, IpMethod),
    AutoDns(Family, bool),
    SaveDetails,
    /// Open the proxy's settings, or close them.
    ProxyForm,
    ProxyMode(ProxyMode),
    SaveProxy,
    /// Look for VPN files to import, or stop.
    ImportForm,
    /// Import this file, or the one typed in.
    Import(Option<PathBuf>),
    Wired(bool),
}

/// One IP version of [`Details`], as typed.
#[derive(Debug, Clone)]
pub struct IpDraft {
    pub method: IpMethod,
    pub address: TextInputState,
    pub gateway: TextInputState,
    /// Name servers, separated by commas.
    pub dns: TextInputState,
    pub auto_dns: bool,
}

impl IpDraft {
    fn new(config: &IpConfig) -> Self {
        Self {
            method: config.method,
            address: TextInputState::new(&config.address),
            gateway: TextInputState::new(&config.gateway),
            dns: TextInputState::new(config.dns.join(", ")),
            auto_dns: config.auto_dns,
        }
    }

    fn config(&self) -> IpConfig {
        IpConfig {
            method: self.method,
            address: self.address.value.trim().to_owned(),
            gateway: self.gateway.value.trim().to_owned(),
            dns: split_list(&self.dns.value),
            auto_dns: self.auto_dns,
        }
    }
}

fn split_list(text: &str) -> Vec<String> {
    text.split([',', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A connection's details being changed.
#[derive(Debug, Clone)]
pub struct Details {
    pub id: String,
    pub metered: Metered,
    pub ipv4: IpDraft,
    pub ipv6: IpDraft,
}

impl Details {
    fn new(link: &Link) -> Self {
        Self {
            id: link.id.clone(),
            metered: link.settings.metered,
            ipv4: IpDraft::new(&link.settings.ipv4),
            ipv6: IpDraft::new(&link.settings.ipv6),
        }
    }

    pub fn ip(&self, family: Family) -> &IpDraft {
        match family {
            Family::V4 => &self.ipv4,
            Family::V6 => &self.ipv6,
        }
    }

    fn ip_mut(&mut self, family: Family) -> &mut IpDraft {
        match family {
            Family::V4 => &mut self.ipv4,
            Family::V6 => &mut self.ipv6,
        }
    }

    pub fn settings(&self) -> LinkSettings {
        LinkSettings {
            metered: self.metered,
            ipv4: self.ipv4.config(),
            ipv6: self.ipv6.config(),
        }
    }
}

/// The proxy being changed.
#[derive(Debug, Clone)]
pub struct ProxyDraft {
    pub mode: ProxyMode,
    pub url: TextInputState,
    pub http: TextInputState,
    pub https: TextInputState,
    pub ftp: TextInputState,
    pub socks: TextInputState,
    pub ignore: TextInputState,
}

impl ProxyDraft {
    fn new(proxy: &Proxy) -> Self {
        Self {
            mode: proxy.mode,
            url: TextInputState::new(&proxy.url),
            http: TextInputState::new(&proxy.http),
            https: TextInputState::new(&proxy.https),
            ftp: TextInputState::new(&proxy.ftp),
            socks: TextInputState::new(&proxy.socks),
            ignore: TextInputState::new(proxy.ignore.join(", ")),
        }
    }

    pub fn proxy(&self) -> Proxy {
        let text = |input: &TextInputState| input.value.trim().to_owned();
        Proxy {
            mode: self.mode,
            url: text(&self.url),
            http: text(&self.http),
            https: text(&self.https),
            ftp: text(&self.ftp),
            socks: text(&self.socks),
            ignore: split_list(&self.ignore.value),
        }
    }
}

/// VPN files waiting to be imported.
#[derive(Debug, Clone)]
pub struct Import {
    /// Found in the usual places.
    pub found: Vec<PathBuf>,
    pub path: TextInputState,
}

/// Whether `path` looks like an `OpenVPN` or `WireGuard` configuration.
fn is_vpn_file(path: &Path) -> bool {
    match path.extension().and_then(|e| e.to_str()) {
        Some("ovpn") => true,
        // `.conf` is many things; a WireGuard one has an interface.
        Some("conf") => {
            std::fs::metadata(path).is_ok_and(|m| m.len() < 64 * 1024)
                && std::fs::read_to_string(path).is_ok_and(|text| text.contains("[Interface]"))
        }
        _ => false,
    }
}

/// VPN files in the folders downloads and attachments land in.
pub fn vpn_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_vpn_file(path))
        .collect();
    found.sort();
    found.dedup();
    found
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
    pub details: Option<Details>,
    pub proxy: Option<ProxyDraft>,
    pub import: Option<Import>,
}

fn where_vpn_files_are() -> Vec<PathBuf> {
    let Some(home) = triton_services::xdg::home() else {
        return Vec::new();
    };
    let config = triton_services::xdg::config_home().unwrap_or_else(|| home.join(".config"));
    let downloads =
        crate::theme::wallpaper_library::user_dir(&home, &config, "DOWNLOAD", "Downloads");
    vec![downloads, home]
}

impl Draft {
    /// Take a choice; what to ask of the system, if anything.
    pub fn update(&mut self, msg: NetworkMsg, network: &Network) -> Option<Command> {
        match msg {
            NetworkMsg::Details(id) => {
                let link = id.and_then(|id| network.links.iter().find(|l| l.id == id));
                self.details = link.map(Details::new);
                None
            }
            NetworkMsg::Metered(metered) => {
                self.details.as_mut()?.metered = metered;
                None
            }
            NetworkMsg::Method(family, method) => {
                self.details.as_mut()?.ip_mut(family).method = method;
                None
            }
            NetworkMsg::AutoDns(family, on) => {
                self.details.as_mut()?.ip_mut(family).auto_dns = on;
                None
            }
            NetworkMsg::SaveDetails => {
                let details = self.details.as_ref()?;
                let settings = details.settings();
                if settings.problem().is_some() {
                    return None;
                }
                let id = details.id.clone();
                self.details = None;
                Some(Command::SetLink(id, settings))
            }
            NetworkMsg::ProxyForm => {
                self.proxy = match self.proxy {
                    Some(_) => None,
                    None => Some(ProxyDraft::new(&network.proxy)),
                };
                None
            }
            NetworkMsg::ProxyMode(mode) => {
                self.proxy.as_mut()?.mode = mode;
                None
            }
            NetworkMsg::SaveProxy => self.proxy.take().map(|p| Command::SetProxy(p.proxy())),
            NetworkMsg::ImportForm => {
                self.import = match self.import {
                    Some(_) => None,
                    None => Some(Import {
                        found: vpn_files(&where_vpn_files_are()),
                        path: TextInputState::new(""),
                    }),
                };
                None
            }
            NetworkMsg::Import(path) => {
                let typed = self.import.as_ref().map(|i| i.path.value.trim().to_owned());
                let path = path.or_else(|| typed.filter(|t| !t.is_empty()).map(expand_home))?;
                self.import = None;
                Some(Command::ImportVpn(path))
            }
            NetworkMsg::Wired(on) => Some(Command::SetWired(on)),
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
                let (input, submit) = self.field(field)?;
                if press.key == Key::Escape {
                    match submit {
                        NetworkMsg::Join => self.form = None,
                        NetworkMsg::SaveDetails => self.details = None,
                        NetworkMsg::SaveProxy => self.proxy = None,
                        _ => self.import = None,
                    }
                    return None;
                }
                match input.apply_key(&press.to_event()) {
                    Some(TextInputAction::Submit) => self.update(submit, network),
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

    /// The input a field types into, and what pressing Enter in it does.
    fn field(&mut self, field: NetField) -> Option<(&mut TextInputState, NetworkMsg)> {
        Some(match field {
            NetField::Name | NetField::Identity | NetField::Password => {
                let form = self.form.as_mut()?;
                let input = match field {
                    NetField::Name => &mut form.name,
                    NetField::Identity => &mut form.identity,
                    _ => &mut form.password,
                };
                (input, NetworkMsg::Join)
            }
            NetField::Address(family) | NetField::Gateway(family) | NetField::Dns(family) => {
                let ip = self.details.as_mut()?.ip_mut(family);
                let input = match field {
                    NetField::Address(_) => &mut ip.address,
                    NetField::Gateway(_) => &mut ip.gateway,
                    _ => &mut ip.dns,
                };
                (input, NetworkMsg::SaveDetails)
            }
            NetField::ProxyUrl
            | NetField::ProxyHttp
            | NetField::ProxyHttps
            | NetField::ProxyFtp
            | NetField::ProxySocks
            | NetField::ProxyIgnore => {
                let proxy = self.proxy.as_mut()?;
                let input = match field {
                    NetField::ProxyUrl => &mut proxy.url,
                    NetField::ProxyHttp => &mut proxy.http,
                    NetField::ProxyHttps => &mut proxy.https,
                    NetField::ProxyFtp => &mut proxy.ftp,
                    NetField::ProxySocks => &mut proxy.socks,
                    _ => &mut proxy.ignore,
                };
                (input, NetworkMsg::SaveProxy)
            }
            NetField::ImportPath => (&mut self.import.as_mut()?.path, NetworkMsg::Import(None)),
        })
    }

    /// Close the form once its network is up.
    pub fn joined(&mut self, connected: Option<&str>) {
        let sent = self.form.as_ref().and_then(|f| f.sent.as_deref());
        if sent.is_some() && sent == connected {
            self.form = None;
        }
    }
}

/// A typed path, with `~` for the home folder.
fn expand_home(path: String) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    }
}
