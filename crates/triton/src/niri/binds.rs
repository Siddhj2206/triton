//! Dux Shell default keybinds and `triton/binds.kdl` rendering.

use super::owned::GENERATED_HEADER;
use super::shortcuts::Bind;

/// All default keybinds seeded into `triton/binds.kdl` (Dux Shell layout).
pub fn default_binds() -> Vec<Bind> {
    let mut binds: Vec<Bind> = DEFAULT_BINDS
        .iter()
        .map(|spec| {
            let action = match spec.action {
                Action::Spawn(argv) => {
                    let args: String = argv.iter().map(|arg| format!(" \"{arg}\"")).collect();
                    format!("spawn{args};")
                }
                Action::SpawnSh(cmd) => format!("spawn-sh \"{cmd}\";"),
                Action::Niri(action) => format!("{action};"),
            };
            Bind {
                title: spec.overlay_title.map(|t| Some(t.to_owned())),
                allow_when_locked: spec.allow_when_locked,
                repeat: spec.repeat,
                allow_inhibiting: spec.allow_inhibiting,
                cooldown_ms: spec.cooldown_ms,
                ..Bind::new(spec.key, action)
            }
        })
        .collect();

    for n in 1..=9 {
        binds.push(Bind::new(
            format!("Mod+{n}"),
            format!("focus-workspace {n};"),
        ));
    }
    for n in 1..=9 {
        binds.push(Bind::new(
            format!("Mod+Shift+{n}"),
            format!("move-column-to-workspace {n};"),
        ));
    }

    binds
}

/// Render `triton/binds.kdl` from a slice of [`Bind`]s.
pub fn render_binds(binds: &[Bind]) -> String {
    let mut out = String::from(GENERATED_HEADER);
    out.push_str("binds {\n");
    for bind in binds {
        out.push_str("    ");
        out.push_str(&bind.line());
        out.push('\n');
    }
    out.push_str("}\n");
    out
}

#[derive(Debug)]
struct Spec {
    key: &'static str,
    overlay_title: Option<&'static str>,
    allow_when_locked: bool,
    repeat: Option<bool>,
    allow_inhibiting: Option<bool>,
    cooldown_ms: Option<u32>,
    action: Action,
}

impl Spec {
    const fn niri(key: &'static str, action: &'static str) -> Self {
        Self {
            key,
            overlay_title: None,
            allow_when_locked: false,
            repeat: None,
            allow_inhibiting: None,
            cooldown_ms: None,
            action: Action::Niri(action),
        }
    }

    const fn shell(key: &'static str, title: &'static str, argv: &'static [&'static str]) -> Self {
        Self {
            key,
            overlay_title: Some(title),
            allow_when_locked: false,
            repeat: None,
            allow_inhibiting: None,
            cooldown_ms: None,
            action: Action::Spawn(argv),
        }
    }

    const fn hw(
        key: &'static str,
        title: Option<&'static str>,
        argv: &'static [&'static str],
    ) -> Self {
        Self {
            key,
            overlay_title: title,
            allow_when_locked: true,
            repeat: None,
            allow_inhibiting: None,
            cooldown_ms: None,
            action: Action::Spawn(argv),
        }
    }

    const fn no_repeat(mut self) -> Self {
        self.repeat = Some(false);
        self
    }

    const fn wheel(mut self) -> Self {
        self.cooldown_ms = Some(150);
        self
    }
}

#[derive(Debug)]
enum Action {
    Spawn(&'static [&'static str]),
    SpawnSh(&'static str),
    Niri(&'static str),
}

const DEFAULT_BINDS: &[Spec] = &[
    // Overview & Cheatsheet
    Spec::niri("Mod+O", "toggle-overview").no_repeat(),
    Spec::niri("Mod+Tab", "toggle-overview").no_repeat(),
    Spec::shell(
        "Mod+Shift+Slash",
        "Triton: Keyboard Shortcuts",
        &["triton", "msg", "panel", "shortcuts"],
    ),
    // Terminal
    Spec {
        key: "Mod+T",
        overlay_title: Some("Open Terminal"),
        allow_when_locked: false,
        repeat: None,
        allow_inhibiting: None,
        cooldown_ms: None,
        action: Action::SpawnSh("exec ${TERMINAL:-xdg-terminal-exec}"),
    },
    Spec {
        key: "Mod+Return",
        overlay_title: Some("Open Terminal"),
        allow_when_locked: false,
        repeat: None,
        allow_inhibiting: None,
        cooldown_ms: None,
        action: Action::SpawnSh("exec ${TERMINAL:-xdg-terminal-exec}"),
    },
    // Shell
    Spec::shell(
        "Mod+Space",
        "Triton: Launcher",
        &["triton", "msg", "panel", "launcher"],
    ),
    Spec::shell(
        "Mod+V",
        "Triton: Clipboard History",
        &["triton", "msg", "panel", "clipboard"],
    ),
    Spec::shell(
        "Mod+A",
        "Triton: Quick Settings",
        &["triton", "msg", "panel", "quick-settings"],
    ),
    Spec::shell(
        "Mod+X",
        "Triton: Power Menu",
        &["triton", "msg", "panel", "power-menu"],
    ),
    Spec::shell(
        "Mod+N",
        "Triton: Notifications",
        &["triton", "msg", "panel", "notifications"],
    ),
    Spec::shell(
        "Mod+Ctrl+N",
        "Triton: Notifications",
        &["triton", "msg", "panel", "notifications"],
    ),
    Spec::shell(
        "Mod+Comma",
        "Triton: Settings",
        &["triton", "msg", "settings"],
    ),
    Spec::shell(
        "Mod+Y",
        "Triton: Wallpapers",
        &["triton", "msg", "panel", "wallpapers"],
    ),
    Spec::shell(
        "Mod+B",
        "Triton: Toggle Bar",
        &["triton", "msg", "bar", "toggle"],
    ),
    Spec::shell(
        "Mod+Alt+R",
        "Triton: Rename Workspace",
        &["triton", "msg", "panel", "rename"],
    ),
    Spec::shell(
        "Alt+Tab",
        "Triton: Switch Window",
        &["triton", "msg", "switcher", "next"],
    ),
    Spec::shell(
        "Alt+Shift+Tab",
        "Triton: Previous Window",
        &["triton", "msg", "switcher", "previous"],
    ),
    Spec::shell(
        "Alt+Grave",
        "Triton: Window of the Same App",
        &["triton", "msg", "switcher", "same-app"],
    ),
    // Security & System
    Spec::hw(
        "Mod+Alt+L",
        Some("Triton: Lock Screen"),
        &["triton", "msg", "lock"],
    ),
    Spec::niri("Mod+Shift+E", "quit"),
    Spec::shell(
        "Ctrl+Alt+Delete",
        "Triton: System Monitor",
        &["triton", "msg", "monitor"],
    ),
    Spec::shell(
        "Ctrl+Alt+M",
        "Triton: System Monitor",
        &["triton", "msg", "monitor"],
    ),
    Spec {
        key: "Mod+Escape",
        overlay_title: None,
        allow_when_locked: false,
        repeat: None,
        allow_inhibiting: Some(false),
        cooldown_ms: None,
        action: Action::Niri("toggle-keyboard-shortcuts-inhibit"),
    },
    Spec::niri("Mod+Shift+P", "power-off-monitors"),
    // Audio / Media / Brightness
    Spec::hw(
        "XF86AudioRaiseVolume",
        None,
        &["triton", "msg", "volume", "up"],
    ),
    Spec::hw(
        "XF86AudioLowerVolume",
        None,
        &["triton", "msg", "volume", "down"],
    ),
    Spec::hw("XF86AudioMute", None, &["triton", "msg", "volume", "mute"]),
    Spec::hw(
        "XF86AudioMicMute",
        Some("Triton: Mute Microphone"),
        &["triton", "msg", "mic-mute"],
    ),
    Spec::hw(
        "XF86AudioPlay",
        Some("Triton: Play or Pause"),
        &["triton", "msg", "media", "play-pause"],
    ),
    Spec::hw(
        "XF86AudioPause",
        Some("Triton: Play or Pause"),
        &["triton", "msg", "media", "play-pause"],
    ),
    Spec::hw("XF86AudioNext", None, &["triton", "msg", "media", "next"]),
    Spec::hw(
        "XF86AudioPrev",
        None,
        &["triton", "msg", "media", "previous"],
    ),
    Spec::hw(
        "XF86MonBrightnessUp",
        None,
        &["triton", "msg", "brightness", "up"],
    ),
    Spec::hw(
        "XF86MonBrightnessDown",
        None,
        &["triton", "msg", "brightness", "down"],
    ),
    // Windows
    Spec::niri("Mod+Q", "close-window").no_repeat(),
    Spec::niri("Alt+F4", "close-window").no_repeat(),
    Spec::niri("Mod+F", "maximize-column"),
    Spec::niri("Mod+Shift+F", "fullscreen-window"),
    Spec::niri("Mod+Ctrl+F", "expand-column-to-available-width"),
    Spec::niri("Mod+Shift+T", "toggle-window-floating"),
    Spec::niri("Mod+Shift+V", "switch-focus-between-floating-and-tiling"),
    Spec::niri("Mod+W", "toggle-column-tabbed-display"),
    // Focus & Move (Arrows + HJKL)
    Spec::niri("Mod+Left", "focus-column-left"),
    Spec::niri("Mod+Right", "focus-column-right"),
    Spec::niri("Mod+H", "focus-column-left"),
    Spec::niri("Mod+L", "focus-column-right"),
    Spec::niri("Mod+Down", "focus-window-down"),
    Spec::niri("Mod+Up", "focus-window-up"),
    Spec::niri("Mod+J", "focus-window-down"),
    Spec::niri("Mod+K", "focus-window-up"),
    Spec::niri("Mod+Shift+Left", "move-column-left"),
    Spec::niri("Mod+Shift+Right", "move-column-right"),
    Spec::niri("Mod+Shift+H", "move-column-left"),
    Spec::niri("Mod+Shift+L", "move-column-right"),
    Spec::niri("Mod+Shift+Down", "move-window-down"),
    Spec::niri("Mod+Shift+Up", "move-window-up"),
    Spec::niri("Mod+Shift+J", "move-window-down"),
    Spec::niri("Mod+Shift+K", "move-window-up"),
    Spec::niri("Mod+Home", "focus-column-first"),
    Spec::niri("Mod+End", "focus-column-last"),
    Spec::niri("Mod+Ctrl+Home", "move-column-to-first"),
    Spec::niri("Mod+Ctrl+End", "move-column-to-last"),
    // Monitors
    Spec::niri("Mod+Ctrl+Left", "focus-monitor-left"),
    Spec::niri("Mod+Ctrl+Right", "focus-monitor-right"),
    Spec::niri("Mod+Ctrl+H", "focus-monitor-left"),
    Spec::niri("Mod+Ctrl+J", "focus-monitor-down"),
    Spec::niri("Mod+Ctrl+K", "focus-monitor-up"),
    Spec::niri("Mod+Ctrl+L", "focus-monitor-right"),
    Spec::niri("Mod+Shift+Ctrl+Left", "move-column-to-monitor-left"),
    Spec::niri("Mod+Shift+Ctrl+Down", "move-column-to-monitor-down"),
    Spec::niri("Mod+Shift+Ctrl+Up", "move-column-to-monitor-up"),
    Spec::niri("Mod+Shift+Ctrl+Right", "move-column-to-monitor-right"),
    Spec::niri("Mod+Shift+Ctrl+H", "move-column-to-monitor-left"),
    Spec::niri("Mod+Shift+Ctrl+J", "move-column-to-monitor-down"),
    Spec::niri("Mod+Shift+Ctrl+K", "move-column-to-monitor-up"),
    Spec::niri("Mod+Shift+Ctrl+L", "move-column-to-monitor-right"),
    Spec::niri("Mod+Shift+Alt+Left", "move-workspace-to-monitor-left"),
    Spec::niri("Mod+Shift+Alt+Down", "move-workspace-to-monitor-down"),
    Spec::niri("Mod+Shift+Alt+Up", "move-workspace-to-monitor-up"),
    Spec::niri("Mod+Shift+Alt+Right", "move-workspace-to-monitor-right"),
    Spec::niri("Mod+Shift+Alt+H", "move-workspace-to-monitor-left"),
    Spec::niri("Mod+Shift+Alt+J", "move-workspace-to-monitor-down"),
    Spec::niri("Mod+Shift+Alt+K", "move-workspace-to-monitor-up"),
    Spec::niri("Mod+Shift+Alt+L", "move-workspace-to-monitor-right"),
    // Workspaces
    Spec::niri("Mod+Page_Down", "focus-workspace-down"),
    Spec::niri("Mod+Page_Up", "focus-workspace-up"),
    Spec::niri("Mod+U", "focus-workspace-down"),
    Spec::niri("Mod+I", "focus-workspace-up"),
    Spec::niri("Mod+Ctrl+Down", "move-column-to-workspace-down"),
    Spec::niri("Mod+Ctrl+Up", "move-column-to-workspace-up"),
    Spec::niri("Mod+Ctrl+U", "move-column-to-workspace-down"),
    Spec::niri("Mod+Ctrl+I", "move-column-to-workspace-up"),
    Spec::niri("Mod+Shift+Page_Down", "move-workspace-down"),
    Spec::niri("Mod+Shift+Page_Up", "move-workspace-up"),
    Spec::niri("Mod+Shift+U", "move-workspace-down"),
    Spec::niri("Mod+Shift+I", "move-workspace-up"),
    // Mouse Wheel
    Spec::niri("Mod+WheelScrollDown", "focus-workspace-down").wheel(),
    Spec::niri("Mod+WheelScrollUp", "focus-workspace-up").wheel(),
    Spec::niri("Mod+Ctrl+WheelScrollDown", "move-column-to-workspace-down").wheel(),
    Spec::niri("Mod+Ctrl+WheelScrollUp", "move-column-to-workspace-up").wheel(),
    Spec::niri("Mod+WheelScrollRight", "focus-column-right"),
    Spec::niri("Mod+WheelScrollLeft", "focus-column-left"),
    Spec::niri("Mod+Ctrl+WheelScrollRight", "move-column-right"),
    Spec::niri("Mod+Ctrl+WheelScrollLeft", "move-column-left"),
    Spec::niri("Mod+Shift+WheelScrollDown", "focus-column-right"),
    Spec::niri("Mod+Shift+WheelScrollUp", "focus-column-left"),
    Spec::niri("Mod+Ctrl+Shift+WheelScrollDown", "move-column-right"),
    Spec::niri("Mod+Ctrl+Shift+WheelScrollUp", "move-column-left"),
    // Column & Sizing
    Spec::niri("Mod+BracketLeft", "consume-or-expel-window-left"),
    Spec::niri("Mod+BracketRight", "consume-or-expel-window-right"),
    Spec::niri("Mod+Period", "expel-window-from-column"),
    Spec::niri("Mod+R", "switch-preset-column-width"),
    Spec::niri("Mod+Shift+R", "switch-preset-window-height"),
    Spec::niri("Mod+Ctrl+R", "reset-window-height"),
    Spec::niri("Mod+C", "center-column"),
    Spec::niri("Mod+Ctrl+C", "center-visible-columns"),
    Spec::niri("Mod+Minus", "set-column-width \"-10%\""),
    Spec::niri("Mod+Equal", "set-column-width \"+10%\""),
    Spec::niri("Mod+Shift+Minus", "set-window-height \"-10%\""),
    Spec::niri("Mod+Shift+Equal", "set-window-height \"+10%\""),
    // Screenshots & Screencast
    Spec::niri("Print", "screenshot"),
    Spec::niri("Ctrl+Print", "screenshot-screen"),
    Spec::niri("Alt+Print", "screenshot-window"),
    Spec::niri("Mod+Alt+M", "set-dynamic-cast-monitor"),
    Spec::niri("Mod+Alt+W", "set-dynamic-cast-window"),
    Spec::niri("Mod+Alt+C", "clear-dynamic-cast-target"),
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::niri::shortcuts::{key_id, parse_binds};

    /// A bind that does not parse is a key that does nothing.
    #[test]
    fn every_default_bind_parses() {
        for spec in DEFAULT_BINDS {
            if let Action::Spawn(["triton", args @ ..]) = spec.action {
                assert!(crate::parse_args(args.iter().copied()).is_ok(), "{args:?}");
            }
        }
        let rendered = render_binds(&default_binds());
        let parsed = parse_binds(&rendered).expect("rendered binds.kdl parses");
        assert_eq!(parsed, default_binds());
    }

    #[test]
    fn no_duplicate_default_keys() {
        let mut seen = HashSet::new();
        for bind in default_binds() {
            let id = key_id(&bind.key);
            assert!(seen.insert(id), "duplicate default keybind: {}", bind.key);
        }
    }
}
