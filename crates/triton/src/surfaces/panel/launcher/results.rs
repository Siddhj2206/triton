//! What the launcher lists for a query: pure functions of the shell state.
//! A view of this is `{ section, title, subtitle, icon, actions, quick }`.

use triton_design::icon::Icon;
use triton_services::SessionAction;
use triton_services::apps::{self, App};

use super::Scope;
use crate::state::{BarMode, ShellState, WindowInfo};
use crate::util::calc;
use crate::util::fuzzy;

/// Apps listed under "All" before the windows and commands.
const APPS_IN_ALL: usize = 6;
const QUICK_ACTIONS: [&str; 2] = ["new-window", "new-private-window"];

/// A shell action offered in the launcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ShellCommand {
    Session(SessionAction),
    NightLight(bool),
    ToggleTheme,
    Settings(Option<crate::settings::Page>),
    Panel(crate::surfaces::panel::PanelKind),
    Monitor,
    Bar(BarMode),
}

/// What choosing an action does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Run {
    FocusWindow(u64),
    CloseWindow(u64),
    /// Launch an app, or one of its desktop actions.
    App(String, Option<String>),
    Command(ShellCommand),
    /// A line to hand to the user's shell.
    Shell(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Action {
    pub label: String,
    pub run: Run,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    Apps,
    Windows,
    Commands,
}

impl Section {
    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::Apps => "APPS",
            Self::Windows => "WINDOWS",
            Self::Commands => "COMMANDS",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RowIcon {
    /// An application's themed icon.
    App(Option<String>),
    Glyph(Icon),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub section: Section,
    pub title: String,
    pub subtitle: String,
    pub icon: RowIcon,
    /// Never empty; the first is the default.
    pub actions: Vec<Action>,
    /// The second likeliest action, as an index into `actions`.
    pub quick: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Apps,
    Calc,
    Commands,
}

/// A number followed by an operator reads as a sum without the `=`.
fn looks_like_sum(query: &str) -> bool {
    let text = query.trim_start();
    let text = text.strip_prefix(['(', '-']).unwrap_or(text);
    text.starts_with(|c: char| c.is_ascii_digit())
        && text
            .trim_start_matches(|c: char| c.is_ascii_digit() || " .()".contains(c))
            .starts_with(['+', '-', '*', '/', '^', '%', '×', '÷'])
}

pub(crate) fn mode(query: &str) -> Mode {
    if query.starts_with('=') || looks_like_sum(query) {
        Mode::Calc
    } else if query.starts_with('>') {
        Mode::Commands
    } else {
        Mode::Apps
    }
}

/// The query without its mode prefix.
pub(crate) fn term(query: &str) -> &str {
    query.strip_prefix(['>', '=']).unwrap_or(query).trim()
}

pub(crate) fn calc_result(query: &str) -> Option<String> {
    calc::evaluate(term(query)).map(|answer| calc::format(answer.value))
}

fn action(label: &str, run: Run) -> Action {
    Action {
        label: label.to_owned(),
        run,
    }
}

fn app_row(app: &App) -> Row {
    let mut actions = vec![action("Open", Run::App(app.id.clone(), None))];
    actions.extend(
        app.actions
            .iter()
            .map(|a| action(&a.name, Run::App(app.id.clone(), Some(a.id.clone())))),
    );
    let quick = app
        .actions
        .iter()
        .position(|a| QUICK_ACTIONS.contains(&a.id.as_str()))
        .map(|at| at + 1);
    Row {
        section: Section::Apps,
        title: app.name.clone(),
        subtitle: app
            .generic_name
            .clone()
            .or_else(|| app.comment.clone())
            .unwrap_or_default(),
        icon: RowIcon::App(app.icon.clone()),
        actions,
        quick,
    }
}

fn app_rows(query: &str, state: &ShellState) -> Vec<Row> {
    let mut extra = String::new();
    let mut found: Vec<(i32, &App)> = state
        .apps
        .iter()
        .filter_map(|app| {
            extra.clear();
            if let Some(generic) = app.generic_name.as_deref() {
                extra.push_str(generic);
            }
            extra.push(' ');
            extra.push_str(&app.id);
            for kw in &app.keywords {
                extra.push(' ');
                extra.push_str(kw);
            }
            let score = fuzzy::score(query, &app.name, &extra)?;
            Some((score + state.history.habit(&app.id), app))
        })
        .collect();
    // Stable, and apps arrive sorted by name.
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    found.into_iter().map(|(_, app)| app_row(app)).collect()
}

fn window_row(window: &WindowInfo, all_apps: &[App]) -> Row {
    let app = window
        .app_id
        .as_deref()
        .and_then(|id| apps::find_by_app_id(all_apps, id));
    let app_name = app.map_or_else(
        || window.app_id.clone().unwrap_or_default(),
        |a| a.name.clone(),
    );
    Row {
        section: Section::Windows,
        title: if window.title.is_empty() {
            app_name.clone()
        } else {
            window.title.clone()
        },
        subtitle: app_name,
        icon: RowIcon::App(app.and_then(|a| a.icon.clone())),
        actions: vec![
            action("Switch to", Run::FocusWindow(window.id)),
            action("Close", Run::CloseWindow(window.id)),
        ],
        quick: Some(1),
    }
}

fn window_rows(query: &str, state: &ShellState) -> Vec<Row> {
    state
        .windows
        .iter()
        .filter(|w| {
            let app_id = w.app_id.as_deref().unwrap_or_default();
            fuzzy::score(query, &w.title, app_id).is_some()
        })
        .map(|w| window_row(w, &state.apps))
        .collect()
}

fn command_row(title: &str, subtitle: &str, icon: Icon, run: Run) -> Row {
    Row {
        section: Section::Commands,
        title: title.to_owned(),
        subtitle: subtitle.to_owned(),
        icon: RowIcon::Glyph(icon),
        actions: vec![action("Run", run)],
        quick: None,
    }
}

/// Titles stay put whatever the state, so the same words find them.
fn commands(state: &ShellState) -> Vec<Row> {
    let on = |value| {
        if value {
            "Currently on"
        } else {
            "Currently off"
        }
    };
    let dark = state.theme.variant == triton_design::color::Variant::Dark;
    let caps = state.system.session;
    let shell =
        |title, subtitle, icon, command| command_row(title, subtitle, icon, Run::Command(command));
    let session = |offered: bool, title, subtitle, icon, wanted| {
        offered.then(|| shell(title, subtitle, icon, ShellCommand::Session(wanted)))
    };
    let night = state.system.night_light.map(|night| {
        let toggle = ShellCommand::NightLight(!night);
        shell("Toggle night light", on(night), Icon::Nightlight, toggle)
    });
    let bar = |title, icon, mode| shell(title, "Bar", icon, ShellCommand::Bar(mode));
    let panel =
        |title, subtitle, icon, kind| shell(title, subtitle, icon, ShellCommand::Panel(kind));
    let mut list: Vec<Row> = [
        Some(shell(
            "Toggle dark style",
            on(dark),
            Icon::DarkMode,
            ShellCommand::ToggleTheme,
        )),
        night,
        Some(panel(
            "Wallpapers",
            "Choose wallpaper · background",
            Icon::Wallpaper,
            crate::surfaces::panel::PanelKind::Wallpapers,
        )),
        Some(panel(
            "Clipboard",
            "Clipboard history",
            Icon::ContentPaste,
            crate::surfaces::panel::PanelKind::Clipboard,
        )),
        Some(panel(
            "Keyboard shortcuts",
            "Cheat sheet · keybinds",
            Icon::Keyboard,
            crate::surfaces::panel::PanelKind::Cheatsheet,
        )),
        Some(panel(
            "Quick Settings",
            "Controls · Wi-Fi · Bluetooth",
            Icon::Tune,
            crate::surfaces::panel::PanelKind::QuickSettings,
        )),
        Some(panel(
            "Notifications",
            "Notification centre",
            Icon::Notifications,
            crate::surfaces::panel::PanelKind::Notifications,
        )),
        Some(panel(
            "Power menu",
            "Session · sleep · restart · shut down",
            Icon::PowerSettingsNew,
            crate::surfaces::panel::PanelKind::PowerMenu,
        )),
        Some(shell(
            "System Monitor",
            "CPU · memory · processes",
            Icon::MonitorHeart,
            ShellCommand::Monitor,
        )),
        Some(shell(
            "Settings",
            "Preferences",
            Icon::Settings,
            ShellCommand::Settings(None),
        )),
        Some(bar("Pin the bar", Icon::PushPin, BarMode::Pinned)),
        Some(bar("Autohide the bar", Icon::Toolbar, BarMode::Autohide)),
        Some(bar("Hide the bar", Icon::VisibilityOff, BarMode::Hidden)),
        session(
            caps.lock,
            "Lock the screen",
            "Session",
            Icon::Lock,
            SessionAction::Lock,
        ),
        session(
            caps.suspend,
            "Sleep",
            "Power · suspend",
            Icon::Bedtime,
            SessionAction::Suspend,
        ),
        session(
            caps.log_out,
            "Log out",
            "Power · sign out",
            Icon::Logout,
            SessionAction::LogOut,
        ),
        session(
            caps.restart,
            "Restart",
            "Power · reboot",
            Icon::RestartAlt,
            SessionAction::Restart,
        ),
        session(
            caps.power_off,
            "Shut down",
            "Power · turn off",
            Icon::PowerSettingsNew,
            SessionAction::PowerOff,
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    for page in crate::settings::Page::ALL {
        list.push(shell(
            page.title(),
            "Settings",
            page.icon(),
            ShellCommand::Settings(Some(page)),
        ));
    }
    list
}

/// Best match first: "hide the bar" must not run "Autohide the bar".
fn command_rows(query: &str, state: &ShellState) -> Vec<Row> {
    let mut found: Vec<(i32, Row)> = commands(state)
        .into_iter()
        .filter_map(|row| Some((fuzzy::score(query, &row.title, &row.subtitle)?, row)))
        .collect();
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    found.into_iter().map(|(_, row)| row).collect()
}

pub(crate) fn rows(query: &str, scope: Scope, state: &ShellState) -> Vec<Row> {
    let term = term(query);
    match mode(query) {
        Mode::Calc => Vec::new(),
        Mode::Commands => {
            let mut rows = command_rows(term, state);
            if !term.is_empty() {
                let run = Run::Shell(term.to_owned());
                rows.push(command_row(term, "Run in a shell", Icon::Terminal, run));
            }
            rows
        }
        Mode::Apps => {
            let mut rows = Vec::new();
            if scope != Scope::Windows {
                rows = app_rows(term, state);
                if scope == Scope::All && !term.is_empty() {
                    rows.truncate(APPS_IN_ALL);
                }
            }
            let mixed = scope == Scope::All && !term.is_empty();
            if scope == Scope::Windows || mixed {
                rows.extend(window_rows(term, state));
            }
            if mixed {
                rows.extend(command_rows(term, state));
            }
            rows
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(query: &str, scope: Scope, state: &ShellState) -> Vec<String> {
        rows(query, scope, state)
            .into_iter()
            .map(|r| r.title)
            .collect()
    }

    #[test]
    fn nothing_typed_lists_apps_by_habit() {
        let mut state = ShellState::fake_dev();
        let _ = state.history.record("org.gnome.Geary");
        let list = titles("", Scope::All, &state);
        assert_eq!(list[..2], ["Mail", "Calculator"]);
        assert_eq!(list.len(), state.apps.len());
        assert_eq!(titles("", Scope::Windows, &state).len(), 2);
    }

    #[test]
    fn a_query_adds_windows_and_commands_after_apps() {
        let state = ShellState::fake_dev();
        let list = rows("mail", Scope::All, &state);
        let sections: Vec<Section> = list.iter().map(|r| r.section).collect();
        assert_eq!(sections, [Section::Apps, Section::Windows]);
        assert_eq!(titles("browser", Scope::Apps, &state), ["Firefox"]);
        assert_eq!(titles("dark", Scope::All, &state), ["Toggle dark style"]);
        assert_eq!(titles("zzz", Scope::All, &state), [] as [&str; 0]);
    }

    #[test]
    fn apps_offer_their_desktop_actions() {
        let state = ShellState::fake_dev();
        let firefox = &rows("firefox", Scope::Apps, &state)[0];
        let labels: Vec<&str> = firefox.actions.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Open", "New Window", "New Private Window"]);
        assert_eq!(firefox.quick, Some(1));
        assert_eq!(rows("htop", Scope::Apps, &state)[0].quick, None);
    }

    #[test]
    fn modes_follow_the_prefix_or_the_look_of_a_sum() {
        assert_eq!(mode("=pi"), Mode::Calc);
        assert_eq!(mode("1248 / 4"), Mode::Calc);
        assert_eq!(mode("(2+3)*4"), Mode::Calc);
        assert_eq!(mode("1password"), Mode::Apps);
        assert_eq!(mode("> dark"), Mode::Commands);
        assert_eq!(calc_result("=6*7").as_deref(), Some("42"));
        assert_eq!(calc_result("6*"), None);
    }

    #[test]
    fn commands_follow_what_the_session_can_do() {
        let mut state = ShellState::fake_dev();
        assert!(titles(">", Scope::All, &state).contains(&"Lock the screen".to_owned()));
        state.system.session.lock = false;
        assert!(!titles(">", Scope::All, &state).contains(&"Lock the screen".to_owned()));
        let list = rows("> reboot", Scope::All, &state);
        assert_eq!(list[0].title, "Restart");
        assert_eq!(
            list.last().map(|r| &r.actions[0].run),
            Some(&Run::Shell("reboot".to_owned()))
        );
    }

    #[test]
    fn commands_include_wallpapers_panels_and_settings_pages() {
        let state = ShellState::fake_dev();
        let all = titles(">", Scope::All, &state);
        assert!(all.contains(&"Wallpapers".to_owned()));
        assert!(all.contains(&"Clipboard".to_owned()));
        assert!(all.contains(&"Keyboard shortcuts".to_owned()));
        assert!(all.contains(&"System Monitor".to_owned()));
        for page in crate::settings::Page::ALL {
            assert!(
                all.contains(&page.title().to_owned()),
                "missing settings page command: {}",
                page.title()
            );
        }
        assert!(titles("wallpaper", Scope::All, &state).contains(&"Wallpapers".to_owned()));
        assert!(titles("displays", Scope::All, &state).contains(&"Displays".to_owned()));
    }
}
