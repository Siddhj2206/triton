//! `triton oobe`: Mercury's fullscreen First-Boot Out-of-Box Experience.
//!
//! Dynamic stepper:
//! Welcome (Language & Keyboard) -> Wi-Fi (auto-skipped if online) -> Timezone ->
//! Account (`systemd-homed`) -> Fingerprint (`fprintd`, if reader present) ->
//! Security (TPM2 / Secure Boot, if applicable) -> Finish (`mercury-oobe-finish`
//! + direct `greetd` session handoff).

mod view;

use std::path::{Path, PathBuf};
use std::sync::mpsc as std_mpsc;
use std::thread;
use std::time::Instant;

use thiserror::Error;
use triton_engine::{
    AppCommand, Element, EngineError, EventSender, ImageStore, Key, NodeKey, OutputInfo, ShellApp,
    SurfaceSpec, ViewContext, event_channel, run_with_events,
};
use triton_kit::{TextInputState, Theme};
use triton_services::fake::mercury::mock_capabilities;
use triton_services::greetd::Greetd;
use triton_services::homed::CreateHomeRequest;
use triton_services::mercury::{self, OobeFinishRequest, OobeFinishResult, SystemCapabilities};
use triton_services::{
    AccessPoint, Command, Config, Enroll, Event, LinkState, Network, Secret, ServiceHandle, Update,
    fprintd, homed, localed,
};

use crate::keyboard::{Layout, Rules};
use crate::keys::KeyPress;
use crate::locale::Locales;
use crate::schedule;
use crate::session::setup;
use crate::settings::FINGERS;
use crate::theme::backdrop::Backdrop;

const NAMESPACE: &str = "triton-oobe";
const MIN_PASSWORD_LEN: usize = 4;

const CURATED_LOCALES: &[(&str, &str)] = &[
    ("en_US.UTF-8", "English (United States)"),
    ("en_GB.UTF-8", "English (United Kingdom)"),
    ("de_DE.UTF-8", "German (Germany)"),
    ("fr_FR.UTF-8", "French (France)"),
    ("es_ES.UTF-8", "Spanish (Spain)"),
    ("it_IT.UTF-8", "Italian (Italy)"),
    ("pt_BR.UTF-8", "Portuguese (Brazil)"),
    ("nl_NL.UTF-8", "Dutch (Netherlands)"),
    ("sv_SE.UTF-8", "Swedish (Sweden)"),
    ("pl_PL.UTF-8", "Polish (Poland)"),
    ("en_IN.UTF-8", "English (India)"),
    ("ja_JP.UTF-8", "Japanese (Japan)"),
];

const PREFERRED_KB_CODES: &[&str] = &["us", "gb", "de", "fr", "es", "jp", "in", "it", "pt", "nl"];

const FALLBACK_LAYOUTS: &[(&str, &str)] = &[
    ("us", "English (US)"),
    ("gb", "English (UK)"),
    ("de", "German"),
    ("fr", "French"),
    ("es", "Spanish"),
    ("jp", "Japanese"),
    ("in", "English (India)"),
];

#[derive(Debug, Clone, Default, PartialEq, Eq, clap::Args)]
pub struct OobeOptions {
    /// Run with simulated Wi-Fi, homed, fingerprint, and security steps.
    #[arg(long)]
    pub mock: bool,
}

#[derive(Debug, Error)]
pub enum OobeError {
    #[error(transparent)]
    Engine(#[from] EngineError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OobeStep {
    Welcome,
    Wifi,
    Timezone,
    Account,
    Fingerprint,
    Security,
    Finish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WelcomePicker {
    Language,
    Keyboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountField {
    RealName,
    Username,
    Password,
    Confirm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OobeMsg {
    Key(KeyPress),
    JumpTo(OobeStep),
    Welcome(WelcomeMsg),
    Wifi(WifiMsg),
    Timezone(TimezoneMsg),
    Account(AccountMsg),
    Fingerprint(FingerprintMsg),
    Security(SecurityMsg),

    Back,
    Skip,
    Next,
    FinishDone,
}

#[derive(Debug)]
pub enum OobeEvent {
    Capabilities {
        caps: SystemCapabilities,
        has_fingerprint: bool,
    },
    Network(Box<Network>),
    Time {
        zone: String,
        ntp: bool,
    },
    AccountCreated(Result<String, String>),
    FingerprintUpdate(Enroll),
    FingerprintError(String),
    FinishComplete(Result<OobeFinishResult, String>),
    HandoffDone(Result<(), String>),
}

/// Async side-effects requested by the OOBE state machine.
pub enum OobeTask {
    SetLocale(String),
    SetKeyboard {
        code: String,
        variant: String,
    },
    ScanWifi,
    ConnectWifi {
        ssid: String,
        password: Option<Secret>,
    },
    SetNtp(bool),
    SetTimezone(String),
    CreateHome(CreateHomeRequest),
    StartFingerprint {
        username: String,
        finger: String,
    },
    StopFingerprint,
    FinishOobe(OobeFinishRequest),
    HandoffSession {
        username: String,
        password: Secret,
    },
}

type Commands = Vec<AppCommand<u32, ()>>;
type TaskDispatch = Box<dyn FnMut(OobeTask)>;

struct FinishState {
    finishing: bool,
    handing_off: bool,
    finish_result: Option<OobeFinishResult>,
}

pub struct OobeApp {
    pub(super) mock: bool,
    pub(super) os_name: String,
    pub(super) step: OobeStep,
    pub(super) caps: SystemCapabilities,
    pub(super) has_fingerprint: bool,

    welcome: WelcomeState,
    wifi: WifiState,
    timezone: TimezoneState,
    account: AccountState,
    fingerprint: FingerprintState,
    security: SecurityState,
    finish: FinishState,
    // Shared UI
    pub(super) error: Option<String>,
    outputs: Vec<(u32, String)>,
    next_output: u32,
    pub(super) theme: Theme,
    pub(super) backdrop: Backdrop,
    dispatch: TaskDispatch,
}

impl std::fmt::Debug for OobeApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OobeApp")
            .field("mock", &self.mock)
            .field("step", &self.step)
            .field("has_fingerprint", &self.has_fingerprint)
            .finish_non_exhaustive()
    }
}

fn load_locales(mock: bool) -> Vec<(String, String)> {
    let mut list = if mock {
        Vec::new()
    } else {
        // OOBE runs as `greeter` with no per-user locale override file; pass
        // an empty path so `Locales::read` only enumerates installed system locales.
        Locales::read(Path::new("")).all
    };
    if list.is_empty() {
        list = CURATED_LOCALES
            .iter()
            .map(|(code, name)| ((*code).to_owned(), (*name).to_owned()))
            .collect();
    }
    list
}

impl OobeApp {
    pub fn new(mock: bool, dispatch: TaskDispatch) -> Self {
        let (theme, backdrop) = setup::load_theme_and_backdrop();
        let locales = load_locales(mock);
        let selected_locale = locales
            .iter()
            .find(|(code, _)| code == "en_US.UTF-8")
            .or_else(|| locales.first())
            .map_or_else(|| "en_US.UTF-8".to_owned(), |(code, _)| code.clone());
        let zones = schedule::zones();
        let selected_tz = if zones.iter().any(|z| z == "UTC") {
            "UTC".to_owned()
        } else {
            zones
                .first()
                .cloned()
                .unwrap_or_else(|| "America/New_York".to_owned())
        };
        let (caps, has_fingerprint, network) = if mock {
            (mock_capabilities(), true, mock_network())
        } else {
            (SystemCapabilities::default(), false, Network::default())
        };
        Self {
            mock,
            os_name: setup::os_name(mock),
            step: OobeStep::Welcome,
            caps,
            has_fingerprint,
            welcome: WelcomeState {
                locales,
                selected_locale,
                selected_layout: Layout::new("us", ""),
                open_picker: None,
                lang_search: TextInputState::new(""),
                kb_search: TextInputState::new(""),
                keyboard_test: TextInputState::new(""),
            },
            wifi: WifiState {
                network,
                selected_ssid: None,
                wifi_password: TextInputState::new(""),
                wifi_connecting: false,
            },
            timezone: TimezoneState {
                auto_ntp: true,
                zones,
                tz_search: TextInputState::new(""),
                selected_tz,
            },
            account: AccountState {
                real_name: TextInputState::new(""),
                username: TextInputState::new(""),
                username_edited: false,
                password: TextInputState::new(""),
                confirm: TextInputState::new(""),
                revealed: false,
                account_focus: AccountField::RealName,
                creating_account: false,
                pending_password: None,
                created_username: None,
                created_password: None,
            },
            fingerprint: FingerprintState {
                selected_finger: 0,
                enroll: Enroll {
                    finger: FINGERS[0].0.to_owned(),
                    passed: 0,
                    stages: 5,
                    status: String::new(),
                    done: false,
                },
                enroll_active: false,
            },
            security: SecurityState {
                enroll_tpm2: false,
                enroll_secure_boot: false,
                luks_passphrase: TextInputState::new(""),
            },
            finish: FinishState {
                finishing: false,
                handing_off: false,
                finish_result: None,
            },
            error: None,
            outputs: Vec::new(),
            next_output: 0,
            theme,
            backdrop,
            dispatch,
        }
    }

    /// Pre-populated sample for headless snapshots (`--snap --surface oobe`).
    pub fn sample() -> Self {
        Self::sample_at(None)
    }

    /// Pre-populated sample at a specific step (`welcome`, `welcome-kb`, `wifi`,
    /// `timezone`, `account`, `fingerprint`, `security`, or `finish`) for
    /// multi-step headless verification.
    pub fn sample_at(step: Option<&str>) -> Self {
        let mut app = Self::new(true, Box::new(|_| {}));
        match step {
            Some("welcome-kb") => {
                app.welcome.open_picker = Some(WelcomePicker::Keyboard);
            }
            Some("wifi") => {
                app.step = OobeStep::Wifi;
                app.wifi.selected_ssid = Some("Home-5G".to_owned());
            }
            Some("timezone") => {
                app.step = OobeStep::Timezone;
                app.timezone.selected_tz = "America/New_York".to_owned();
            }
            Some("account") => {
                app.step = OobeStep::Account;
                app.account.real_name = TextInputState::new("Ada Lovelace");
                app.account.username = TextInputState::new("ada");
                app.account.password = TextInputState::new("mercury-desktop-9");
                app.account.confirm = TextInputState::new("mercury-desktop-9");
            }
            Some("fingerprint") => {
                app.step = OobeStep::Fingerprint;
                app.fingerprint.enroll.passed = 2;
                app.fingerprint.enroll.status = "enroll-stage-passed".to_owned();
                app.fingerprint.enroll_active = true;
            }
            Some("security") => {
                app.step = OobeStep::Security;
                app.security.enroll_tpm2 = true;
            }
            Some("finish") => {
                app.step = OobeStep::Finish;
                app.account.created_username = Some("ada".to_owned());
                app.timezone.selected_tz = "America/New_York".to_owned();
                app.finish.finish_result = Some(OobeFinishResult {
                    marker: "/var/lib/mercury/oobe-complete".to_owned(),
                    tpm2_enrolled_devices: vec!["/dev/nvme0n1p2".to_owned()],
                    secure_boot_enrolled: true,
                });
            }
            _ => {}
        }
        app
    }

    pub fn locale_display(&self, code: &str) -> String {
        self.welcome
            .locales
            .iter()
            .find(|(c, _)| c == code)
            .map_or_else(|| code.to_owned(), |(_, name)| name.clone())
    }

    pub fn layout_display(&self, layout: &Layout) -> String {
        let name = Rules::system().name(layout);
        if name == layout.code
            && let Some(&(_, fallback)) = FALLBACK_LAYOUTS.iter().find(|(c, _)| *c == layout.code)
        {
            return fallback.to_owned();
        }
        name
    }

    /// Up to `limit` locale candidates ordered sensibly when query is empty,
    /// or matching the search string across all installed UTF-8 locales.
    pub fn matching_locales(&self, limit: usize) -> Vec<(String, String)> {
        let q = self.welcome.lang_search.value.trim().to_ascii_lowercase();
        if q.is_empty() {
            let mut out = Vec::new();
            let mut push_code = |target: &str| {
                if out.len() < limit
                    && !out.iter().any(|(c, _): &(String, String)| c == target)
                    && let Some(entry) = self.welcome.locales.iter().find(|(c, _)| c == target)
                {
                    out.push(entry.clone());
                }
            };
            push_code(&self.welcome.selected_locale.clone());
            for &(code, _) in CURATED_LOCALES {
                push_code(code);
            }
            for entry in &self.welcome.locales {
                if out.len() >= limit {
                    break;
                }
                if !out.iter().any(|(c, _)| c == &entry.0) && entry.0 != "C.UTF-8" {
                    out.push(entry.clone());
                }
            }
            return out;
        }
        self.welcome
            .locales
            .iter()
            .filter(|(code, name)| {
                code.to_ascii_lowercase().contains(&q) || name.to_ascii_lowercase().contains(&q)
            })
            .take(limit)
            .cloned()
            .collect()
    }

    /// Up to `limit` XKB layout/variant candidates ordered sensibly when query
    /// is empty, or matching all entries from `Rules::system().find(query)`.
    pub fn matching_layouts(&self, limit: usize) -> Vec<(Layout, String)> {
        let rules = Rules::system();
        let q = self.welcome.kb_search.value.trim();
        let mut system_hits: Vec<(Layout, String)> = rules
            .find(q)
            .map(|(l, n)| (l.clone(), n.to_owned()))
            .collect();
        if system_hits.is_empty() && q.is_empty() {
            system_hits = FALLBACK_LAYOUTS
                .iter()
                .map(|(code, name)| (Layout::new(code, ""), (*name).to_owned()))
                .collect();
        }
        if q.is_empty() {
            let mut out = Vec::new();
            let mut push_match = |target: &Layout| {
                if out.len() < limit
                    && !out.iter().any(|(l, _): &(Layout, String)| l == target)
                    && let Some(entry) = system_hits.iter().find(|(l, _)| l == target)
                {
                    out.push(entry.clone());
                }
            };
            push_match(&self.welcome.selected_layout.clone());
            for &code in PREFERRED_KB_CODES {
                push_match(&Layout::new(code, ""));
            }
            for entry in system_hits {
                if out.len() >= limit {
                    break;
                }
                if entry.0.variant.is_empty() && !out.iter().any(|(l, _)| l == &entry.0) {
                    out.push(entry);
                }
            }
            return out;
        }
        system_hits.into_iter().take(limit).collect()
    }

    pub fn is_online(&self) -> bool {
        self.wifi.network.wired_connected
            || self
                .wifi
                .network
                .access_points
                .iter()
                .any(|ap| ap.state == LinkState::Connected)
    }

    pub fn has_security_step(&self) -> bool {
        (self.caps.has_luks_root && self.caps.has_tpm2)
            || (self.caps.is_uefi && !self.caps.secure_boot_enabled)
    }

    /// Ordered active steps for the left rail (Wi-Fi stays visible so it shows
    /// checked when already online).
    pub fn active_steps(&self) -> Vec<OobeStep> {
        let mut steps = vec![
            OobeStep::Welcome,
            OobeStep::Wifi,
            OobeStep::Timezone,
            OobeStep::Account,
        ];
        if self.has_fingerprint {
            steps.push(OobeStep::Fingerprint);
        }
        if self.has_security_step() {
            steps.push(OobeStep::Security);
        }
        steps.push(OobeStep::Finish);
        steps
    }

    pub fn step_position(&self) -> (usize, usize) {
        let steps = self.active_steps();
        let idx = steps.iter().position(|&s| s == self.step).unwrap_or(0);
        (idx, steps.len())
    }

    pub fn account_issue(&self) -> Option<&'static str> {
        if self.account.created_username.is_some() {
            return None;
        }
        let user = self.account.username.value.trim();
        if !is_valid_username(user) {
            return Some(
                "Username must start with a lowercase letter and use only a-z, 0-9, _ or -.",
            );
        }
        if self.account.password.value.len() < MIN_PASSWORD_LEN {
            return Some("Password must be at least 4 characters.");
        }
        if self.account.password.value.contains(['\n', '\r', '\0']) {
            return Some("Password cannot contain newlines.");
        }
        if self.account.password.value != self.account.confirm.value {
            return Some("Passwords do not match.");
        }
        None
    }

    pub fn can_advance(&self) -> bool {
        match self.step {
            OobeStep::Welcome | OobeStep::Wifi | OobeStep::Timezone => true,
            OobeStep::Account => !self.account.creating_account && self.account_issue().is_none(),
            OobeStep::Fingerprint => {
                self.fingerprint.enroll.done && self.fingerprint.enroll.status == "enroll-completed"
            }
            OobeStep::Security => {
                !self.security.enroll_tpm2 || !self.security.luks_passphrase.value.is_empty()
            }
            OobeStep::Finish => {
                !self.finish.finishing
                    && !self.finish.handing_off
                    && self.finish.finish_result.is_some()
            }
        }
    }

    fn focus_cmd(&self) -> Commands {
        let target = match self.step {
            OobeStep::Welcome => match self.welcome.open_picker {
                Some(WelcomePicker::Language) => Some(NodeKey::named("oobe-lang-search")),
                Some(WelcomePicker::Keyboard) => Some(NodeKey::named("oobe-kb-search")),
                None => Some(NodeKey::named("oobe-kb-test")),
            },
            OobeStep::Wifi if self.wifi.selected_ssid.is_some() => {
                Some(NodeKey::named("oobe-wifi-pass"))
            }
            OobeStep::Timezone => Some(NodeKey::named("oobe-tz-search")),
            OobeStep::Account => Some(match self.account.account_focus {
                AccountField::RealName => NodeKey::named("oobe-real-name"),
                AccountField::Username => NodeKey::named("oobe-username"),
                AccountField::Password => NodeKey::named("oobe-password"),
                AccountField::Confirm => NodeKey::named("oobe-confirm"),
            }),
            OobeStep::Security if self.security.enroll_tpm2 => {
                Some(NodeKey::named("oobe-luks-pass"))
            }
            _ => None,
        };
        match (self.outputs.first(), target) {
            (Some(&(id, _)), Some(key)) => vec![AppCommand::Focus(id, key)],
            _ => Vec::new(),
        }
    }

    fn enter_step(&mut self, next: OobeStep) {
        if self.step == OobeStep::Fingerprint
            && next != OobeStep::Fingerprint
            && self.fingerprint.enroll_active
        {
            self.fingerprint.enroll_active = false;
            (self.dispatch)(OobeTask::StopFingerprint);
        }
        self.step = next;
        self.error = None;
        match next {
            OobeStep::Wifi => {
                (self.dispatch)(OobeTask::ScanWifi);
            }
            OobeStep::Fingerprint => {
                self.start_fingerprint();
            }
            OobeStep::Finish => {
                self.start_finish();
            }
            _ => {}
        }
    }

    fn start_fingerprint(&mut self) {
        let finger = FINGERS[self.fingerprint.selected_finger.min(FINGERS.len() - 1)].0;
        self.fingerprint.enroll = Enroll {
            finger: finger.to_owned(),
            passed: 0,
            stages: 5,
            status: String::new(),
            done: false,
        };
        self.fingerprint.enroll_active = true;
        if !self.mock
            && let Some(user) = self.account.created_username.clone()
        {
            (self.dispatch)(OobeTask::StartFingerprint {
                username: user,
                finger: finger.to_owned(),
            });
        }
    }

    fn start_finish(&mut self) {
        self.finish.finishing = true;
        self.finish.finish_result = None;
        self.error = None;
        let req = OobeFinishRequest {
            enroll_tpm2: self.security.enroll_tpm2,
            tpm2_pcrs: self.security.enroll_tpm2.then(|| "7".to_owned()),
            luks_passphrase: if self.security.enroll_tpm2 {
                Some(Secret::new(self.security.luks_passphrase.value.clone()))
            } else {
                None
            },
            enroll_secure_boot: self.security.enroll_secure_boot,
        };
        (self.dispatch)(OobeTask::FinishOobe(req));
    }

    fn step_after(&self, current: OobeStep) -> OobeStep {
        match current {
            OobeStep::Welcome => {
                if self.is_online() {
                    OobeStep::Timezone
                } else {
                    OobeStep::Wifi
                }
            }
            OobeStep::Wifi => OobeStep::Timezone,
            OobeStep::Timezone => OobeStep::Account,
            OobeStep::Account => {
                if self.has_fingerprint {
                    OobeStep::Fingerprint
                } else if self.has_security_step() {
                    OobeStep::Security
                } else {
                    OobeStep::Finish
                }
            }
            OobeStep::Fingerprint => {
                if self.has_security_step() {
                    OobeStep::Security
                } else {
                    OobeStep::Finish
                }
            }
            OobeStep::Security | OobeStep::Finish => OobeStep::Finish,
        }
    }

    fn step_before(&self, current: OobeStep) -> Option<OobeStep> {
        match current {
            OobeStep::Welcome => None,
            OobeStep::Wifi => Some(OobeStep::Welcome),
            OobeStep::Timezone => {
                if self.is_online() {
                    Some(OobeStep::Welcome)
                } else {
                    Some(OobeStep::Wifi)
                }
            }
            OobeStep::Account => Some(OobeStep::Timezone),
            OobeStep::Fingerprint => Some(OobeStep::Account),
            OobeStep::Security => {
                if self.has_fingerprint {
                    Some(OobeStep::Fingerprint)
                } else {
                    Some(OobeStep::Account)
                }
            }
            OobeStep::Finish
                if !self.finish.finishing
                    && !self.finish.handing_off
                    && self.finish.finish_result.is_none() =>
            {
                if self.has_security_step() {
                    Some(OobeStep::Security)
                } else if self.has_fingerprint {
                    Some(OobeStep::Fingerprint)
                } else {
                    Some(OobeStep::Account)
                }
            }
            OobeStep::Finish => None,
        }
    }

    fn advance(&mut self) {
        match self.step {
            OobeStep::Account if self.account.created_username.is_none() => {
                if let Some(issue) = self.account_issue() {
                    self.error = Some(issue.to_owned());
                    return;
                }
                self.account.creating_account = true;
                self.error = None;
                let user = self.account.username.value.trim().to_owned();
                let real = if self.account.real_name.value.trim().is_empty() {
                    user.clone()
                } else {
                    self.account.real_name.value.trim().to_owned()
                };
                let secret = Secret::new(self.account.password.value.clone());
                self.account.pending_password = Some(secret.clone());
                let req = CreateHomeRequest::new(user, real, secret);
                (self.dispatch)(OobeTask::CreateHome(req));
            }
            other => {
                let next = self.step_after(other);
                if next != other {
                    self.enter_step(next);
                }
            }
        }
    }

    fn finish_and_handoff(&mut self) -> Commands {
        if !self.mock
            && std::env::var_os("GREETD_SOCK").is_some()
            && let (Some(username), Some(password)) = (
                self.account.created_username.clone(),
                self.account.created_password.take(),
            )
        {
            self.finish.handing_off = true;
            self.error = None;
            (self.dispatch)(OobeTask::HandoffSession { username, password });
            return vec![AppCommand::RedrawAll];
        }
        vec![AppCommand::Quit]
    }

    pub fn handle_event(&mut self, event: OobeEvent, _now: Instant) -> Commands {
        match event {
            OobeEvent::Capabilities {
                caps,
                has_fingerprint,
            } => {
                self.caps = caps;
                self.has_fingerprint = has_fingerprint;
            }
            OobeEvent::Network(net) => {
                if self.wifi.wifi_connecting
                    && let Some(ssid) = &self.wifi.selected_ssid
                {
                    let connected = net
                        .access_points
                        .iter()
                        .any(|ap| ap.ssid == *ssid && ap.state == LinkState::Connected);
                    let failed = net.failed_ssid.as_deref() == Some(ssid.as_str());
                    if connected {
                        self.wifi.wifi_connecting = false;
                        self.wifi.selected_ssid = None;
                        self.wifi.wifi_password = TextInputState::new("");
                    } else if failed {
                        self.wifi.wifi_connecting = false;
                        self.error =
                            Some(format!("Could not connect to {ssid}. Check the password."));
                    }
                }
                self.wifi.network = *net;
            }
            OobeEvent::Time { zone, ntp } => {
                if !zone.is_empty() {
                    self.timezone.selected_tz = zone;
                }
                self.timezone.auto_ntp = ntp;
            }
            OobeEvent::AccountCreated(Ok(user)) => {
                self.account.creating_account = false;
                self.account.created_username = Some(user);
                if let Some(secret) = self.account.pending_password.take() {
                    self.account.created_password = Some(secret);
                }
                let next = self.step_after(OobeStep::Account);
                self.enter_step(next);
                let mut cmds = self.focus_cmd();
                cmds.push(AppCommand::RedrawAll);
                return cmds;
            }
            OobeEvent::AccountCreated(Err(err)) => {
                self.account.creating_account = false;
                self.account.pending_password = None;
                self.error = Some(err);
            }
            OobeEvent::FingerprintUpdate(enroll) => {
                if enroll.done {
                    self.fingerprint.enroll_active = false;
                }
                self.fingerprint.enroll = enroll;
            }
            OobeEvent::FingerprintError(err) => {
                self.fingerprint.enroll_active = false;
                self.error = Some(err);
            }
            OobeEvent::FinishComplete(Ok(res)) => {
                self.finish.finishing = false;
                self.finish.finish_result = Some(res);
            }
            OobeEvent::FinishComplete(Err(err)) => {
                self.finish.finishing = false;
                self.error = Some(err);
            }
            OobeEvent::HandoffDone(outcome) => {
                self.finish.handing_off = false;
                if let Err(err) = outcome {
                    tracing::warn!(%err, "OOBE automatic greetd handoff failed; falling back to login screen");
                }
                return vec![AppCommand::Quit];
            }
        }
        vec![AppCommand::RedrawAll]
    }
}

impl ShellApp for OobeApp {
    type SurfaceId = u32;
    type Message = OobeMsg;
    type Timer = ();

    fn surfaces(&self) -> Vec<(u32, SurfaceSpec)> {
        setup::surface_specs(NAMESPACE, &self.outputs)
    }

    fn view(&self, _id: u32, ctx: &mut ViewContext<'_>) -> Element<OobeMsg> {
        view::screen(self, ctx)
    }

    fn update(&mut self, _id: u32, msg: OobeMsg, _now: Instant) -> Commands {
        let mut refocus = false;
        match msg {
            OobeMsg::Key(press) => {
                if press.key == Key::Escape {
                    if self.welcome.open_picker.is_some() {
                        self.welcome.open_picker = None;
                        refocus = true;
                    } else if let Some(prev) = self.step_before(self.step) {
                        self.enter_step(prev);
                        refocus = true;
                    }
                } else if press.key == Key::Enter {
                    if self.step == OobeStep::Finish && self.finish.finish_result.is_some() {
                        return self.finish_and_handoff();
                    } else if self.welcome.open_picker.is_none()
                        && self.can_advance()
                        && self.step != OobeStep::Account
                    {
                        self.advance();
                        refocus = true;
                    }
                }
            }
            OobeMsg::JumpTo(target) => {
                if !self.account.creating_account
                    && !self.finish.finishing
                    && !self.finish.handing_off
                    && self.finish.finish_result.is_none()
                    && target != self.step
                {
                    self.enter_step(target);
                    refocus = true;
                }
            }
            OobeMsg::Welcome(msg) => refocus = self.update_welcome(msg),
            OobeMsg::Wifi(msg) => refocus = self.update_wifi(msg),
            OobeMsg::Timezone(msg) => refocus = self.update_timezone(msg),
            OobeMsg::Account(msg) => refocus = self.update_account(msg),
            OobeMsg::Fingerprint(msg) => refocus = self.update_fingerprint(msg),
            OobeMsg::Security(msg) => refocus = self.update_security(msg),
            OobeMsg::Back => {
                if let Some(prev) = self.step_before(self.step) {
                    self.enter_step(prev);
                    refocus = true;
                }
            }
            OobeMsg::Skip => {
                let next = self.step_after(self.step);
                if next != self.step {
                    self.enter_step(next);
                    refocus = true;
                }
            }
            OobeMsg::Next => {
                if self.can_advance() {
                    self.advance();
                    refocus = true;
                }
            }
            OobeMsg::FinishDone => {
                return self.finish_and_handoff();
            }
        }
        let mut cmds = if refocus {
            self.focus_cmd()
        } else {
            Vec::new()
        };
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn is_animating(&self, _id: u32, _now: Instant) -> bool {
        self.account.creating_account
            || self.finish.finishing
            || self.finish.handing_off
            || self.wifi.wifi_connecting
            || self.fingerprint.enroll_active
    }

    fn on_outputs_changed(&mut self, outputs: &[OutputInfo], _now: Instant) -> Commands {
        self.outputs
            .retain(|(_, name)| outputs.iter().any(|o| o.name == *name));
        for output in outputs {
            if self.outputs.iter().all(|(_, name)| *name != output.name) {
                self.outputs.push((self.next_output, output.name.clone()));
                self.next_output += 1;
            }
        }
        let mut cmds = self.focus_cmd();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn sync_images(&mut self, images: &mut ImageStore) {
        self.backdrop.sync(images);
    }
}

/// Derive a safe POSIX username slug from a full name.
pub fn slugify_username(full_name: &str) -> String {
    let mut slug = String::new();
    for ch in full_name.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || (lower.is_ascii_digit() && !slug.is_empty()) {
            slug.push(lower);
        } else if matches!(ch, ' ' | '-' | '_') && !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 24 {
            break;
        }
    }
    slug.trim_end_matches('-').to_owned()
}

pub fn is_valid_username(name: &str) -> bool {
    if name.is_empty() || name.len() > 32 {
        return false;
    }
    if matches!(name, "root" | "greeter" | "nobody" | "daemon" | "bin") {
        return false;
    }
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_lowercase() || first == b'_')
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Launch the fullscreen first-boot app.
pub fn run(options: &OobeOptions) -> Result<(), OobeError> {
    let (tx, rx) = event_channel::<OobeEvent>();
    let dispatch = if options.mock {
        spawn_mock_backend(tx)
    } else {
        let svc_tx = tx.clone();
        let services = triton_services::spawn(Config::setup_only(), move |event| {
            if let Event::Update(update) = event {
                match update {
                    Update::Network(net) => {
                        let _ = svc_tx.send(OobeEvent::Network(net));
                    }
                    Update::Time(Some(time)) => {
                        let _ = svc_tx.send(OobeEvent::Time {
                            zone: time.zone,
                            ntp: time.ntp,
                        });
                    }
                    _ => {}
                }
            }
        });
        spawn_real_backend(tx, services.ok())
    };
    let app = OobeApp::new(options.mock, dispatch);
    run_with_events(app, rx, OobeApp::handle_event)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugifies_and_validates_usernames() {
        assert_eq!(slugify_username("Ada Lovelace"), "ada-lovelace");
        assert_eq!(slugify_username("  Sid 42  "), "sid-42");
        assert_eq!(slugify_username("123 Bob"), "bob");
        assert!(is_valid_username("sid"));
        assert!(is_valid_username("ada_lovelace-1"));
        assert!(!is_valid_username(""));
        assert!(!is_valid_username("Root"));
        assert!(!is_valid_username("root"));
        assert!(!is_valid_username("greeter"));
        assert!(!is_valid_username("1user"));
    }

    #[test]
    fn skips_wifi_step_when_already_online() {
        let mut app = OobeApp::sample();
        assert_eq!(app.step_after(OobeStep::Welcome), OobeStep::Wifi);

        app.wifi.network.wired_connected = true;
        assert!(app.is_online());
        assert_eq!(app.step_after(OobeStep::Welcome), OobeStep::Timezone);
    }

    #[test]
    fn omits_conditional_fingerprint_and_security_steps_when_absent() {
        let mut app = OobeApp::sample();
        app.has_fingerprint = false;
        app.caps = SystemCapabilities {
            has_tpm2: false,
            has_luks_root: false,
            is_uefi: true,
            secure_boot_enabled: true,
        };
        assert!(!app.has_security_step());
        assert_eq!(app.step_after(OobeStep::Account), OobeStep::Finish);
    }

    #[test]
    fn locks_back_navigation_once_oobe_finish_succeeds() {
        let mut app = OobeApp::sample_at(Some("finish"));
        assert!(app.finish.finish_result.is_some());
        assert_eq!(app.step_before(OobeStep::Finish), None);

        app.finish.finish_result = None;
        assert_eq!(app.step_before(OobeStep::Finish), Some(OobeStep::Security));
    }
}
mod backend;
use backend::*;

mod welcome;
pub use welcome::WelcomeMsg;
use welcome::WelcomeState;

mod wifi;
pub use wifi::WifiMsg;
use wifi::WifiState;

mod timezone;
pub use timezone::TimezoneMsg;
use timezone::TimezoneState;

mod account;
pub use account::AccountMsg;
use account::AccountState;

mod fingerprint;
pub use fingerprint::FingerprintMsg;
use fingerprint::FingerprintState;

mod security;
pub use security::SecurityMsg;
use security::SecurityState;
