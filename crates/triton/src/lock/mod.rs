//! `triton lock`: the lock screen, a process of its own so that nothing the
//! shell does can take it down.
//!
//! It holds the session with `ext-session-lock-v1`: while it runs, and after
//! it if it dies, the compositor shows nothing else. The one way out is a
//! password PAM accepts.

pub(crate) mod auth;
mod view;

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use thiserror::Error;
use tracing::{error, info, warn};
use triton_design::color::Variant;
use triton_engine::{
    AppCommand, Element, EngineError, EventSender, ImageData, ImageStore, Key, NodeKey, OutputInfo,
    SessionLockEvent, ShellApp, SurfaceSpec, Theme, ViewContext, event_channel, run_with_events,
};
use triton_kit::{TextInputAction, TextInputState};
use triton_services::{Command, MediaAction, Secret, SessionAction, SystemState, Update};

pub use auth::{Finger, User, Verdict, finger_wait};

use crate::backdrop::{self, Backdrop};
use crate::clock::Clock;
use crate::keys::KeyPress;
use crate::locker::LOCKED_LINE;
use crate::media::Media;
use crate::niri_ipc;
use crate::pictures;
use crate::prefs::Prefs;
use crate::theme_pipeline::extract_scheme;
use crate::wallpaper_library;

const TIMER_CLOCK: u32 = 1;
/// Look for what is waiting.
const TIMER_NOTES: u32 = 2;
/// Look which keyboard layout is in use.
const TIMER_LAYOUT: u32 = 3;
const LAYOUT_EVERY: Duration = Duration::from_millis(500);
const NOTES_EVERY: Duration = Duration::from_secs(2);
/// The password `--fake-auth` accepts.
const FAKE_PASSWORD: &str = "triton";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockMsg {
    Key(KeyPress),
    Submit,
    Reveal,
    /// Open or close the power menu.
    PowerMenu,
    ClosePower,
    Power(SessionAction),
    Media(String, MediaAction),
}

/// What reaches the lock from other threads.
#[derive(Debug)]
pub enum LockEvent {
    Verdict(Verdict),
    /// What the password check says while it runs.
    Says(String),
    Finger(Finger),
    Wallpaper(Box<(ImageData, Theme)>),
    /// Sound, network, battery and the like, as they change.
    Service(Box<Update>),
}

#[derive(Debug, Error)]
pub enum LockError {
    #[error("cannot tell whose session this is")]
    NoUser,
    #[error("the compositor would not lock the session")]
    Refused,
    #[error(transparent)]
    Engine(#[from] EngineError),
}

type Check = Box<dyn FnMut(Secret)>;
type Watch = Box<dyn FnMut()>;
type PlayerCommand = Box<dyn FnMut(Command)>;
type PowerAction = Box<dyn FnMut(SessionAction)>;
/// The keyboard layouts the compositor holds, and the one in use.
type Layouts = Box<dyn FnMut() -> Option<(Vec<String>, usize)>>;
type Commands = Vec<AppCommand<u32>>;

/// The lock screen's state, one surface of it on every output.
pub struct LockApp {
    user: User,
    /// Outputs by a number that stays theirs.
    outputs: Vec<(u32, String)>,
    next_output: u32,
    input: TextInputState,
    revealed: bool,
    failures: u32,
    /// A password is being checked.
    busy: bool,
    /// How long the password being checked is.
    sent: usize,
    /// The last password was turned down.
    refused_last: bool,
    error: Option<String>,
    says: Option<String>,
    /// Starts a wait for a finger, where there is a reader.
    watch_finger: Option<Watch>,
    /// The compositor holds the lock.
    locked: bool,
    waiting_finger: bool,
    /// What the reader last said.
    finger: Option<String>,
    /// The reader did not know the last finger.
    missed: bool,
    unlocked: bool,
    refused: Arc<AtomicBool>,
    clock: Clock,
    theme: Theme,
    backdrop: Backdrop,
    check: Check,
    announce: Option<Box<dyn FnMut()>>,
    /// Where the shell says what is waiting, and what it last said.
    notes_file: Option<PathBuf>,
    notes: Vec<(String, usize)>,
    system: SystemState,
    /// Which player the status row speaks for.
    players: Media,
    player_command: Option<PlayerCommand>,
    layout_source: Option<Layouts>,
    layouts: Vec<String>,
    layout: usize,
    power_open: bool,
    power: Option<PowerAction>,
}

// The typed password stays out of logs.
impl std::fmt::Debug for LockApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LockApp")
            .field("busy", &self.busy)
            .field("unlocked", &self.unlocked)
            .finish_non_exhaustive()
    }
}

pub(crate) fn field_key() -> NodeKey {
    NodeKey::named("lock-password")
}

impl LockApp {
    /// A lock for `user`. `check` is given each password and must later answer
    /// with [`LockEvent::Verdict`].
    pub fn new(user: User, clock: Clock, check: Check) -> Self {
        Self {
            user,
            outputs: Vec::new(),
            next_output: 0,
            input: TextInputState::default(),
            revealed: false,
            failures: 0,
            busy: false,
            sent: 0,
            refused_last: false,
            error: None,
            says: None,
            watch_finger: None,
            locked: false,
            waiting_finger: false,
            finger: None,
            missed: false,
            unlocked: false,
            refused: Arc::default(),
            clock,
            theme: Theme::dark(),
            backdrop: Backdrop::None,
            check,
            announce: None,
            notes_file: None,
            notes: Vec::new(),
            system: SystemState::default(),
            players: Media::default(),
            player_command: None,
            layout_source: None,
            layouts: Vec::new(),
            layout: 0,
            power_open: false,
            power: None,
        }
    }

    fn next_minute(&self, now: Instant) -> AppCommand<u32> {
        AppCommand::ScheduleTimer {
            tag: TIMER_CLOCK,
            delay: self.clock.delay_until_next_minute(now),
        }
    }

    /// Wait for a finger as well, once the screen is locked. `watch` starts a
    /// wait that must later report [`Finger`] events.
    pub fn watch_finger(&mut self, watch: Box<dyn FnMut()>) {
        self.watch_finger = Some(watch);
    }

    fn wait_for_finger(&mut self) {
        if let Some(watch) = &mut self.watch_finger
            && self.locked
            && !self.waiting_finger
        {
            self.waiting_finger = true;
            watch();
        }
    }

    /// Send what the player buttons ask for to `send`.
    pub fn on_player(&mut self, send: Box<dyn FnMut(Command)>) {
        self.player_command = Some(send);
    }

    /// Call `act` for what is chosen in the power menu.
    pub fn on_power(&mut self, act: Box<dyn FnMut(SessionAction)>) {
        self.power = Some(act);
    }

    /// Ask `source` which keyboard layout is in use.
    pub fn watch_layouts(&mut self, source: Box<dyn FnMut() -> Option<(Vec<String>, usize)>>) {
        self.layout_source = Some(source);
    }

    /// Whether anything changed.
    fn read_layouts(&mut self) -> bool {
        let Some((layouts, layout)) = self.layout_source.as_mut().and_then(|source| source())
        else {
            return false;
        };
        let changed = layouts != self.layouts || layout != self.layout;
        self.layouts = layouts;
        self.layout = layout;
        changed
    }

    /// A reader has asked for a finger and can still be asked again.
    fn has_reader(&self) -> bool {
        self.watch_finger.is_some() && self.finger.is_some()
    }

    pub fn is_power_menu_open(&self) -> bool {
        self.power_open
    }

    /// Show what `file` says is waiting, as it changes.
    pub fn watch_notes(&mut self, file: PathBuf) {
        self.notes_file = Some(file);
    }

    /// Whether anything changed.
    fn read_notes(&mut self) -> bool {
        let Some(file) = &self.notes_file else {
            return false;
        };
        let notes: Vec<(String, usize)> = std::fs::read_to_string(file)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let (count, app) = line.split_once('\t')?;
                Some((app.to_owned(), count.parse().ok()?))
            })
            .collect();
        let changed = notes != self.notes;
        self.notes = notes;
        changed
    }

    /// Call `announce` once the compositor has locked the session.
    pub fn on_locked(&mut self, announce: Box<dyn FnMut()>) {
        self.announce = Some(announce);
    }

    /// For headless snapshots: a made-up user, part of a password typed, over
    /// a drawn picture.
    pub(crate) fn sample(clock: Clock, now: Instant) -> Self {
        let user = User {
            login: "ada".to_owned(),
            name: "Ada Lovelace".to_owned(),
        };
        let mut app = Self::new(user, clock, Box::new(|_| {}));
        app.system = triton_services::fake::state();
        app.players.sync(&app.system.media, now);
        app.notes = vec![("Fractal".to_owned(), 3), ("Geary".to_owned(), 2)];
        "password".clone_into(&mut app.input.value);
        app.input.cursor = app.input.value.len();
        if let Some(image) = pictures::sample(0) {
            app.theme.scheme = extract_scheme(&image, Variant::Dark);
            app.backdrop = Backdrop::Pending(image);
        }
        app
    }

    pub fn is_unlocked(&self) -> bool {
        self.unlocked
    }

    pub fn is_checking(&self) -> bool {
        self.busy
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn handle_event(&mut self, event: LockEvent, now: Instant) -> Commands {
        match event {
            // A verdict nobody asked for opens nothing.
            LockEvent::Verdict(verdict) if self.busy => {
                self.busy = false;
                self.refused_last = verdict == Verdict::Refused;
                match verdict {
                    Verdict::Accepted => self.unlocked = true,
                    Verdict::Refused => {
                        self.failures += 1;
                        self.error = Some("Wrong password".to_owned());
                    }
                    Verdict::Broken => {
                        self.error = Some("Could not check the password".to_owned());
                    }
                }
            }
            LockEvent::Verdict(_) => {}
            LockEvent::Says(words) => {
                if self.busy {
                    self.says = Some(words);
                }
            }
            LockEvent::Finger(Finger::Says(words)) => self.finger = Some(words),
            LockEvent::Finger(Finger::Missed(words)) => {
                if self.waiting_finger {
                    self.missed = true;
                    self.finger = Some(words);
                }
            }
            // As good as the password.
            LockEvent::Finger(Finger::Accepted) => {
                if self.waiting_finger {
                    self.unlocked = true;
                }
            }
            LockEvent::Finger(Finger::Over) => {
                self.waiting_finger = false;
                // A reader that never asked for anything is not there to
                // be asked again.
                if self.finger.is_none() {
                    self.watch_finger = None;
                }
            }
            LockEvent::Wallpaper(loaded) => {
                let (image, theme) = *loaded;
                self.backdrop = Backdrop::Pending(image);
                self.theme = theme;
            }
            LockEvent::Service(update) => {
                if !self.system.apply(*update) {
                    return Vec::new();
                }
                self.players.sync(&self.system.media, now);
            }
        }
        vec![AppCommand::RedrawAll]
    }

    fn submit(&mut self) {
        if self.busy || self.input.value.is_empty() {
            return;
        }
        self.busy = true;
        self.sent = self.input.value.chars().count();
        self.missed = false;
        self.error = None;
        self.says = None;
        self.revealed = false;
        let typed = std::mem::take(&mut self.input);
        (self.check)(Secret::new(typed.value));
    }

    fn key(&mut self, press: &KeyPress) {
        if press.key == Key::Escape {
            if std::mem::take(&mut self.power_open) {
                return;
            }
            // And asks the reader to try again after it has given up.
            self.missed = false;
            self.wait_for_finger();
        }
        let clear = press.key == Key::Escape
            || (press.ctrl && press.utf8.as_deref().is_some_and(is_ctrl_u));
        if clear {
            self.input = TextInputState::default();
            self.error = None;
            return;
        }
        // What is typed while a password is checked is kept for after.
        let before = self.input.value.len();
        if self.input.apply_key(&press.to_event()) == Some(TextInputAction::Submit) {
            self.submit();
        } else if self.input.value.len() != before {
            self.error = None;
            self.missed = false;
            self.power_open = false;
        }
    }

    fn focus_fields(&self) -> Commands {
        self.outputs
            .iter()
            .map(|&(id, _)| AppCommand::Focus(id, field_key()))
            .collect()
    }
}

/// `u` with Ctrl held, as the letter or as the control code it types.
fn is_ctrl_u(typed: &str) -> bool {
    matches!(typed, "u" | "U" | "\u{15}")
}

impl ShellApp for LockApp {
    type SurfaceId = u32;
    type Message = LockMsg;

    fn surfaces(&self) -> Vec<(u32, SurfaceSpec)> {
        // Listing none is what unlocks.
        if self.unlocked || self.refused.load(Ordering::Relaxed) {
            return Vec::new();
        }
        self.outputs
            .iter()
            .map(|(id, name)| (*id, SurfaceSpec::lock("triton-lock", Some(name.clone()))))
            .collect()
    }

    fn view(&self, _id: u32, ctx: &mut ViewContext<'_>) -> Element<LockMsg> {
        view::screen(self, ctx)
    }

    fn update(&mut self, _id: u32, msg: LockMsg, _now: Instant) -> Commands {
        match msg {
            LockMsg::Key(press) => self.key(&press),
            LockMsg::Submit => self.submit(),
            LockMsg::Reveal => self.revealed = !self.revealed,
            LockMsg::PowerMenu => self.power_open = !self.power_open,
            LockMsg::ClosePower => self.power_open = false,
            LockMsg::Power(action) => {
                self.power_open = false;
                match &mut self.power {
                    Some(act) => act(action),
                    None => info!(?action, "not doing that from here"),
                }
            }
            LockMsg::Media(player, action) => {
                if let Some(send) = &mut self.player_command {
                    send(Command::Media(player, action));
                }
            }
        }
        vec![AppCommand::RedrawAll]
    }

    fn is_animating(&self, _id: u32, _now: Instant) -> bool {
        false
    }

    fn on_start(&mut self, now: Instant) -> Commands {
        self.read_notes();
        self.read_layouts();
        let mut cmds = vec![
            self.next_minute(now),
            AppCommand::ScheduleTimer {
                tag: TIMER_NOTES,
                delay: NOTES_EVERY,
            },
        ];
        // With one layout there is nothing to follow.
        if self.layouts.len() > 1 {
            cmds.push(AppCommand::ScheduleTimer {
                tag: TIMER_LAYOUT,
                delay: LAYOUT_EVERY,
            });
        }
        cmds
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
        let mut cmds = self.focus_fields();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn on_session_lock(&mut self, event: SessionLockEvent, _now: Instant) -> Commands {
        match event {
            SessionLockEvent::Locked => {
                info!("the screen is locked");
                self.locked = true;
                self.wait_for_finger();
                if let Some(announce) = &mut self.announce {
                    announce();
                }
                self.focus_fields()
            }
            SessionLockEvent::Unlocked => vec![AppCommand::Quit],
            SessionLockEvent::Denied => {
                if !self.unlocked {
                    error!("the compositor would not lock the session");
                    self.refused.store(true, Ordering::Relaxed);
                }
                vec![AppCommand::Quit]
            }
        }
    }

    fn on_timer(&mut self, tag: u32, now: Instant) -> Commands {
        match tag {
            TIMER_CLOCK => vec![self.next_minute(now), AppCommand::RedrawAll],
            TIMER_NOTES => {
                let mut cmds = vec![AppCommand::ScheduleTimer {
                    tag: TIMER_NOTES,
                    delay: NOTES_EVERY,
                }];
                if self.read_notes() {
                    cmds.push(AppCommand::RedrawAll);
                }
                cmds
            }
            TIMER_LAYOUT => {
                let mut cmds = vec![AppCommand::ScheduleTimer {
                    tag: TIMER_LAYOUT,
                    delay: LAYOUT_EVERY,
                }];
                if self.read_layouts() {
                    cmds.push(AppCommand::RedrawAll);
                }
                cmds
            }
            _ => Vec::new(),
        }
    }

    fn sync_images(&mut self, images: &mut ImageStore) {
        self.backdrop.sync(images);
    }
}

/// Decode the shell's wallpaper and take its colours, off the UI thread: the
/// screen locks at once and the picture follows.
fn load_wallpaper(events: EventSender<LockEvent>) {
    let Some(path) = triton_services::xdg::state_home()
        .and_then(|state| wallpaper_library::load_choice(&state.join("triton/wallpaper")))
    else {
        return;
    };
    let spawned = thread::Builder::new()
        .name("triton-lock-wallpaper".to_owned())
        .spawn(move || {
            if let Some(loaded) = backdrop::decode(&path) {
                let _ = events.send(LockEvent::Wallpaper(Box::new(loaded)));
            }
        });
    if let Err(err) = spawned {
        warn!(%err, "no picture behind the lock");
    }
}

/// What the status row shows, from services that only watch.
fn watch_status(app: &mut LockApp, events: EventSender<LockEvent>) {
    let config = triton_services::Config {
        status_only: true,
        ..triton_services::Config::default()
    };
    let spawned = triton_services::spawn(config, move |event| {
        if let triton_services::Event::Update(update) = event {
            let _ = events.send(LockEvent::Service(Box::new(update)));
        }
    });
    match spawned {
        Ok(services) => app.on_player(Box::new(move |command| services.send(command))),
        Err(err) => warn!(%err, "no status on the lock"),
    }
    if let Some(socket) = std::env::var_os("NIRI_SOCKET").map(PathBuf::from) {
        app.watch_layouts(Box::new(move || niri_ipc::query_layouts(&socket)));
    }
}

/// Sleep, restart or shut down, through logind.
fn act_on_machine(action: SessionAction) {
    let verb = match action {
        SessionAction::Suspend => "suspend",
        SessionAction::Restart => "reboot",
        SessionAction::PowerOff => "poweroff",
        SessionAction::Lock | SessionAction::LogOut => return,
    };
    match std::process::Command::new("systemctl").arg(verb).spawn() {
        Ok(mut child) => {
            thread::spawn(move || child.wait());
        }
        Err(err) => error!(%err, verb, "cannot do that"),
    }
}

/// Lock the session and stay until the password is given. With `fake_auth`
/// PAM is not asked and the password is `triton`; it is for trying the screen
/// out in the nested dev session.
pub fn run(fake_auth: bool) -> Result<(), LockError> {
    let user = User::current().ok_or(LockError::NoUser)?;
    let (events, received) = event_channel::<LockEvent>();
    let (verdicts, login) = (events.clone(), user.login.clone());
    let check: Check = Box::new(move |password| {
        if fake_auth {
            let verdict = if password.expose() == FAKE_PASSWORD {
                Verdict::Accepted
            } else {
                Verdict::Refused
            };
            let _ = verdicts.send(LockEvent::Verdict(verdict));
        } else {
            auth::verify(login.clone(), password, verdicts.clone());
        }
    });
    info!("locking");
    let finger = (!fake_auth)
        .then(auth::finger_service)
        .flatten()
        .zip(std::env::current_exe().ok());
    let reader = events.clone();
    let mut clock = Clock::system();
    clock.twelve_hour = triton_services::xdg::config_home()
        .is_some_and(|dir| Prefs::load(&dir.join("triton/config.kdl")).twelve_hour);
    let mut app = LockApp::new(user, clock, check);
    watch_status(&mut app, events.clone());
    // Trying the screen out must never take the machine down.
    if !fake_auth {
        app.on_power(Box::new(act_on_machine));
    }
    if let Some((service, program)) = finger {
        app.watch_finger(Box::new(move || {
            auth::watch_finger(program.clone(), service, reader.clone());
        }));
    }
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        app.watch_notes(crate::notice_apps::lock_file(runtime.as_ref()));
    }
    // Whoever started the lock is waiting to hear that it holds.
    app.on_locked(Box::new(|| {
        // Nobody listening is fine.
        let _ = writeln!(std::io::stdout(), "{LOCKED_LINE}");
    }));
    let refused = Arc::clone(&app.refused);
    load_wallpaper(events);
    run_with_events(app, received, LockApp::handle_event)?;
    if refused.load(Ordering::Relaxed) {
        return Err(LockError::Refused);
    }
    Ok(())
}
