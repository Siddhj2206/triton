//! `triton lock`: the lock screen, a process of its own so that nothing the
//! shell does can take it down.
//!
//! It holds the session with `ext-session-lock-v1`: while it runs, and after
//! it if it dies, the compositor shows nothing else. The one way out is a
//! password PAM accepts.

pub(crate) mod auth;
mod view;

use std::cell::RefCell;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use thiserror::Error;
use tracing::{error, info, warn};
use triton_design::color::Variant;
use triton_engine::{
    AppCommand, Element, EngineError, EventSender, ImageData, ImageStore, Key, NodeKey, OutputInfo,
    SessionLockEvent, ShellApp, SurfaceSpec, ViewContext, event_channel, run_with_events,
};
use triton_kit::Theme;
use triton_kit::{TextInputAction, TextInputState};
use triton_services::{Command, MediaAction, Secret, SessionAction, SystemState, Update};

pub use auth::{Finger, User, Verdict, finger_wait};

use crate::clock::Clock;
use crate::keys::KeyPress;
use crate::media::Media;
use crate::niri::ipc;
use crate::pictures;
use crate::prefs::Prefs;
use crate::session::locker::LOCKED_LINE;
use crate::theme::backdrop::{self, Backdrop};
use crate::theme::pipeline::extract_scheme;
use crate::theme::wallpaper_library;
use crate::timer::NextMinute;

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
    /// The keyboard layouts the compositor holds, and the one in use.
    Layouts(Vec<String>, usize),
    /// What the shell says is waiting: apps and how many each.
    Notes(Vec<(String, usize)>),
    /// The machine is about to sleep (`true`), or woke (`false`).
    Sleep(bool),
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
type Commands = Vec<AppCommand<u32, NextMinute>>;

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
    /// Ends the wait in progress, before a sleep.
    stop_finger: Option<Watch>,
    /// Between going to sleep and waking.
    asleep: bool,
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
    /// The colours are the shell's, kept for the lock, and stay.
    theme_kept: bool,
    backdrop: Backdrop,
    check: Check,
    announce: Option<Box<dyn FnMut()>>,
    /// What the shell last said is waiting.
    notes: Vec<(String, usize)>,
    system: SystemState,
    /// Which player the status row speaks for.
    players: Media,
    player_command: Option<PlayerCommand>,
    layouts: Vec<String>,
    layout: usize,
    power_open: bool,
    power: Option<PowerAction>,
    reduce_motion: bool,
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
            stop_finger: None,
            asleep: false,
            locked: false,
            waiting_finger: false,
            finger: None,
            missed: false,
            unlocked: false,
            refused: Arc::default(),
            clock,
            theme: Theme::dark(),
            theme_kept: false,
            backdrop: Backdrop::None,
            check,
            announce: None,
            notes: Vec::new(),
            system: SystemState::default(),
            players: Media::default(),
            player_command: None,
            layouts: Vec::new(),
            layout: 0,
            power_open: false,
            power: None,
            reduce_motion: false,
        }
    }

    fn next_minute(&self, now: Instant) -> AppCommand<u32, NextMinute> {
        AppCommand::ScheduleTimer {
            tag: NextMinute,
            delay: self.clock.delay_until_next_minute(now),
        }
    }

    /// Wait for a finger as well, once the screen is locked. `watch` starts a
    /// wait that must later report [`Finger`] events.
    pub fn watch_finger(&mut self, watch: Box<dyn FnMut()>) {
        self.watch_finger = Some(watch);
    }

    /// End the wait in progress with `stop`, before the machine sleeps.
    pub fn stop_finger(&mut self, stop: Box<dyn FnMut()>) {
        self.stop_finger = Some(stop);
    }

    fn wait_for_finger(&mut self) {
        if let Some(watch) = &mut self.watch_finger
            && self.locked
            && !self.asleep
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

    /// A reader has asked for a finger and can still be asked again.
    fn has_reader(&self) -> bool {
        self.watch_finger.is_some() && self.finger.is_some()
    }

    pub fn is_power_menu_open(&self) -> bool {
        self.power_open
    }

    /// Call `announce` once the compositor has locked the session.
    pub fn on_locked(&mut self, announce: Box<dyn FnMut()>) {
        self.announce = Some(announce);
    }

    /// For headless snapshots: a made-up user, part of a password typed, over
    /// a drawn picture.
    pub(crate) fn sample(clock: Clock, now: Instant, data: crate::worst_case::Dataset) -> Self {
        let (login, name, notes) = crate::worst_case::lock_user(data);
        let user = User { login, name };
        let mut app = Self::new(user, clock, Box::new(|_| {}));
        let mut shell = crate::state::ShellState::fake_dev();
        crate::worst_case::apply(&mut shell, data, now);
        app.system = shell.system;
        app.players.sync(&app.system.media, now);
        app.notes = notes;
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
            LockEvent::Finger(Finger::Paused) => {
                self.waiting_finger = false;
                // Woken before the wait had ended.
                self.wait_for_finger();
            }
            LockEvent::Sleep(true) => {
                self.asleep = true;
                if self.waiting_finger
                    && let Some(stop) = &mut self.stop_finger
                {
                    stop();
                }
                return Vec::new();
            }
            LockEvent::Sleep(false) => {
                self.asleep = false;
                self.wait_for_finger();
                return Vec::new();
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
                if !self.theme_kept {
                    self.theme = theme;
                }
            }
            LockEvent::Service(update) => {
                if !self.system.apply(*update) {
                    return Vec::new();
                }
                self.players.sync(&self.system.media, now);
            }
            LockEvent::Layouts(layouts, layout) => {
                if (&layouts, layout) == (&self.layouts, self.layout) {
                    return Vec::new();
                }
                self.layouts = layouts;
                self.layout = layout;
            }
            LockEvent::Notes(notes) => {
                if notes == self.notes {
                    return Vec::new();
                }
                self.notes = notes;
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
    type Timer = NextMinute;

    fn surfaces(&self) -> Vec<(u32, SurfaceSpec)> {
        // Listing none is what unlocks.
        if self.unlocked || self.refused.load(Ordering::Relaxed) {
            return Vec::new();
        }
        self.outputs
            .iter()
            .map(|(id, name)| {
                (
                    *id,
                    SurfaceSpec::lock("triton-lock", Some(name.clone())).lingering(),
                )
            })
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
        vec![
            AppCommand::SetReduceMotion(self.reduce_motion),
            self.next_minute(now),
        ]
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

    fn on_timer(&mut self, _: NextMinute, now: Instant) -> Commands {
        vec![self.next_minute(now), AppCommand::RedrawAll]
    }

    fn sync_images(&mut self, images: &mut ImageStore) {
        self.backdrop.sync(images);
    }
}

/// Open in the shell's colours over its wallpaper, as it kept them for the
/// lock: read before the first frame, so nothing changes once it shows.
fn open_as_kept(app: &mut LockApp) {
    let Some(dir) = triton_services::xdg::state_home().map(|state| state.join("triton")) else {
        return;
    };
    if let Some(theme) = backdrop::kept_theme(&dir) {
        app.theme = theme;
        app.theme_kept = true;
    }
    let Some(path) = wallpaper_library::load_choice(&dir.join("wallpaper")) else {
        return;
    };
    if let Some(kept) = backdrop::kept_wallpaper(&dir, Some(&path)) {
        if !app.theme_kept {
            app.theme = backdrop::theme_from(kept.image.seed);
            app.theme_kept = true;
        }
        app.backdrop = Backdrop::Pending(kept.image.data);
        return;
    }
    // Cache was missing or stale: decode synchronously before frame 1 so the
    // lock screen never flashes a blank surface or the default theme.
    if let Some((image, theme)) = backdrop::decode(&path) {
        if !app.theme_kept {
            app.theme = theme;
            app.theme_kept = true;
        }
        app.backdrop = Backdrop::Pending(image);
    }
}

/// What the status row shows, from services that only watch.
fn watch_status(app: &mut LockApp, events: EventSender<LockEvent>) {
    let config = triton_services::Config {
        mode: triton_services::Mode::StatusOnly,
        ..triton_services::Config::default()
    };
    let updates = events.clone();
    let spawned = triton_services::spawn(config, move |event| {
        let event = match event {
            triton_services::Event::Update(update) => LockEvent::Service(Box::new(update)),
            triton_services::Event::SleepPending => LockEvent::Sleep(true),
            triton_services::Event::Woke => LockEvent::Sleep(false),
            _ => return,
        };
        let _ = updates.send(event);
    });
    match spawned {
        Ok(services) => app.on_player(Box::new(move |command| services.send(command))),
        Err(err) => warn!(%err, "no status on the lock"),
    }
    if let Some(socket) = std::env::var_os("NIRI_SOCKET").map(PathBuf::from) {
        let layouts = events.clone();
        let followed = ipc::follow_layouts(socket, move |names, current| {
            layouts.send(LockEvent::Layouts(names, current)).is_ok()
        });
        if let Err(err) = followed {
            warn!(%err, "the keyboard layout will not show on the lock");
        }
    }
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        watch_notes(crate::notice_apps::lock_file(runtime.as_ref()), events);
    }
}

/// What the shell writes is waiting: one `count<TAB>app` line each.
fn read_notes(file: &Path) -> Vec<(String, usize)> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (count, app) = line.split_once('\t')?;
            Some((app.to_owned(), count.parse().ok()?))
        })
        .collect()
}

/// Show what is waiting, now and each time the shell writes it again.
fn watch_notes(file: PathBuf, events: EventSender<LockEvent>) {
    let _ = events.send(LockEvent::Notes(read_notes(&file)));
    let watched = file.clone();
    let result = triton_services::watch_files(std::slice::from_ref(&file), move || {
        let _ = events.send(LockEvent::Notes(read_notes(&watched)));
    });
    if let Err(err) = result {
        warn!(%err, "what is waiting will not show on the lock");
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
    crate::util::run::detached("triton-lock-power", "systemctl", [verb]);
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
    let prefs = triton_services::xdg::config_home()
        .map(|dir| Prefs::load(&dir.join("triton/config.json")))
        .unwrap_or_default();
    let mut clock = Clock::system();
    clock.twelve_hour = prefs.twelve_hour;
    let mut app = LockApp::new(user, clock, check);
    app.reduce_motion = prefs.reduce_motion;
    watch_status(&mut app, events);
    // Trying the screen out must never take the machine down.
    if !fake_auth {
        app.on_power(Box::new(act_on_machine));
    }
    if let Some((service, program)) = finger {
        let wait = Rc::new(RefCell::new(auth::FingerWait::default()));
        let started = Rc::clone(&wait);
        app.watch_finger(Box::new(move || {
            *started.borrow_mut() = auth::watch_finger(program.clone(), service, reader.clone());
        }));
        app.stop_finger(Box::new(move || wait.borrow().stop()));
    }
    // A shell that restarts while the session is locked finds this lock by
    // the claim; one left behind by a crash says the session is still locked.
    let claim = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|runtime| crate::session::locker::pid_file(runtime.as_ref()));
    let claimed = claim.clone();
    // Whoever started the lock is waiting to hear that it holds.
    app.on_locked(Box::new(move || {
        if let Some(file) = &claimed {
            crate::session::locker::claim(file);
        }
        // Nobody listening is fine.
        let _ = writeln!(std::io::stdout(), "{LOCKED_LINE}");
    }));
    let refused = Arc::clone(&app.refused);
    open_as_kept(&mut app);
    run_with_events(app, received, LockApp::handle_event)?;
    if refused.load(Ordering::Relaxed) {
        return Err(LockError::Refused);
    }
    if let Some(file) = &claim {
        crate::session::locker::release(file);
    }
    Ok(())
}
