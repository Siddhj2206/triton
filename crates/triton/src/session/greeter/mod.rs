//! `triton greeter`: the login screen greetd runs, in a compositor of its own.
//!
//! It asks greetd to check the password and to start the chosen session, then
//! exits so that greetd can.

mod people;
mod view;

use std::env;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Instant;

use thiserror::Error;
use tracing::{error, warn};
use triton_design::color::Variant;
use triton_engine::{
    AppCommand, Element, EngineError, EventSender, ImageData, ImageStore, Key, NodeKey, OutputInfo,
    ShellApp, SurfaceAnchor, SurfaceKeyboard, SurfaceLayer, SurfaceSize, SurfaceSpec, ViewContext,
    event_channel, run_with_events,
};
use triton_kit::Theme;
use triton_kit::{TextInputAction, TextInputState};
use triton_services::Secret;
use triton_services::greetd::{Greetd, LoginError, Session, sessions};

pub use people::{Person, in_passwd};

use crate::clock::Clock;
use crate::keys::KeyPress;
use crate::pictures;
use crate::theme::backdrop::{self, Backdrop};
use crate::theme::pipeline::extract_scheme;
use crate::timer::NextMinute;
use crate::util::fs_util;

const NAMESPACE: &str = "triton-greeter";
/// The password the demo accepts.
const DEMO_PASSWORD: &str = "triton";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GreeterMsg {
    /// A key for the password, or one nothing else took.
    Key(KeyPress),
    /// A key for the name of someone not listed.
    NameKey(KeyPress),
    Submit,
    Reveal,
    /// Choose who is signing in; one past the people is "Other".
    Pick(usize),
    SessionMenu,
    Session(usize),
    /// Open or close the power menu.
    PowerMenu,
    /// Close whatever menu is open.
    CloseMenus,
    Restart,
    ShutDown,
}

/// What reaches the greeter from other threads.
#[derive(Debug)]
pub enum GreeterEvent {
    /// How an attempt ended; the error says why it failed.
    Outcome(Result<(), String>),
    /// What the sign-in checks say while they run.
    Says(String),
    Wallpaper(Box<(ImageData, Theme)>),
}

/// One try at signing in.
#[derive(Debug)]
pub struct Attempt {
    pub login: String,
    pub password: Secret,
    pub session: Session,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Restart,
    ShutDown,
}

impl PowerAction {
    fn verb(self) -> &'static str {
        match self {
            Self::Restart => "reboot",
            Self::ShutDown => "poweroff",
        }
    }
}

#[derive(Debug, Error)]
pub enum GreeterError {
    #[error("GREETD_SOCK is not set: run this from greetd, or with --demo")]
    NoGreetd,
    #[error(transparent)]
    Engine(#[from] EngineError),
}

/// How to start the greeter.
#[derive(Debug, Clone, Default, PartialEq, Eq, clap::Args)]
pub struct GreeterOptions {
    /// Made-up people and a pretend greetd, to try the screen out.
    #[arg(long)]
    pub demo: bool,
    /// The wallpaper. What the shell keeps beside it for the login screen
    /// is shown in its place, at once.
    #[arg(long)]
    pub wallpaper: Option<PathBuf>,
}

type SignIn = Box<dyn FnMut(Attempt)>;
type Power = Box<dyn FnMut(PowerAction)>;
type Commands = Vec<AppCommand<u32, NextMinute>>;

/// The login screen's state, one surface of it on every output.
pub struct GreeterApp {
    people: Vec<Person>,
    /// An index into `people`, or its length for "Other".
    selected: usize,
    /// The name typed for "Other".
    name: TextInputState,
    input: TextInputState,
    revealed: bool,
    failures: u32,
    busy: bool,
    /// How long the password being checked is.
    sent: usize,
    error: Option<String>,
    says: Option<String>,
    sessions: Vec<Session>,
    session: usize,
    session_menu: bool,
    power_open: bool,
    /// Outputs by a number that stays theirs; the first takes the keyboard.
    outputs: Vec<(u32, String)>,
    next_output: u32,
    clock: Clock,
    theme: Theme,
    /// The colours are the shell's, kept for the login screen, and stay.
    theme_kept: bool,
    backdrop: Backdrop,
    sign_in: SignIn,
    power: Power,
    /// Where the last person and session are remembered.
    memory: Option<PathBuf>,
}

// The typed password stays out of logs.
impl std::fmt::Debug for GreeterApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GreeterApp")
            .field("selected", &self.selected)
            .field("busy", &self.busy)
            .finish_non_exhaustive()
    }
}

pub(crate) fn field_key() -> NodeKey {
    NodeKey::named("greeter-password")
}

pub(crate) fn name_key() -> NodeKey {
    NodeKey::named("greeter-name")
}

impl GreeterApp {
    /// `sign_in` is given each attempt and must later answer with
    /// [`GreeterEvent::Outcome`].
    pub fn new(
        people: Vec<Person>,
        sessions: Vec<Session>,
        clock: Clock,
        sign_in: SignIn,
        power: Power,
    ) -> Self {
        Self {
            people,
            selected: 0,
            name: TextInputState::default(),
            input: TextInputState::default(),
            revealed: false,
            failures: 0,
            busy: false,
            sent: 0,
            error: None,
            says: None,
            sessions,
            session: 0,
            session_menu: false,
            power_open: false,
            outputs: Vec::new(),
            next_output: 0,
            clock,
            theme: Theme::dark(),
            theme_kept: false,
            backdrop: Backdrop::default(),
            sign_in,
            power,
            memory: None,
        }
    }

    /// Remember who signed in last, and to what, in `file`.
    pub fn remember_in(&mut self, file: PathBuf) {
        let held = std::fs::read_to_string(&file).unwrap_or_default();
        let mut lines = held.lines();
        let (login, session) = (lines.next(), lines.next());
        if let Some(at) = self.people.iter().position(|p| Some(&*p.login) == login) {
            self.selected = at;
        }
        if let Some(at) = self.sessions.iter().position(|s| Some(&*s.id) == session) {
            self.session = at;
        }
        self.memory = Some(file);
    }

    /// For headless snapshots: made-up people over a drawn picture.
    pub(crate) fn sample(clock: Clock, data: crate::worst_case::Dataset) -> Self {
        let mut app = Self::new(
            crate::worst_case::people(data).unwrap_or_else(demo_people),
            demo_sessions(),
            clock,
            Box::new(|_| {}),
            Box::new(|_| {}),
        );
        if let Some(image) = pictures::sample(0) {
            app.theme.scheme = extract_scheme(&image, Variant::Dark);
            app.backdrop = Backdrop::Pending(image);
        }
        app
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Whether the person signing in has to type their name.
    pub fn is_other(&self) -> bool {
        self.selected == self.people.len()
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn session(&self) -> Option<&Session> {
        self.sessions.get(self.session)
    }

    fn login(&self) -> String {
        self.people.get(self.selected).map_or_else(
            || self.name.value.trim().to_owned(),
            |person| person.login.clone(),
        )
    }

    pub fn handle_event(&mut self, event: GreeterEvent, _now: Instant) -> Commands {
        match event {
            GreeterEvent::Outcome(outcome) if self.busy => match outcome {
                Ok(()) => {
                    self.save_memory();
                    return vec![AppCommand::Quit];
                }
                Err(why) => {
                    self.busy = false;
                    self.failures += 1;
                    self.error = Some(why);
                }
            },
            GreeterEvent::Outcome(_) => {}
            GreeterEvent::Says(words) => {
                if self.busy {
                    self.says = Some(words.trim().to_owned());
                }
            }
            GreeterEvent::Wallpaper(loaded) => {
                let (image, theme) = *loaded;
                self.backdrop = Backdrop::Pending(image);
                if !self.theme_kept {
                    self.theme = theme;
                }
            }
        }
        vec![AppCommand::RedrawAll]
    }

    fn save_memory(&self) {
        let (Some(file), Some(session)) = (&self.memory, self.session()) else {
            return;
        };
        let held = format!("{}\n{}\n", self.login(), session.id);
        if let Err((_, _, err)) = fs_util::atomic_write(file, &held, "greeter") {
            warn!(%err, path = %file.display(), "failed to remember who signed in");
        }
    }

    fn pick(&mut self, index: usize) {
        if self.busy || index > self.people.len() {
            return;
        }
        self.selected = index;
        self.input = TextInputState::default();
        self.name = TextInputState::default();
        self.error = None;
        self.revealed = false;
    }

    fn submit(&mut self) {
        if self.busy || self.input.value.is_empty() || self.login().is_empty() {
            return;
        }
        let Some(session) = self.session().cloned() else {
            self.error = Some("There is no session to start".to_owned());
            return;
        };
        self.busy = true;
        self.sent = self.input.value.chars().count();
        self.error = None;
        self.says = None;
        self.revealed = false;
        self.close_menus();
        let typed = std::mem::take(&mut self.input);
        let login = self.login();
        (self.sign_in)(Attempt {
            login,
            password: Secret::new(typed.value),
            session,
        });
    }

    fn key(&mut self, press: &KeyPress) {
        if self.busy {
            return;
        }
        if press.key == Key::Escape {
            if self.session_menu || self.power_open {
                self.close_menus();
                return;
            }
            self.input = TextInputState::default();
            self.error = None;
            return;
        }
        // With nothing typed, the arrows choose who is signing in.
        if self.input.value.is_empty() && matches!(press.key, Key::Left | Key::Right) {
            let count = self.people.len() + 1;
            let by = if press.key == Key::Left { count - 1 } else { 1 };
            self.pick((self.selected + by) % count);
            return;
        }
        let before = self.input.value.len();
        if self.input.apply_key(&press.to_event()) == Some(TextInputAction::Submit) {
            self.submit();
        } else if self.input.value.len() != before {
            self.error = None;
        }
    }

    fn close_menus(&mut self) {
        self.session_menu = false;
        self.power_open = false;
    }

    /// Whether Enter was pressed on a name, so the password is next.
    fn name_key(&mut self, press: &KeyPress) -> bool {
        if press.key == Key::Escape {
            self.pick(0);
            return false;
        }
        self.name.apply_key(&press.to_event()) == Some(TextInputAction::Submit)
            && !self.name.value.trim().is_empty()
    }

    /// Give the keyboard to the field that is wanted next.
    fn focus(&self) -> Commands {
        let key = if self.is_other() && self.name.value.is_empty() {
            name_key()
        } else {
            field_key()
        };
        self.outputs
            .first()
            .map(|&(id, _)| AppCommand::Focus(id, key))
            .into_iter()
            .collect()
    }
}

impl ShellApp for GreeterApp {
    type SurfaceId = u32;
    type Message = GreeterMsg;
    type Timer = NextMinute;

    fn surfaces(&self) -> Vec<(u32, SurfaceSpec)> {
        self.outputs
            .iter()
            .enumerate()
            .map(|(at, (id, name))| {
                let spec = SurfaceSpec {
                    namespace: NAMESPACE.to_owned(),
                    layer: SurfaceLayer::Top,
                    anchor: SurfaceAnchor::TOP
                        | SurfaceAnchor::BOTTOM
                        | SurfaceAnchor::LEFT
                        | SurfaceAnchor::RIGHT,
                    keyboard: if at == 0 {
                        SurfaceKeyboard::Exclusive
                    } else {
                        SurfaceKeyboard::None
                    },
                    exclusive_zone: -1,
                    sizing: SurfaceSize::Stretch,
                    shaped_input: false,
                    output: Some(name.clone()),
                    ..SurfaceSpec::default()
                };
                (*id, spec)
            })
            .collect()
    }

    fn view(&self, _id: u32, ctx: &mut ViewContext<'_>) -> Element<GreeterMsg> {
        view::screen(self, ctx)
    }

    fn update(&mut self, _id: u32, msg: GreeterMsg, _now: Instant) -> Commands {
        let mut refocus = false;
        match msg {
            GreeterMsg::Key(press) => {
                let was = self.selected;
                self.key(&press);
                refocus = was != self.selected;
            }
            GreeterMsg::NameKey(press) => {
                if self.name_key(&press) {
                    let mut cmds: Commands = self
                        .outputs
                        .first()
                        .map(|&(id, _)| AppCommand::Focus(id, field_key()))
                        .into_iter()
                        .collect();
                    cmds.push(AppCommand::RedrawAll);
                    return cmds;
                }
                refocus = !self.is_other();
            }
            GreeterMsg::Submit => self.submit(),
            GreeterMsg::Reveal => self.revealed = !self.revealed,
            GreeterMsg::Pick(index) => {
                self.pick(index);
                refocus = true;
            }
            GreeterMsg::SessionMenu => {
                self.power_open = false;
                self.session_menu = !self.session_menu;
            }
            GreeterMsg::PowerMenu => {
                self.session_menu = false;
                self.power_open = !self.power_open;
            }
            GreeterMsg::CloseMenus => self.close_menus(),
            GreeterMsg::Session(index) => {
                if index < self.sessions.len() {
                    self.session = index;
                }
                self.session_menu = false;
                refocus = true;
            }
            GreeterMsg::Restart => {
                self.power_open = false;
                (self.power)(PowerAction::Restart);
            }
            GreeterMsg::ShutDown => {
                self.power_open = false;
                (self.power)(PowerAction::ShutDown);
            }
        }
        let mut cmds = if refocus { self.focus() } else { Vec::new() };
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn is_animating(&self, _id: u32, _now: Instant) -> bool {
        false
    }

    fn on_start(&mut self, now: Instant) -> Commands {
        vec![AppCommand::ScheduleTimer {
            tag: NextMinute,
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
        let mut cmds = self.focus();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn on_timer(&mut self, _: NextMinute, now: Instant) -> Commands {
        let mut cmds = self.on_start(now);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn sync_images(&mut self, images: &mut ImageStore) {
        self.backdrop.sync(images);
    }
}

fn demo_people() -> Vec<Person> {
    [("ada", "Ada Lovelace"), ("mia", "Mia")]
        .map(|(login, name)| Person {
            login: login.to_owned(),
            name: name.to_owned(),
        })
        .into()
}

fn demo_sessions() -> Vec<Session> {
    [("niri", "Niri"), ("shell", "Console")]
        .map(|(id, name)| Session {
            id: id.to_owned(),
            name: name.to_owned(),
            command: vec![id.to_owned()],
        })
        .into()
}

/// Run one attempt against greetd, off the UI thread.
fn ask_greetd(socket: PathBuf, attempt: Attempt, events: &EventSender<GreeterEvent>) {
    let spawned = thread::Builder::new()
        .name("triton-greetd".to_owned())
        .spawn({
            let events = events.clone();
            move || {
                let mut say = |words: &str| {
                    let _ = events.send(GreeterEvent::Says(words.to_owned()));
                };
                let outcome = start(&socket, &attempt, &mut say).map_err(|err| match err {
                    LoginError::Refused => "Wrong password".to_owned(),
                    LoginError::Unanswerable(question) => question.trim().to_owned(),
                    other => {
                        error!(error = %other, "could not sign in");
                        "Could not sign in".to_owned()
                    }
                });
                let _ = events.send(GreeterEvent::Outcome(outcome));
            }
        });
    if let Err(err) = spawned {
        error!(%err, "could not sign in");
        let _ = events.send(GreeterEvent::Outcome(Err("Could not sign in".to_owned())));
    }
}

/// `command` with what it says sent to the journal (`journalctl -t
/// triton-session`): greetd leaves a session on the console, where niri's
/// start script prints systemd's warnings before niri takes the screen.
fn quietly(command: &[String]) -> Vec<String> {
    ["systemd-cat", "-t", "triton-session"]
        .map(str::to_owned)
        .into_iter()
        .chain(command.iter().cloned())
        .collect()
}

fn start(socket: &Path, attempt: &Attempt, say: &mut dyn FnMut(&str)) -> Result<(), LoginError> {
    let environment = [
        "XDG_SESSION_TYPE=wayland".to_owned(),
        format!("XDG_SESSION_DESKTOP={}", attempt.session.id),
    ];
    Greetd::connect(socket)?.login(
        &attempt.login,
        &attempt.password,
        &quietly(&attempt.session.command),
        &environment,
        say,
    )
}

/// Open in the shell's colours over its wallpaper, as it kept them beside
/// `wallpaper` (or in [`backdrop::GREETER_DIR`]) for the login screen: read
/// before the first frame, so nothing changes once it shows.
fn open_as_kept(app: &mut GreeterApp, wallpaper: Option<&Path>) {
    let greeter_dir = Path::new(backdrop::GREETER_DIR);
    let primary_dir = wallpaper.and_then(Path::parent).unwrap_or(greeter_dir);
    let search_dirs: Vec<&Path> = if primary_dir == greeter_dir {
        vec![primary_dir]
    } else {
        vec![primary_dir, greeter_dir]
    };

    for dir in &search_dirs {
        if let Some(theme) = backdrop::kept_theme(dir) {
            app.theme = theme;
            app.theme_kept = true;
            tracing::info!(dir = %dir.display(), "greeter loaded kept accent");
            break;
        }
    }
    for dir in &search_dirs {
        if let Some(kept) = backdrop::kept_wallpaper(dir, None) {
            if !app.theme_kept {
                app.theme = backdrop::theme_from(kept.image.seed);
                app.theme_kept = true;
            }
            tracing::info!(
                dir = %dir.display(),
                width = kept.image.data.width,
                height = kept.image.data.height,
                "greeter loaded kept backdrop"
            );
            app.backdrop = Backdrop::Pending(kept.image.data);
            return;
        }
    }
    // Cache was missing or stale: decode synchronously before frame 1 so
    // greetd never flashes a blank surface or the default theme.
    let Some(path) = wallpaper.filter(|p| p.is_file()) else {
        warn!(
            wallpaper = ?wallpaper,
            dir = %primary_dir.display(),
            "greeter has no kept backdrop and no readable wallpaper file"
        );
        return;
    };
    if let Some((image, theme)) = backdrop::decode(path) {
        if !app.theme_kept {
            app.theme = theme;
            app.theme_kept = true;
        }
        tracing::info!(
            path = %path.display(),
            width = image.width,
            height = image.height,
            "greeter decoded fallback wallpaper"
        );
        app.backdrop = Backdrop::Pending(image);
    }
}

/// Show the login screen until someone has signed in.
pub fn run(options: &GreeterOptions) -> Result<(), GreeterError> {
    let (events, received) = event_channel::<GreeterEvent>();
    let answers = events.clone();
    let (people, found, sign_in, power): (_, _, SignIn, Power) = if options.demo {
        let sign_in: SignIn = Box::new(move |attempt: Attempt| {
            let outcome = if attempt.password.expose() == DEMO_PASSWORD {
                Ok(())
            } else {
                Err("Wrong password".to_owned())
            };
            let _ = answers.send(GreeterEvent::Outcome(outcome));
        });
        (demo_people(), demo_sessions(), sign_in, Box::new(|_| {}))
    } else {
        let socket = env::var_os("GREETD_SOCK")
            .map(PathBuf::from)
            .ok_or(GreeterError::NoGreetd)?;
        let sign_in: SignIn = Box::new(move |attempt| {
            ask_greetd(socket.clone(), attempt, &answers);
        });
        let directories = [
            PathBuf::from("/usr/local/share/wayland-sessions"),
            PathBuf::from("/usr/share/wayland-sessions"),
        ];
        let power: Power = Box::new(|action: PowerAction| {
            crate::util::run::detached("triton-greeter-power", "systemctl", [action.verb()]);
        });
        (
            people::on_this_machine(),
            sessions(&directories),
            sign_in,
            power,
        )
    };

    let mut app = GreeterApp::new(people, found, Clock::system(), sign_in, power);
    if let Some(state) = triton_services::xdg::state_home() {
        app.remember_in(state.join("triton/greeter"));
    }
    open_as_kept(&mut app, options.wallpaper.as_deref());
    run_with_events(app, received, GreeterApp::handle_event)?;
    Ok(())
}
