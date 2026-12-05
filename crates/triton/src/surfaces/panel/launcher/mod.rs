//! The launcher: a Thick Glass modal that searches apps, open windows and
//! shell commands (`>`), and does sums (`=`).

mod results;
mod view;

use triton_engine::{Key, NodeKey};
use triton_kit::{TextInputAction, TextInputState};
use triton_services::{Command, Secret, SessionAction};

use self::results::{Mode, Row, Run, ShellCommand};
use super::Effect;
use crate::keys::KeyPress;
use crate::niri::ipc::NiriAction;
use crate::pictures::PictureKey;
use crate::state::ShellState;

pub(crate) use view::card;

/// Which kinds of result are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    All,
    Apps,
    Windows,
}

impl Scope {
    pub const ALL: [Self; 3] = [Self::All, Self::Apps, Self::Windows];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Apps => "Apps",
            Self::Windows => "Windows",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub query: TextInputState,
    pub scope: Scope,
    /// Index into the results.
    pub selected: usize,
    /// Which of the selected row's actions is being chosen, if any.
    pub action: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LauncherMsg {
    Key(KeyPress),
    /// Run an action of a result; action 0 is the default.
    Run {
        row: usize,
        action: usize,
    },
    Scope(Scope),
    /// Copy the calculation's result.
    Copy,
}

/// Focus and hit-test key of the search field.
pub fn search_key() -> NodeKey {
    NodeKey::named("launcher-search")
}

fn run_effects(run: Run, state: &ShellState) -> Vec<Effect> {
    let effect = match run {
        Run::FocusWindow(id) => Effect::Niri(NiriAction::FocusWindow(id)),
        Run::CloseWindow(id) => Effect::Niri(NiriAction::CloseWindow(id)),
        Run::App(id, action) => {
            let command = state
                .apps
                .iter()
                .find(|app| app.id == id)
                .and_then(|app| app.command(action.as_deref(), state.terminal.as_deref()));
            let Some(command) = command else {
                tracing::warn!(id, "cannot run this application: no terminal for it");
                return Vec::new();
            };
            return vec![
                Effect::Niri(NiriAction::Spawn(command)),
                Effect::Launched(id),
                Effect::Close,
            ];
        }
        // Locking is harmless; the rest are confirmed in the power menu,
        // which replaces the launcher.
        Run::Command(ShellCommand::Session(SessionAction::Lock)) => {
            Effect::Session(SessionAction::Lock)
        }
        Run::Command(ShellCommand::Session(action)) => {
            return vec![Effect::OpenPower(action)];
        }
        Run::Command(ShellCommand::NightLight(on)) => Effect::NightLight(on),
        Run::Command(ShellCommand::ToggleTheme) => Effect::ToggleTheme,
        // Opening a window or replacing panel dismisses the launcher.
        Run::Command(ShellCommand::Settings(page)) => return vec![Effect::OpenSettings(page)],
        Run::Command(ShellCommand::Panel(kind)) => return vec![Effect::OpenPanel(kind)],
        Run::Command(ShellCommand::Monitor) => return vec![Effect::OpenMonitor],
        Run::Command(ShellCommand::Bar(mode)) => Effect::SetBarMode(mode),
        Run::Shell(line) => Effect::Niri(NiriAction::Spawn(vec!["sh".into(), "-c".into(), line])),
    };
    vec![effect, Effect::Close]
}

impl State {
    fn rows(&self, state: &ShellState) -> Vec<Row> {
        results::rows(&self.query.value, self.scope, state)
    }

    fn select(&mut self, index: usize) {
        self.selected = index;
        self.action = None;
    }

    pub(crate) fn update(&mut self, message: LauncherMsg, state: &ShellState) -> Vec<Effect> {
        match message {
            LauncherMsg::Key(press) => self.key(&press, state),
            LauncherMsg::Run { row, action } => self.run(row, action, state),
            LauncherMsg::Scope(scope) => {
                self.scope = scope;
                self.select(0);
                Vec::new()
            }
            LauncherMsg::Copy => self.copy(state),
        }
    }

    fn run(&self, row: usize, action: usize, state: &ShellState) -> Vec<Effect> {
        self.rows(state)
            .into_iter()
            .nth(row)
            .and_then(|row| row.actions.into_iter().nth(action))
            .map_or_else(Vec::new, |action| run_effects(action.run, state))
    }

    fn copy(&self, state: &ShellState) -> Vec<Effect> {
        match results::calc_result(&self.query.value) {
            Some(result) if state.system.clipboard.is_some() => vec![
                Effect::Service(Command::CopyText(Secret::new(result))),
                Effect::Close,
            ],
            _ => Vec::new(),
        }
    }

    fn step(&mut self, down: bool, state: &ShellState) {
        let count = self.rows(state).len();
        if count > 0 {
            let step = if down { 1 } else { count - 1 };
            self.select((self.selected.min(count - 1) + step) % count);
        }
    }

    /// How many actions the selected result has.
    fn choices(&self, state: &ShellState) -> usize {
        self.rows(state)
            .get(self.selected)
            .map_or(0, |row| row.actions.len())
    }

    fn key(&mut self, press: &KeyPress, state: &ShellState) -> Vec<Effect> {
        let ctrl = |c| press.ctrl && press.key == Key::Char(c);
        match (press.key, self.action) {
            (Key::Enter, _) if results::mode(&self.query.value) == Mode::Calc => {
                return self.copy(state);
            }
            (Key::Enter, action) => {
                return self.run(self.selected, action.unwrap_or(0), state);
            }
            (Key::Down, _) => self.step(true, state),
            (Key::Up, _) => self.step(false, state),
            // Tab walks the actions, then back to the list.
            (Key::Tab, action) => {
                let choices = self.choices(state);
                self.action = match action {
                    _ if choices < 2 => None,
                    None => Some(0),
                    Some(at) => (at + 1 < choices).then_some(at + 1),
                };
            }
            (Key::Right | Key::Left, Some(at)) => {
                let choices = self.choices(state).max(1);
                let step = if press.key == Key::Right {
                    1
                } else {
                    choices - 1
                };
                self.action = Some((at + step) % choices);
            }
            _ if ctrl('n') || ctrl('j') => self.step(true, state),
            _ if ctrl('p') || ctrl('k') => self.step(false, state),
            (Key::Char(digit @ '1'..='9'), _)
                if press.ctrl
                    && let Some(&scope) = Scope::ALL.get(digit as usize - '1' as usize) =>
            {
                self.scope = scope;
                self.select(0);
            }
            _ => {
                let changed = self.query.apply_key(&press.to_event());
                if changed == Some(TextInputAction::Changed) {
                    self.select(0);
                }
            }
        }
        Vec::new()
    }

    /// What to scroll to after the keyboard has moved.
    pub(crate) fn reveal(&self, state: &ShellState) -> NodeKey {
        view::reveal(self, &self.rows(state))
    }

    /// Icons of the visible and nearby results, prioritized near the selection
    /// so opening the launcher does not decode the entire catalog up front.
    pub(crate) fn pictures(&self, state: &ShellState) -> Vec<PictureKey> {
        const WINDOW: usize = 32;
        let rows = self.rows(state);
        if rows.is_empty() {
            return Vec::new();
        }
        let sel = self.selected.min(rows.len() - 1);
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by_key(|&at| at.abs_diff(sel));
        order
            .into_iter()
            .take(WINDOW)
            .filter_map(|at| match &rows[at].icon {
                results::RowIcon::App(Some(name)) => Some(PictureKey::Icon(name.clone())),
                _ => None,
            })
            .collect()
    }
}
