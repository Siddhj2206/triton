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
    ToggleWelcomePicker(WelcomePicker),
    LangSearchKey(KeyPress),
    KbSearchKey(KeyPress),
    SelectLocale(String),
    SelectLayout { code: String, variant: String },
    KeyboardTestKey(KeyPress),
    SelectWifi(String),
    WifiPassKey(KeyPress),
    ConnectWifi,
    ScanWifi,
    ToggleNtp,
    TzSearchKey(KeyPress),
    SelectTimezone(String),
    RealNameKey(KeyPress),
    UsernameKey(KeyPress),
    PasswordKey(KeyPress),
    ConfirmKey(KeyPress),
    ToggleReveal,
    SelectFinger(usize),
    SimulateFingerTouch,
    RetryFingerprint,
    ToggleTpm2,
    ToggleSecureBoot,
    LuksPassKey(KeyPress),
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

pub struct OobeApp {
    pub(super) mock: bool,
    pub(super) os_name: String,
    pub(super) step: OobeStep,
    pub(super) caps: SystemCapabilities,
    pub(super) has_fingerprint: bool,

    // Welcome (Language & Keyboard)
    pub(super) locales: Vec<(String, String)>,
    pub(super) selected_locale: String,
    pub(super) selected_layout: Layout,
    pub(super) open_picker: Option<WelcomePicker>,
    pub(super) lang_search: TextInputState,
    pub(super) kb_search: TextInputState,
    pub(super) keyboard_test: TextInputState,

    // Wi-Fi
    pub(super) network: Network,
    pub(super) selected_ssid: Option<String>,
    pub(super) wifi_password: TextInputState,
    pub(super) wifi_connecting: bool,

    // Timezone
    pub(super) auto_ntp: bool,
    pub(super) zones: Vec<String>,
    pub(super) tz_search: TextInputState,
    pub(super) selected_tz: String,

    // Account
    pub(super) real_name: TextInputState,
    pub(super) username: TextInputState,
    pub(super) username_edited: bool,
    pub(super) password: TextInputState,
    pub(super) confirm: TextInputState,
    pub(super) revealed: bool,
    pub(super) account_focus: AccountField,
    pub(super) creating_account: bool,
    pending_password: Option<Secret>,
    pub(super) created_username: Option<String>,
    created_password: Option<Secret>,

    // Fingerprint
    pub(super) selected_finger: usize,
    pub(super) enroll: Enroll,
    pub(super) enroll_active: bool,

    // Security
    pub(super) enroll_tpm2: bool,
    pub(super) enroll_secure_boot: bool,
    pub(super) luks_passphrase: TextInputState,

    // Finish
    pub(super) finishing: bool,
    pub(super) handing_off: bool,
    pub(super) finish_result: Option<OobeFinishResult>,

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

pub(super) fn lang_search_key() -> NodeKey {
    NodeKey::named("oobe-lang-search")
}
pub(super) fn kb_search_key() -> NodeKey {
    NodeKey::named("oobe-kb-search")
}
pub(super) fn keyboard_test_key() -> NodeKey {
    NodeKey::named("oobe-kb-test")
}
pub(super) fn wifi_pass_key() -> NodeKey {
    NodeKey::named("oobe-wifi-pass")
}
pub(super) fn tz_search_key() -> NodeKey {
    NodeKey::named("oobe-tz-search")
}
pub(super) fn real_name_key() -> NodeKey {
    NodeKey::named("oobe-real-name")
}
pub(super) fn username_key() -> NodeKey {
    NodeKey::named("oobe-username")
}
pub(super) fn password_key() -> NodeKey {
    NodeKey::named("oobe-password")
}
pub(super) fn confirm_key() -> NodeKey {
    NodeKey::named("oobe-confirm")
}
pub(super) fn luks_pass_key() -> NodeKey {
    NodeKey::named("oobe-luks-pass")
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
            locales,
            selected_locale,
            selected_layout: Layout::new("us", ""),
            open_picker: None,
            lang_search: TextInputState::new(""),
            kb_search: TextInputState::new(""),
            keyboard_test: TextInputState::new(""),
            network,
            selected_ssid: None,
            wifi_password: TextInputState::new(""),
            wifi_connecting: false,
            auto_ntp: true,
            zones,
            tz_search: TextInputState::new(""),
            selected_tz,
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
            selected_finger: 0,
            enroll: Enroll {
                finger: FINGERS[0].0.to_owned(),
                passed: 0,
                stages: 5,
                status: String::new(),
                done: false,
            },
            enroll_active: false,
            enroll_tpm2: false,
            enroll_secure_boot: false,
            luks_passphrase: TextInputState::new(""),
            finishing: false,
            handing_off: false,
            finish_result: None,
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
                app.open_picker = Some(WelcomePicker::Keyboard);
            }
            Some("wifi") => {
                app.step = OobeStep::Wifi;
                app.selected_ssid = Some("Home-5G".to_owned());
            }
            Some("timezone") => {
                app.step = OobeStep::Timezone;
                app.selected_tz = "America/New_York".to_owned();
            }
            Some("account") => {
                app.step = OobeStep::Account;
                app.real_name = TextInputState::new("Ada Lovelace");
                app.username = TextInputState::new("ada");
                app.password = TextInputState::new("mercury-desktop-9");
                app.confirm = TextInputState::new("mercury-desktop-9");
            }
            Some("fingerprint") => {
                app.step = OobeStep::Fingerprint;
                app.enroll.passed = 2;
                app.enroll.status = "enroll-stage-passed".to_owned();
                app.enroll_active = true;
            }
            Some("security") => {
                app.step = OobeStep::Security;
                app.enroll_tpm2 = true;
            }
            Some("finish") => {
                app.step = OobeStep::Finish;
                app.created_username = Some("ada".to_owned());
                app.selected_tz = "America/New_York".to_owned();
                app.finish_result = Some(OobeFinishResult {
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
        self.locales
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
        let q = self.lang_search.value.trim().to_ascii_lowercase();
        if q.is_empty() {
            let mut out = Vec::new();
            let mut push_code = |target: &str| {
                if out.len() < limit
                    && !out.iter().any(|(c, _): &(String, String)| c == target)
                    && let Some(entry) = self.locales.iter().find(|(c, _)| c == target)
                {
                    out.push(entry.clone());
                }
            };
            push_code(&self.selected_locale.clone());
            for &(code, _) in CURATED_LOCALES {
                push_code(code);
            }
            for entry in &self.locales {
                if out.len() >= limit {
                    break;
                }
                if !out.iter().any(|(c, _)| c == &entry.0) && entry.0 != "C.UTF-8" {
                    out.push(entry.clone());
                }
            }
            return out;
        }
        self.locales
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
        let q = self.kb_search.value.trim();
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
            push_match(&self.selected_layout.clone());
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
        self.network.wired_connected
            || self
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
        if self.created_username.is_some() {
            return None;
        }
        let user = self.username.value.trim();
        if !is_valid_username(user) {
            return Some(
                "Username must start with a lowercase letter and use only a-z, 0-9, _ or -.",
            );
        }
        if self.password.value.len() < MIN_PASSWORD_LEN {
            return Some("Password must be at least 4 characters.");
        }
        if self.password.value.contains(['\n', '\r', '\0']) {
            return Some("Password cannot contain newlines.");
        }
        if self.password.value != self.confirm.value {
            return Some("Passwords do not match.");
        }
        None
    }

    pub fn can_advance(&self) -> bool {
        match self.step {
            OobeStep::Welcome | OobeStep::Wifi | OobeStep::Timezone => true,
            OobeStep::Account => !self.creating_account && self.account_issue().is_none(),
            OobeStep::Fingerprint => self.enroll.done && self.enroll.status == "enroll-completed",
            OobeStep::Security => !self.enroll_tpm2 || !self.luks_passphrase.value.is_empty(),
            OobeStep::Finish => {
                !self.finishing && !self.handing_off && self.finish_result.is_some()
            }
        }
    }

    fn focus_cmd(&self) -> Commands {
        let target = match self.step {
            OobeStep::Welcome => match self.open_picker {
                Some(WelcomePicker::Language) => Some(lang_search_key()),
                Some(WelcomePicker::Keyboard) => Some(kb_search_key()),
                None => Some(keyboard_test_key()),
            },
            OobeStep::Wifi if self.selected_ssid.is_some() => Some(wifi_pass_key()),
            OobeStep::Timezone => Some(tz_search_key()),
            OobeStep::Account => Some(match self.account_focus {
                AccountField::RealName => real_name_key(),
                AccountField::Username => username_key(),
                AccountField::Password => password_key(),
                AccountField::Confirm => confirm_key(),
            }),
            OobeStep::Security if self.enroll_tpm2 => Some(luks_pass_key()),
            _ => None,
        };
        match (self.outputs.first(), target) {
            (Some(&(id, _)), Some(key)) => vec![AppCommand::Focus(id, key)],
            _ => Vec::new(),
        }
    }

    fn enter_step(&mut self, next: OobeStep) {
        if self.step == OobeStep::Fingerprint && next != OobeStep::Fingerprint && self.enroll_active
        {
            self.enroll_active = false;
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
        let finger = FINGERS[self.selected_finger.min(FINGERS.len() - 1)].0;
        self.enroll = Enroll {
            finger: finger.to_owned(),
            passed: 0,
            stages: 5,
            status: String::new(),
            done: false,
        };
        self.enroll_active = true;
        if !self.mock
            && let Some(user) = self.created_username.clone()
        {
            (self.dispatch)(OobeTask::StartFingerprint {
                username: user,
                finger: finger.to_owned(),
            });
        }
    }

    fn start_finish(&mut self) {
        self.finishing = true;
        self.finish_result = None;
        self.error = None;
        let req = OobeFinishRequest {
            enroll_tpm2: self.enroll_tpm2,
            tpm2_pcrs: self.enroll_tpm2.then(|| "7".to_owned()),
            luks_passphrase: if self.enroll_tpm2 {
                Some(Secret::new(self.luks_passphrase.value.clone()))
            } else {
                None
            },
            enroll_secure_boot: self.enroll_secure_boot,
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
                if !self.finishing && !self.handing_off && self.finish_result.is_none() =>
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
            OobeStep::Account if self.created_username.is_none() => {
                if let Some(issue) = self.account_issue() {
                    self.error = Some(issue.to_owned());
                    return;
                }
                self.creating_account = true;
                self.error = None;
                let user = self.username.value.trim().to_owned();
                let real = if self.real_name.value.trim().is_empty() {
                    user.clone()
                } else {
                    self.real_name.value.trim().to_owned()
                };
                let secret = Secret::new(self.password.value.clone());
                self.pending_password = Some(secret.clone());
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
            && let (Some(username), Some(password)) =
                (self.created_username.clone(), self.created_password.take())
        {
            self.handing_off = true;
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
                if self.wifi_connecting
                    && let Some(ssid) = &self.selected_ssid
                {
                    let connected = net
                        .access_points
                        .iter()
                        .any(|ap| ap.ssid == *ssid && ap.state == LinkState::Connected);
                    let failed = net.failed_ssid.as_deref() == Some(ssid.as_str());
                    if connected {
                        self.wifi_connecting = false;
                        self.selected_ssid = None;
                        self.wifi_password = TextInputState::new("");
                    } else if failed {
                        self.wifi_connecting = false;
                        self.error =
                            Some(format!("Could not connect to {ssid}. Check the password."));
                    }
                }
                self.network = *net;
            }
            OobeEvent::Time { zone, ntp } => {
                if !zone.is_empty() {
                    self.selected_tz = zone;
                }
                self.auto_ntp = ntp;
            }
            OobeEvent::AccountCreated(Ok(user)) => {
                self.creating_account = false;
                self.created_username = Some(user);
                if let Some(secret) = self.pending_password.take() {
                    self.created_password = Some(secret);
                }
                let next = self.step_after(OobeStep::Account);
                self.enter_step(next);
                let mut cmds = self.focus_cmd();
                cmds.push(AppCommand::RedrawAll);
                return cmds;
            }
            OobeEvent::AccountCreated(Err(err)) => {
                self.creating_account = false;
                self.pending_password = None;
                self.error = Some(err);
            }
            OobeEvent::FingerprintUpdate(enroll) => {
                if enroll.done {
                    self.enroll_active = false;
                }
                self.enroll = enroll;
            }
            OobeEvent::FingerprintError(err) => {
                self.enroll_active = false;
                self.error = Some(err);
            }
            OobeEvent::FinishComplete(Ok(res)) => {
                self.finishing = false;
                self.finish_result = Some(res);
            }
            OobeEvent::FinishComplete(Err(err)) => {
                self.finishing = false;
                self.error = Some(err);
            }
            OobeEvent::HandoffDone(outcome) => {
                self.handing_off = false;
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
                    if self.open_picker.is_some() {
                        self.open_picker = None;
                        refocus = true;
                    } else if let Some(prev) = self.step_before(self.step) {
                        self.enter_step(prev);
                        refocus = true;
                    }
                } else if press.key == Key::Enter {
                    if self.step == OobeStep::Finish && self.finish_result.is_some() {
                        return self.finish_and_handoff();
                    } else if self.open_picker.is_none()
                        && self.can_advance()
                        && self.step != OobeStep::Account
                    {
                        self.advance();
                        refocus = true;
                    }
                }
            }
            OobeMsg::JumpTo(target) => {
                if !self.creating_account
                    && !self.finishing
                    && !self.handing_off
                    && self.finish_result.is_none()
                    && target != self.step
                {
                    self.enter_step(target);
                    refocus = true;
                }
            }
            OobeMsg::ToggleWelcomePicker(picker) => {
                if self.open_picker == Some(picker) {
                    self.open_picker = None;
                } else {
                    self.open_picker = Some(picker);
                }
                refocus = true;
            }
            OobeMsg::LangSearchKey(press) => {
                self.lang_search.apply_key(&press.to_event());
            }
            OobeMsg::KbSearchKey(press) => {
                self.kb_search.apply_key(&press.to_event());
            }
            OobeMsg::SelectLocale(code) => {
                self.selected_locale = code.clone();
                self.open_picker = None;
                self.lang_search = TextInputState::new("");
                (self.dispatch)(OobeTask::SetLocale(code));
                refocus = true;
            }
            OobeMsg::SelectLayout { code, variant } => {
                self.selected_layout = Layout::new(&code, &variant);
                self.open_picker = None;
                self.kb_search = TextInputState::new("");
                (self.dispatch)(OobeTask::SetKeyboard { code, variant });
                refocus = true;
            }
            OobeMsg::KeyboardTestKey(press) => {
                self.keyboard_test.apply_key(&press.to_event());
            }
            OobeMsg::SelectWifi(ssid) => {
                self.error = None;
                let ap = self
                    .network
                    .access_points
                    .iter()
                    .find(|ap| ap.ssid == ssid)
                    .cloned();
                if let Some(ap) = ap {
                    if !ap.secure || ap.saved {
                        self.selected_ssid = Some(ssid.clone());
                        self.wifi_connecting = true;
                        (self.dispatch)(OobeTask::ConnectWifi {
                            ssid,
                            password: None,
                        });
                    } else {
                        self.selected_ssid = Some(ssid);
                        self.wifi_password = TextInputState::new("");
                        refocus = true;
                    }
                }
            }
            OobeMsg::WifiPassKey(press) => {
                if press.key == Key::Enter {
                    if let Some(ssid) = self.selected_ssid.clone()
                        && !self.wifi_password.value.is_empty()
                    {
                        self.wifi_connecting = true;
                        self.error = None;
                        (self.dispatch)(OobeTask::ConnectWifi {
                            ssid,
                            password: Some(Secret::new(self.wifi_password.value.clone())),
                        });
                    }
                } else {
                    self.wifi_password.apply_key(&press.to_event());
                }
            }
            OobeMsg::ConnectWifi => {
                if let Some(ssid) = self.selected_ssid.clone() {
                    self.wifi_connecting = true;
                    self.error = None;
                    let password = (!self.wifi_password.value.is_empty())
                        .then(|| Secret::new(self.wifi_password.value.clone()));
                    (self.dispatch)(OobeTask::ConnectWifi { ssid, password });
                }
            }
            OobeMsg::ScanWifi => {
                (self.dispatch)(OobeTask::ScanWifi);
            }
            OobeMsg::ToggleNtp => {
                self.auto_ntp = !self.auto_ntp;
                (self.dispatch)(OobeTask::SetNtp(self.auto_ntp));
            }
            OobeMsg::TzSearchKey(press) => {
                self.tz_search.apply_key(&press.to_event());
            }
            OobeMsg::SelectTimezone(zone) => {
                self.selected_tz = zone.clone();
                (self.dispatch)(OobeTask::SetTimezone(zone));
            }
            OobeMsg::RealNameKey(press) => {
                if press.key == Key::Tab || press.key == Key::Enter {
                    self.account_focus = AccountField::Username;
                    refocus = true;
                } else {
                    self.real_name.apply_key(&press.to_event());
                    if !self.username_edited {
                        self.username =
                            TextInputState::new(slugify_username(&self.real_name.value));
                    }
                    self.error = None;
                }
            }
            OobeMsg::UsernameKey(press) => {
                if press.key == Key::Tab || press.key == Key::Enter {
                    self.account_focus = AccountField::Password;
                    refocus = true;
                } else {
                    self.username_edited = true;
                    self.username.apply_key(&press.to_event());
                    self.error = None;
                }
            }
            OobeMsg::PasswordKey(press) => {
                if press.key == Key::Tab || press.key == Key::Enter {
                    self.account_focus = AccountField::Confirm;
                    refocus = true;
                } else {
                    self.password.apply_key(&press.to_event());
                    self.error = None;
                }
            }
            OobeMsg::ConfirmKey(press) => {
                if press.key == Key::Tab {
                    self.account_focus = AccountField::RealName;
                    refocus = true;
                } else if press.key == Key::Enter {
                    if self.can_advance() {
                        self.advance();
                        refocus = true;
                    }
                } else {
                    self.confirm.apply_key(&press.to_event());
                    self.error = None;
                }
            }
            OobeMsg::ToggleReveal => {
                self.revealed = !self.revealed;
            }
            OobeMsg::SelectFinger(idx) => {
                if idx < FINGERS.len() && self.selected_finger != idx {
                    self.selected_finger = idx;
                    self.error = None;
                    if !self.mock && self.enroll_active {
                        (self.dispatch)(OobeTask::StopFingerprint);
                    }
                    self.start_fingerprint();
                }
            }
            OobeMsg::SimulateFingerTouch => {
                if self.mock && !self.enroll.done {
                    let next = (self.enroll.passed + 1).min(self.enroll.stages);
                    self.enroll.passed = next;
                    if next >= self.enroll.stages {
                        self.enroll.status = "enroll-completed".to_owned();
                        self.enroll.done = true;
                        self.enroll_active = false;
                    } else {
                        self.enroll.status = "enroll-stage-passed".to_owned();
                    }
                }
            }
            OobeMsg::RetryFingerprint => {
                self.error = None;
                self.start_fingerprint();
            }
            OobeMsg::ToggleTpm2 => {
                self.enroll_tpm2 = !self.enroll_tpm2;
                self.error = None;
                if self.enroll_tpm2 {
                    refocus = true;
                }
            }
            OobeMsg::ToggleSecureBoot => {
                self.enroll_secure_boot = !self.enroll_secure_boot;
                self.error = None;
            }
            OobeMsg::LuksPassKey(press) => {
                if press.key == Key::Enter && self.can_advance() {
                    self.advance();
                    refocus = true;
                } else {
                    self.luks_passphrase.apply_key(&press.to_event());
                    self.error = None;
                }
            }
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
        self.creating_account
            || self.finishing
            || self.handing_off
            || self.wifi_connecting
            || self.enroll_active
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

fn mock_network() -> Network {
    Network {
        available: true,
        wifi_present: true,
        wifi_enabled: true,
        scanning: false,
        wired_connected: false,
        access_points: vec![
            AccessPoint {
                ssid: "Home-5G".to_owned(),
                strength: 86,
                secure: true,
                saved: false,
                enterprise: false,
                state: LinkState::Idle,
                autoconnect: false,
            },
            AccessPoint {
                ssid: "Mercury-Studio".to_owned(),
                strength: 64,
                secure: true,
                saved: true,
                enterprise: false,
                state: LinkState::Idle,
                autoconnect: true,
            },
            AccessPoint {
                ssid: "CoffeeShop-Open".to_owned(),
                strength: 42,
                secure: false,
                saved: false,
                enterprise: false,
                state: LinkState::Idle,
                autoconnect: false,
            },
        ],
        ..Network::default()
    }
}

fn greetd_handoff(sock: &Path, username: &str, password: &Secret) -> Result<(), String> {
    let env = [
        "XDG_SESSION_TYPE=wayland".to_owned(),
        "XDG_SESSION_DESKTOP=niri".to_owned(),
    ];
    let cmd = vec![
        "systemd-cat".to_owned(),
        "-t".to_owned(),
        "triton-session".to_owned(),
        "/usr/bin/niri-session".to_owned(),
    ];
    Greetd::connect(sock)
        .map_err(|err| err.to_string())?
        .login(username, password, &cmd, &env, &mut |_| {})
        .map_err(|err| err.to_string())
}

fn spawn_real_backend(tx: EventSender<OobeEvent>, services: Option<ServiceHandle>) -> TaskDispatch {
    // Probe system capabilities + fingerprint reader in background.
    let probe_tx = tx.clone();
    thread::spawn(move || {
        let caps = mercury::probe_capabilities_blocking();
        let has_fingerprint = fprintd::has_reader_blocking();
        let _ = probe_tx.send(OobeEvent::Capabilities {
            caps,
            has_fingerprint,
        });
    });

    // Dedicated worker thread for D-Bus / helper calls so fingerprint
    // enrollment can be cancelled cleanly if the user clicks Skip or Back.
    let (task_tx, task_rx) = std_mpsc::channel::<OobeTask>();
    let worker_tx = tx;
    thread::spawn(move || {
        let mut fprint_handle: Option<fprintd::EnrollHandle> = None;
        for task in task_rx {
            match task {
                OobeTask::SetLocale(code) => {
                    let entries = [format!("LANG={code}")];
                    let _ = localed::set_locale_blocking(&entries, false);
                }
                OobeTask::SetKeyboard { code, variant } => {
                    let _ =
                        localed::set_x11_keyboard_blocking(&code, "", &variant, "", true, false);
                }
                OobeTask::ScanWifi => {
                    if let Some(svc) = &services {
                        svc.send(Command::ScanWifi);
                    }
                }
                OobeTask::ConnectWifi { ssid, password } => {
                    if let Some(svc) = &services {
                        svc.send(Command::ConnectWifi { ssid, password });
                    }
                }
                OobeTask::SetNtp(on) => {
                    if let Some(svc) = &services {
                        svc.send(Command::SetNtp(on));
                    }
                }
                OobeTask::SetTimezone(zone) => {
                    if let Some(svc) = &services {
                        svc.send(Command::SetTimezone(zone));
                    }
                }
                OobeTask::CreateHome(req) => {
                    let user = req.user_name.clone();
                    let outcome = homed::create_home_blocking(&req)
                        .map(|()| user)
                        .map_err(|err| format!("could not create account: {err}"));
                    let _ = worker_tx.send(OobeEvent::AccountCreated(outcome));
                }
                OobeTask::StartFingerprint { username, finger } => {
                    if let Some(prev) = fprint_handle.take() {
                        prev.cancel();
                    }
                    let update_tx = worker_tx.clone();
                    let err_tx = worker_tx.clone();
                    fprint_handle = Some(fprintd::spawn_enroll(
                        username,
                        finger,
                        move |status| {
                            let _ = update_tx.send(OobeEvent::FingerprintUpdate(status));
                        },
                        move |err| {
                            let _ = err_tx.send(OobeEvent::FingerprintError(err));
                        },
                    ));
                }
                OobeTask::StopFingerprint => {
                    if let Some(prev) = fprint_handle.take() {
                        prev.cancel();
                    }
                }
                OobeTask::FinishOobe(req) => {
                    let result = mercury::finish_oobe_blocking(req);
                    let _ = worker_tx.send(OobeEvent::FinishComplete(result));
                }
                OobeTask::HandoffSession { username, password } => {
                    let outcome = std::env::var_os("GREETD_SOCK")
                        .map(PathBuf::from)
                        .ok_or_else(|| "GREETD_SOCK is not set".to_owned())
                        .and_then(|sock| greetd_handoff(&sock, &username, &password));
                    let _ = worker_tx.send(OobeEvent::HandoffDone(outcome));
                }
            }
        }
    });

    Box::new(move |task| {
        let _ = task_tx.send(task);
    })
}

fn spawn_mock_backend(tx: EventSender<OobeEvent>) -> TaskDispatch {
    Box::new(move |task| match task {
        OobeTask::ConnectWifi { ssid, .. } => {
            let mut net = mock_network();
            for ap in &mut net.access_points {
                if ap.ssid == ssid {
                    ap.state = LinkState::Connected;
                    ap.saved = true;
                }
            }
            let _ = tx.send(OobeEvent::Network(Box::new(net)));
        }
        OobeTask::CreateHome(req) => {
            let _ = tx.send(OobeEvent::AccountCreated(Ok(req.user_name)));
        }
        OobeTask::FinishOobe(req) => {
            let _ = tx.send(OobeEvent::FinishComplete(Ok(OobeFinishResult {
                marker: "/var/lib/mercury/oobe-complete".to_owned(),
                tpm2_enrolled_devices: if req.enroll_tpm2 {
                    vec!["/dev/nvme0n1p2".to_owned()]
                } else {
                    Vec::new()
                },
                secure_boot_enrolled: req.enroll_secure_boot,
            })));
        }
        OobeTask::SetLocale(_)
        | OobeTask::SetKeyboard { .. }
        | OobeTask::ScanWifi
        | OobeTask::SetNtp(_)
        | OobeTask::SetTimezone(_)
        | OobeTask::StartFingerprint { .. }
        | OobeTask::StopFingerprint
        | OobeTask::HandoffSession { .. } => {}
    })
}

/// Launch the fullscreen First-Boot OOBE app.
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

        app.network.wired_connected = true;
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
        assert!(app.finish_result.is_some());
        assert_eq!(app.step_before(OobeStep::Finish), None);

        app.finish_result = None;
        assert_eq!(app.step_before(OobeStep::Finish), Some(OobeStep::Security));
    }
}
