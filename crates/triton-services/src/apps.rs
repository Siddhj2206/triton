//! Installed applications, read from desktop entry files.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::xdg;

/// Terminals tried, in order, for entries that need one, with the flag that
/// introduces the command.
const TERMINALS: &[(&str, &[&str])] = &[
    ("xdg-terminal-exec", &[]),
    ("ghostty", &["-e"]),
    ("foot", &[]),
    ("kitty", &[]),
    ("alacritty", &["-e"]),
    ("wezterm", &["start", "--"]),
    ("kgx", &["--"]),
    ("ptyxis", &["--"]),
    ("konsole", &["-e"]),
    ("xterm", &["-e"]),
];

/// One launchable application.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct App {
    /// Desktop file id, e.g. `org.gnome.Geary`.
    pub id: String,
    pub name: String,
    pub generic_name: Option<String>,
    pub comment: Option<String>,
    pub keywords: Vec<String>,
    /// Theme icon name or absolute path.
    pub icon: Option<String>,
    /// Argument vector with field codes already removed.
    pub exec: Vec<String>,
    pub terminal: bool,
    /// The directory to start it in.
    pub path: Option<String>,
    /// It is started over D-Bus rather than by its `Exec` line.
    pub dbus: bool,
    pub wm_class: Option<String>,
    /// The content types it says it opens.
    pub mime_types: Vec<String>,
    /// Extra ways to launch it, such as a new private window.
    pub actions: Vec<AppAction>,
}

/// A `[Desktop Action]` of an application.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppAction {
    pub id: String,
    pub name: String,
    pub exec: Vec<String>,
}

impl App {
    /// The command to run, or that of the action with id `action`, wrapped in
    /// `terminal` when the entry needs one. `None` for an unknown action, or
    /// when it needs a terminal and there is none.
    ///
    /// A `DBusActivatable` entry goes through `gapplication`, and `Path=`
    /// through `env`, so both are still one command to spawn.
    pub fn command(
        &self,
        action: Option<&str>,
        terminal: Option<&[String]>,
    ) -> Option<Vec<String>> {
        let exec = match action {
            Some(id) => &self.actions.iter().find(|a| a.id == id)?.exec,
            None => &self.exec,
        };
        if self.dbus {
            let verb = match action {
                Some(action) => vec!["action", &self.id, action],
                None => vec!["launch", &self.id],
            };
            return Some(
                std::iter::once("gapplication")
                    .chain(verb)
                    .map(str::to_owned)
                    .collect(),
            );
        }
        let mut command = Vec::new();
        if let Some(path) = &self.path {
            command = vec!["env".to_owned(), format!("--chdir={path}")];
        }
        if self.terminal {
            command.extend(terminal?.iter().cloned());
        }
        command.extend(exec.iter().cloned());
        Some(command)
    }

    /// Whether a window with `app_id` belongs to this application.
    fn matches_window(&self, app_id: &str) -> bool {
        let id = self.id.to_lowercase();
        id == app_id
            || self
                .wm_class
                .as_ref()
                .is_some_and(|class| class.to_lowercase() == app_id)
    }
}

/// Find the application behind a window's `app_id`: its desktop id or
/// `StartupWMClass`, then the last segment of a reverse-DNS id.
pub fn find_by_app_id<'a>(apps: &'a [App], app_id: &str) -> Option<&'a App> {
    let wanted = app_id.to_lowercase();
    apps.iter()
        .find(|app| app.matches_window(&wanted))
        .or_else(|| {
            apps.iter().find(|app| {
                app.id
                    .rsplit('.')
                    .next()
                    .is_some_and(|last| last.to_lowercase() == wanted)
            })
        })
}

/// Undo the string escapes of the desktop entry specification.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') | None => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

/// One argument as an `Exec` line spells it.
pub(crate) fn quote_exec(arg: &str) -> String {
    let escaped = arg
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    if arg.contains(char::is_whitespace) || arg.contains('"') {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

/// Split an `Exec` value into arguments, honouring its quoting, and drop the
/// field codes: the shell launches applications without files.
pub(crate) fn parse_exec(exec: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            // `%%` is a percent; `%f`, `%U` and friends expand to nothing.
            '%' => {
                if chars.next() == Some('%') {
                    current.push('%');
                    started = true;
                }
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    args
}

/// The `[group]` section as key/value pairs, last one winning.
fn desktop_group<'a>(text: &'a str, group: &str) -> Vec<(&'a str, &'a str)> {
    let mut inside = false;
    let mut pairs = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line
                .strip_prefix('[')
                .and_then(|l| l.strip_suffix(']'))
                .is_some_and(|name| name == group);
        } else if inside
            && !line.starts_with('#')
            && let Some((key, value)) = line.split_once('=')
        {
            pairs.push((key.trim_end(), value.trim_start()));
        }
    }
    pairs
}

/// Where and for whom entries are read.
#[derive(Debug, Clone, Default)]
pub struct Environment {
    /// `de_DE`-style locale for translated names.
    pub locale: Option<String>,
    /// `XDG_CURRENT_DESKTOP` names, for `OnlyShowIn`.
    pub desktops: Vec<String>,
    /// Directories searched for `TryExec`.
    pub path: Vec<PathBuf>,
}

impl Environment {
    pub fn current() -> Self {
        let var = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
        let locale = var("LC_ALL")
            .or_else(|| var("LC_MESSAGES"))
            .or_else(|| var("LANG"))
            .map(|l| l.split(['.', '@']).next().unwrap_or_default().to_owned())
            .filter(|l| l != "C" && l != "POSIX");
        let desktops = var("XDG_CURRENT_DESKTOP").map_or_else(
            || vec!["niri".to_owned()],
            |d| d.split(':').map(str::to_owned).collect(),
        );
        let path =
            std::env::var_os("PATH").map_or_else(Vec::new, |p| std::env::split_paths(&p).collect());
        Self {
            locale,
            desktops,
            path,
        }
    }

    pub fn has_program(&self, program: &str) -> bool {
        if program.contains('/') {
            Path::new(program).exists()
        } else {
            self.path.iter().any(|dir| dir.join(program).exists())
        }
    }

    /// The first installed terminal, as a command prefix.
    pub fn terminal(&self) -> Option<Vec<String>> {
        TERMINALS
            .iter()
            .find(|(name, _)| self.has_program(name))
            .map(|(name, flags)| {
                std::iter::once(*name)
                    .chain(flags.iter().copied())
                    .map(str::to_owned)
                    .collect()
            })
    }
}

/// A translated value: `Key[ll_CC]`, then `Key[ll]`, then `Key`.
fn localized(pairs: &[(&str, &str)], key: &str, locale: Option<&str>) -> Option<String> {
    let find = |wanted: &str| {
        pairs
            .iter()
            .rev()
            .find(|(k, _)| *k == wanted)
            .map(|(_, v)| unescape(v))
    };
    if let Some(locale) = locale {
        let language = locale.split('_').next().unwrap_or(locale);
        for tag in [locale, language] {
            if let Some(value) = find(&format!("{key}[{tag}]")) {
                return Some(value);
            }
        }
    }
    find(key)
}

/// Parse one desktop file. `None` when it should not be listed.
pub fn parse(id: &str, text: &str, env: &Environment) -> Option<App> {
    let pairs = desktop_group(text, "Desktop Entry");
    let locale = env.locale.as_deref();
    let get = |key| localized(&pairs, key, None).filter(|v| !v.is_empty());
    let tr = |key| localized(&pairs, key, locale).filter(|v| !v.is_empty());
    let flag = |key| get(key).is_some_and(|v| v == "true");
    let list = |value: String| -> Vec<String> {
        value
            .split(';')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };

    if get("Type").as_deref() != Some("Application") || flag("NoDisplay") || flag("Hidden") {
        return None;
    }
    let shown_in = |names: Vec<String>| names.iter().any(|n| env.desktops.contains(n));
    if get("OnlyShowIn").is_some_and(|v| !shown_in(list(v)))
        || get("NotShowIn").is_some_and(|v| shown_in(list(v)))
    {
        return None;
    }
    if get("TryExec").is_some_and(|program| !env.has_program(&program)) {
        return None;
    }
    let exec = parse_exec(&get("Exec")?);
    if exec.is_empty() {
        return None;
    }
    Some(App {
        id: id.to_owned(),
        name: tr("Name")?,
        generic_name: tr("GenericName"),
        comment: tr("Comment"),
        keywords: tr("Keywords").map_or_else(Vec::new, list),
        icon: tr("Icon"),
        exec,
        terminal: flag("Terminal"),
        path: get("Path"),
        dbus: flag("DBusActivatable"),
        wm_class: get("StartupWMClass"),
        mime_types: get("MimeType").map_or_else(Vec::new, list),
        actions: get("Actions")
            .map_or_else(Vec::new, list)
            .into_iter()
            .filter_map(|action| parse_action(text, action, locale))
            .collect(),
    })
}

fn parse_action(text: &str, id: String, locale: Option<&str>) -> Option<AppAction> {
    let pairs = desktop_group(text, &format!("Desktop Action {id}"));
    let name = localized(&pairs, "Name", locale).filter(|v| !v.is_empty())?;
    let exec = parse_exec(&localized(&pairs, "Exec", None)?);
    (!exec.is_empty()).then_some(AppAction { id, name, exec })
}

/// Every `.desktop` file below `dir`, with its id (subdirectories join with `-`).
fn entries(dir: &Path, prefix: &str, depth: u8, out: &mut Vec<(String, PathBuf)>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if depth > 0 {
                entries(&path, &format!("{prefix}{name}-"), depth - 1, out);
            }
        } else if let Some(stem) = name.strip_suffix(".desktop") {
            out.push((format!("{prefix}{stem}"), path));
        }
    }
}

/// Read the applications under each data directory, earlier directories
/// overriding later ones, sorted by name. Blocking.
pub fn scan_in(data_dirs: &[PathBuf], env: &Environment) -> Vec<App> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for dir in data_dirs {
        let mut found = Vec::new();
        entries(&dir.join("applications"), "", 3, &mut found);
        for (id, path) in found {
            // A hidden override still shadows the entry it replaces.
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                apps.extend(parse(&id, &text, env));
            }
        }
    }
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    apps
}

/// The applications of the running session. Blocking.
pub fn scan() -> Vec<App> {
    scan_in(&xdg::data_dirs(), &Environment::current())
}

/// A deterministic set for development and tests.
pub fn fake() -> Vec<App> {
    let app = |id: &str, name: &str, generic: &str, program: &str, terminal: bool| App {
        id: id.to_owned(),
        name: name.to_owned(),
        generic_name: Some(generic.to_owned()),
        icon: Some(id.to_owned()),
        exec: vec![program.to_owned()],
        terminal,
        ..App::default()
    };
    let mut apps = vec![
        app(
            "org.gnome.Calculator",
            "Calculator",
            "Calculator",
            "gnome-calculator",
            false,
        ),
        app(
            "org.gnome.Nautilus",
            "Files",
            "File Manager",
            "nautilus",
            false,
        ),
        app("firefox", "Firefox", "Web Browser", "firefox", false),
        app(
            "com.mitchellh.ghostty",
            "Ghostty",
            "Terminal",
            "ghostty",
            false,
        ),
        app("htop", "Htop", "Process Viewer", "htop", true),
        app("org.gnome.Geary", "Mail", "Email Client", "geary", false),
        app(
            "org.gnome.TextEditor",
            "Text Editor",
            "Editor",
            "gnome-text-editor",
            false,
        ),
    ];
    let action = |id: &str, name: &str, exec: &[&str]| AppAction {
        id: id.to_owned(),
        name: name.to_owned(),
        exec: exec.iter().map(|&a| a.to_owned()).collect(),
    };
    for app in &mut apps {
        app.mime_types = match app.id.as_str() {
            "firefox" => &["x-scheme-handler/http", "image/png"][..],
            "org.gnome.Geary" => &["x-scheme-handler/mailto"],
            "org.gnome.TextEditor" => &["text/plain"],
            "org.gnome.Nautilus" => &["inode/directory"],
            _ => &[],
        }
        .iter()
        .map(|&m| m.to_owned())
        .collect();
        app.actions = match app.id.as_str() {
            "firefox" => vec![
                action("new-window", "New Window", &["firefox", "--new-window"]),
                action(
                    "new-private-window",
                    "New Private Window",
                    &["firefox", "--private-window"],
                ),
            ],
            "com.mitchellh.ghostty" => {
                vec![action(
                    "new-window",
                    "New Window",
                    &["ghostty", "+new-window"],
                )]
            }
            _ => Vec::new(),
        };
    }
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Environment {
        Environment {
            locale: Some("de_DE".to_owned()),
            desktops: vec!["niri".to_owned()],
            path: Vec::new(),
        }
    }

    const FILES: &str = "[Desktop Entry]\nType=Application\nName=Files\nName[de]=Dateien\n\
        Exec=nautilus --new-window %U\nIcon=org.gnome.Nautilus\nKeywords=folder;manager;\n\
        Actions=new;broken;\n\
        [Desktop Action new]\nName=New Window\nName[de]=Neues Fenster\nExec=nautilus -w %U\n\
        [Desktop Action broken]\nName=No command\n";

    #[test]
    fn reads_the_main_group_translated_without_field_codes() {
        let app = parse("org.gnome.Nautilus", FILES, &env()).expect("listed");
        assert_eq!(app.name, "Dateien");
        assert_eq!(app.exec, ["nautilus", "--new-window"]);
        assert_eq!(app.keywords, ["folder", "manager"]);
        let [action] = app.actions.as_slice() else {
            panic!("actions without a command are dropped: {:?}", app.actions);
        };
        assert_eq!(action.name, "Neues Fenster");
        assert_eq!(app.command(Some("new"), None), Some(action.exec.clone()));
        assert_eq!(app.command(Some("broken"), None), None);
    }

    #[test]
    fn hidden_foreign_and_uninstalled_entries_are_skipped() {
        for extra in [
            "NoDisplay=true",
            "Hidden=true",
            "OnlyShowIn=KDE;",
            "NotShowIn=niri;",
            "TryExec=/does/not/exist",
            "Type=Link",
        ] {
            let text = FILES.replace("Icon=", &format!("{extra}\nIcon="));
            assert_eq!(parse("x", &text, &env()), None, "{extra}");
        }
    }

    #[test]
    fn exec_quoting_and_percent_escapes() {
        assert_eq!(
            parse_exec(r#"sh -c "echo \"hi there\"" %f 100%% """#),
            ["sh", "-c", "echo \"hi there\"", "100%", ""]
        );
    }

    #[test]
    fn user_entries_override_and_can_hide_system_ones() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let write = |dir: &str, name: &str, text: &str| {
            let apps = tmp.path().join(dir).join("applications");
            std::fs::create_dir_all(&apps).expect("dir");
            std::fs::write(apps.join(name), text).expect("write");
        };
        let entry =
            |name: &str| format!("[Desktop Entry]\nType=Application\nName={name}\nExec=x\n");
        write("user", "a.desktop", &entry("Mine"));
        write(
            "user",
            "b.desktop",
            &format!("{}Hidden=true\n", entry("Gone")),
        );
        write("system", "a.desktop", &entry("Theirs"));
        write("system", "b.desktop", &entry("Visible below"));
        write("system", "c.desktop", &entry("Also"));
        let dirs = [tmp.path().join("user"), tmp.path().join("system")];
        let names: Vec<String> = scan_in(&dirs, &env()).into_iter().map(|a| a.name).collect();
        assert_eq!(names, ["Also", "Mine"]);
    }

    #[test]
    fn windows_resolve_by_id_class_or_last_segment() {
        let app = |id: &str, class: Option<&str>| App {
            id: id.to_owned(),
            wm_class: class.map(str::to_owned),
            ..App::default()
        };
        let apps = [
            app("org.gnome.Nautilus", None),
            app("code", Some("Code-OSS")),
        ];
        let id = |q| find_by_app_id(&apps, q).map(|a| a.id.as_str());
        assert_eq!(id("org.gnome.nautilus"), Some("org.gnome.Nautilus"));
        assert_eq!(id("code-oss"), Some("code"));
        assert_eq!(id("nautilus"), Some("org.gnome.Nautilus"));
        assert_eq!(id("gimp"), None);
    }

    #[test]
    fn terminal_entries_are_wrapped() {
        let app = App {
            exec: vec!["htop".to_owned()],
            terminal: true,
            ..App::default()
        };
        let terminal = ["foot".to_owned()];
        assert_eq!(
            app.command(None, Some(&terminal)),
            Some(vec!["foot".to_owned(), "htop".to_owned()])
        );
        assert_eq!(app.command(None, None), None);
    }

    #[test]
    fn a_working_directory_and_dbus_activation_change_the_command() {
        let entry = |extra: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName=A\nExec=a --x\n{extra}");
            parse("org.example.A", &text, &Environment::default()).expect("entry")
        };
        let words = |app: &App| app.command(None, None).expect("command").join(" ");
        assert_eq!(words(&entry("Path=/srv/a\n")), "env --chdir=/srv/a a --x");
        assert_eq!(
            words(&entry("DBusActivatable=true\n")),
            "gapplication launch org.example.A"
        );
    }
}
