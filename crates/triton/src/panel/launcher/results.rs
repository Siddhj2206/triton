//! What the launcher lists for a query: pure functions of the shell state.

use triton_design::icon::Icon;
use triton_services::SessionAction;
use triton_services::apps::{self, App};

use super::Scope;
use crate::calc;
use crate::fuzzy;
use crate::state::{BarMode, ShellState, WindowInfo};

/// Most results kept for one query.
const LIMIT: usize = 50;
/// A window ranks just below launching its app for the same match.
const WINDOW_PENALTY: i32 = 10;
/// Matching something other than the name counts for less.
const SECONDARY_PENALTY: i32 = 250;
const USE_BONUS: i32 = 5;
const MAX_COUNTED_USES: u32 = 20;

/// A shell action offered in the launcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellCommand {
    Session(SessionAction),
    ToggleTheme,
    Bar(BarMode),
}

/// What activating an entry does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Window(u64),
    App(String),
    Command(ShellCommand),
    /// A line to hand to the user's shell.
    Run(String),
    /// A calculation's result.
    Math(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EntryIcon {
    /// An application's themed icon.
    App(Option<String>),
    Glyph(Icon),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub target: Target,
    pub title: String,
    pub subtitle: String,
    pub icon: EntryIcon,
}

/// What the text asks for, once a mode prefix is taken off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Search,
    Command,
    Math,
}

pub(crate) fn mode(query: &str, scope: Scope) -> (Mode, &str) {
    let query = query.trim_start();
    if let Some(rest) = query.strip_prefix('>') {
        (Mode::Command, rest.trim())
    } else if let Some(rest) = query.strip_prefix('=') {
        (Mode::Math, rest.trim())
    } else if scope == Scope::Commands {
        (Mode::Command, query.trim())
    } else {
        (Mode::Search, query.trim())
    }
}

pub(crate) fn results(query: &str, scope: Scope, state: &ShellState) -> Vec<Entry> {
    let (mode, text) = mode(query, scope);
    let mut entries = match mode {
        Mode::Math => math(text, false).into_iter().collect(),
        Mode::Command => commands(text, state),
        Mode::Search if text.is_empty() => suggestions(scope, state),
        Mode::Search => search(text, scope, state),
    };
    entries.truncate(LIMIT);
    entries
}

fn math(text: &str, only_computed: bool) -> Option<Entry> {
    let answer = calc::evaluate(text).filter(|a| a.computed || !only_computed)?;
    let value = calc::format(answer.value);
    Some(Entry {
        target: Target::Math(value.clone()),
        title: value,
        subtitle: format!("{text} ="),
        icon: EntryIcon::Glyph(Icon::Calculate),
    })
}

fn window_entry(window: &WindowInfo, all_apps: &[App]) -> Entry {
    let app = window
        .app_id
        .as_deref()
        .and_then(|id| apps::find_by_app_id(all_apps, id));
    let app_name = app.map_or_else(
        || window.app_id.clone().unwrap_or_default(),
        |a| a.name.clone(),
    );
    Entry {
        target: Target::Window(window.id),
        title: if window.title.is_empty() {
            app_name.clone()
        } else {
            window.title.clone()
        },
        subtitle: if app_name.is_empty() {
            "Window".to_owned()
        } else {
            format!("Window · {app_name}")
        },
        icon: EntryIcon::App(app.and_then(|a| a.icon.clone())),
    }
}

fn app_entry(app: &App) -> Entry {
    Entry {
        target: Target::App(app.id.clone()),
        title: app.name.clone(),
        subtitle: app
            .generic_name
            .clone()
            .or_else(|| app.comment.clone())
            .unwrap_or_else(|| "Application".to_owned()),
        icon: EntryIcon::App(app.icon.clone()),
    }
}

/// Nothing typed yet: open windows by recency, then apps by how often they
/// are used.
fn suggestions(scope: Scope, state: &ShellState) -> Vec<Entry> {
    let mut entries = Vec::new();
    if matches!(scope, Scope::All | Scope::Windows) {
        entries.extend(state.windows.iter().map(|w| window_entry(w, &state.apps)));
    }
    if matches!(scope, Scope::All | Scope::Apps) {
        let mut ranked: Vec<&App> = state.apps.iter().collect();
        // Stable, so equally used apps stay alphabetical.
        ranked.sort_by_key(|a| std::cmp::Reverse(state.history.count(&a.id)));
        entries.extend(ranked.into_iter().map(app_entry));
    }
    entries
}

fn app_score(query: &str, app: &App) -> Option<i32> {
    let secondary = app
        .generic_name
        .iter()
        .chain(&app.keywords)
        .map(String::as_str)
        .chain(app.exec.first().and_then(|p| p.rsplit('/').next()))
        .filter_map(|text| fuzzy::score(query, text))
        .max()
        .map(|s| s - SECONDARY_PENALTY);
    fuzzy::score(query, &app.name).max(secondary)
}

fn search(query: &str, scope: Scope, state: &ShellState) -> Vec<Entry> {
    let mut scored: Vec<(i32, Entry)> = Vec::new();
    if matches!(scope, Scope::All | Scope::Apps) {
        scored.extend(state.apps.iter().filter_map(|app| {
            let uses = state.history.count(&app.id).min(MAX_COUNTED_USES);
            let bonus = USE_BONUS * i32::try_from(uses).unwrap_or(0);
            app_score(query, app).map(|s| (s + bonus, app_entry(app)))
        }));
    }
    if matches!(scope, Scope::All | Scope::Windows) {
        scored.extend(state.windows.iter().filter_map(|window| {
            let entry = window_entry(window, &state.apps);
            let by_title = fuzzy::score(query, &window.title);
            let by_app = fuzzy::score(query, &entry.subtitle).map(|s| s - SECONDARY_PENALTY);
            by_title.max(by_app).map(|s| (s - WINDOW_PENALTY, entry))
        }));
    }
    // Stable: ties keep apps alphabetical and windows most recent first.
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let mut entries: Vec<Entry> = scored.into_iter().map(|(_, e)| e).collect();
    if scope == Scope::All
        && let Some(answer) = math(query, true)
    {
        entries.insert(0, answer);
    }
    entries
}

fn shell_commands(state: &ShellState) -> Vec<(&'static str, Icon, ShellCommand)> {
    let caps = state.system.session;
    let session = |action| ShellCommand::Session(action);
    [
        (
            caps.lock,
            "Lock screen",
            Icon::Lock,
            session(SessionAction::Lock),
        ),
        (
            caps.suspend,
            "Suspend",
            Icon::Bedtime,
            session(SessionAction::Suspend),
        ),
        (
            caps.log_out,
            "Log out",
            Icon::Logout,
            session(SessionAction::LogOut),
        ),
        (
            caps.restart,
            "Restart",
            Icon::RestartAlt,
            session(SessionAction::Restart),
        ),
        (
            caps.power_off,
            "Shut down",
            Icon::PowerSettingsNew,
            session(SessionAction::PowerOff),
        ),
        (
            true,
            "Toggle dark mode",
            Icon::DarkMode,
            ShellCommand::ToggleTheme,
        ),
        (
            true,
            "Pin the bar",
            Icon::PushPin,
            ShellCommand::Bar(BarMode::Pinned),
        ),
        (
            true,
            "Autohide the bar",
            Icon::Toolbar,
            ShellCommand::Bar(BarMode::Autohide),
        ),
        (
            true,
            "Hide the bar",
            Icon::VisibilityOff,
            ShellCommand::Bar(BarMode::Hidden),
        ),
    ]
    .into_iter()
    .filter_map(|(offered, title, icon, command)| offered.then_some((title, icon, command)))
    .collect()
}

fn commands(query: &str, state: &ShellState) -> Vec<Entry> {
    let mut scored: Vec<(i32, Entry)> = shell_commands(state)
        .into_iter()
        .filter_map(|(title, icon, command)| {
            let score = fuzzy::score(query, title)?;
            let entry = Entry {
                target: Target::Command(command),
                title: title.to_owned(),
                subtitle: "Shell command".to_owned(),
                icon: EntryIcon::Glyph(icon),
            };
            Some((score, entry))
        })
        .collect();
    if !query.is_empty() {
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    }
    let mut entries: Vec<Entry> = scored.into_iter().map(|(_, e)| e).collect();
    if !query.is_empty() {
        entries.push(Entry {
            target: Target::Run(query.to_owned()),
            title: format!("Run “{query}”"),
            subtitle: "In a shell".to_owned(),
            icon: EntryIcon::Glyph(Icon::Terminal),
        });
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(query: &str, scope: Scope, state: &ShellState) -> Vec<String> {
        results(query, scope, state)
            .into_iter()
            .map(|e| e.title)
            .collect()
    }

    #[test]
    fn empty_query_lists_windows_then_apps_by_use() {
        let mut state = ShellState::fake_dev();
        let _ = state.history.record("org.gnome.Geary");
        let list = titles("", Scope::All, &state);
        assert_eq!(list[0], "Triton — Dev Session");
        assert_eq!(list[2], "Mail", "most used app comes first");
        assert_eq!(titles("", Scope::Windows, &state).len(), 2);
        assert_eq!(titles("", Scope::Apps, &state)[0], "Mail");
    }

    #[test]
    fn apps_match_names_generics_and_programs() {
        let state = ShellState::fake_dev();
        assert_eq!(titles("fire", Scope::Apps, &state), ["Firefox"]);
        assert_eq!(titles("browser", Scope::Apps, &state), ["Firefox"]);
        assert_eq!(titles("nautilus", Scope::Apps, &state), ["Files"]);
        assert_eq!(titles("zzz", Scope::All, &state), [] as [&str; 0]);
    }

    #[test]
    fn a_running_window_ranks_below_its_app() {
        let state = ShellState::fake_dev();
        let list = results("mail", Scope::All, &state);
        assert_eq!(list[0].target, Target::App("org.gnome.Geary".to_owned()));
        assert_eq!(list[1].target, Target::Window(20));
    }

    #[test]
    fn calculations_lead_but_plain_numbers_do_not() {
        let state = ShellState::fake_dev();
        assert_eq!(titles("6*7", Scope::All, &state)[0], "42");
        assert_eq!(titles("= 6", Scope::All, &state), ["6"]);
        assert_eq!(titles("=6*", Scope::All, &state), [] as [&str; 0]);
        assert!(!titles("7", Scope::All, &state).contains(&"7".to_owned()));
    }

    #[test]
    fn commands_follow_what_the_session_can_do() {
        let mut state = ShellState::fake_dev();
        assert!(titles(">", Scope::All, &state).contains(&"Lock screen".to_owned()));
        state.system.session.lock = false;
        assert!(!titles(">", Scope::All, &state).contains(&"Lock screen".to_owned()));
        let list = results("> shut", Scope::All, &state);
        assert_eq!(
            list[0].target,
            Target::Command(ShellCommand::Session(SessionAction::PowerOff))
        );
        assert_eq!(
            list.last().map(|e| &e.target),
            Some(&Target::Run("shut".to_owned()))
        );
        assert_eq!(titles("hide", Scope::Commands, &state)[0], "Hide the bar");
    }
}
