//! `triton lock`: the lock screen, a process of its own so that nothing the
//! shell does can take it down.
//!
//! It holds the session with `ext-session-lock-v1`: while it runs, and after
//! it if it dies, the compositor shows nothing else. The one way out is a
//! password PAM accepts.

mod auth;
mod view;

use std::io::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use thiserror::Error;
use tracing::{error, warn};
use triton_design::color::Variant;
use triton_engine::{
    AppCommand, Element, EngineError, EventSender, ImageData, ImageId, ImageStore, Key, NodeKey,
    OutputInfo, SessionLockEvent, ShellApp, SurfaceSpec, Theme, ViewContext, event_channel,
    run_with_events,
};
use triton_kit::{TextInputAction, TextInputState};
use triton_services::Secret;

pub use auth::{User, Verdict};

use crate::bar::BarClock;
use crate::keys::KeyPress;
use crate::locker::LOCKED_LINE;
use crate::pictures;
use crate::theme_pipeline::extract_scheme;
use crate::wallpaper::WallpaperImage;
use crate::wallpaper_library;

const TIMER_CLOCK: u32 = 1;
const TIMER_QUIT: u32 = 2;
/// Long enough for the unlock to reach the compositor before the process ends.
pub const UNLOCK_GRACE: Duration = Duration::from_millis(200);
/// The password `--fake-auth` accepts.
const FAKE_PASSWORD: &str = "triton";

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LockMsg {
    Key(KeyPress),
    Submit,
    Reveal,
}

/// What reaches the lock from other threads.
#[derive(Debug)]
#[non_exhaustive]
pub enum LockEvent {
    Verdict(Verdict),
    Wallpaper(Box<(ImageData, Theme)>),
}

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum LockError {
    #[error("cannot tell whose session this is")]
    NoUser,
    #[error("the compositor would not lock the session")]
    Refused,
    #[error(transparent)]
    Engine(#[from] EngineError),
}

#[derive(Debug)]
enum Backdrop {
    None,
    Pending(ImageData),
    Ready(ImageId),
}

type Check = Box<dyn FnMut(Secret)>;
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
    error: Option<String>,
    unlocked: bool,
    refused: Arc<AtomicBool>,
    locked_at: Instant,
    clock: BarClock,
    theme: Theme,
    backdrop: Backdrop,
    check: Check,
    announce: Option<Box<dyn FnMut()>>,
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
    pub fn new(user: User, clock: BarClock, now: Instant, check: Check) -> Self {
        Self {
            user,
            outputs: Vec::new(),
            next_output: 0,
            input: TextInputState::default(),
            revealed: false,
            failures: 0,
            busy: false,
            error: None,
            unlocked: false,
            refused: Arc::default(),
            locked_at: now,
            clock,
            theme: Theme::dark(),
            backdrop: Backdrop::None,
            check,
            announce: None,
        }
    }

    /// Call `announce` once the compositor has locked the session.
    pub fn on_locked(&mut self, announce: Box<dyn FnMut()>) {
        self.announce = Some(announce);
    }

    /// For headless snapshots: a made-up user, part of a password typed, over
    /// a drawn picture.
    pub(crate) fn sample(clock: BarClock, now: Instant) -> Self {
        let user = User {
            login: "ada".to_owned(),
            name: "Ada Lovelace".to_owned(),
        };
        let mut app = Self::new(user, clock, now, Box::new(|_| {}));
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

    pub fn handle_event(&mut self, event: LockEvent, _now: Instant) -> Commands {
        match event {
            // A verdict nobody asked for opens nothing.
            LockEvent::Verdict(verdict) if self.busy => {
                self.busy = false;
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
            LockEvent::Wallpaper(loaded) => {
                let (image, theme) = *loaded;
                self.backdrop = Backdrop::Pending(image);
                self.theme = theme;
            }
        }
        vec![AppCommand::RedrawAll]
    }

    fn submit(&mut self) {
        if self.busy || self.input.value.is_empty() {
            return;
        }
        self.busy = true;
        self.error = None;
        self.revealed = false;
        let typed = std::mem::take(&mut self.input);
        (self.check)(Secret::new(typed.value));
    }

    fn key(&mut self, press: &KeyPress) {
        if self.busy {
            return;
        }
        let clear = press.key == Key::Escape
            || (press.ctrl && press.utf8.as_deref().is_some_and(is_ctrl_u));
        if clear {
            self.input = TextInputState::default();
            self.error = None;
            return;
        }
        let before = self.input.value.len();
        if self.input.apply_key(&press.to_event()) == Some(TextInputAction::Submit) {
            self.submit();
        } else if self.input.value.len() != before {
            self.error = None;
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
        }
        vec![AppCommand::RedrawAll]
    }

    fn is_animating(&self, _id: u32, _now: Instant) -> bool {
        false
    }

    fn on_start(&mut self, now: Instant) -> Commands {
        vec![AppCommand::ScheduleTimer {
            tag: TIMER_CLOCK,
            delay: self.clock.delay_until_next_minute(now),
        }]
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
                if let Some(announce) = &mut self.announce {
                    announce();
                }
                self.focus_fields()
            }
            // Quitting at once could drop the unlock before it is sent.
            SessionLockEvent::Unlocked => vec![AppCommand::ScheduleTimer {
                tag: TIMER_QUIT,
                delay: UNLOCK_GRACE,
            }],
            SessionLockEvent::Denied => {
                if !self.unlocked {
                    error!("the compositor would not lock the session");
                    self.refused.store(true, Ordering::Relaxed);
                }
                vec![AppCommand::Quit]
            }
            _ => Vec::new(),
        }
    }

    fn on_timer(&mut self, tag: u32, now: Instant) -> Commands {
        match tag {
            TIMER_QUIT => vec![AppCommand::Quit],
            TIMER_CLOCK => {
                let mut cmds = self.on_start(now);
                cmds.push(AppCommand::RedrawAll);
                cmds
            }
            _ => Vec::new(),
        }
    }

    fn sync_images(&mut self, images: &mut ImageStore) {
        if let Backdrop::Pending(data) = &mut self.backdrop {
            let data = std::mem::replace(
                data,
                ImageData {
                    width: 0,
                    height: 0,
                    rgba: Vec::new(),
                },
            );
            self.backdrop = Backdrop::Ready(images.insert(data));
        }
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
        .spawn(move || match WallpaperImage::decode(&path) {
            Ok(image) => {
                let theme = Theme {
                    scheme: extract_scheme(&image.data, Variant::Dark),
                    variant: Variant::Dark,
                };
                let _ = events.send(LockEvent::Wallpaper(Box::new((image.data, theme))));
            }
            Err(err) => warn!(%err, "no picture behind the lock"),
        });
    if let Err(err) = spawned {
        warn!(%err, "no picture behind the lock");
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
    let now = Instant::now();
    let mut app = LockApp::new(user, BarClock::system(now), now, check);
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
