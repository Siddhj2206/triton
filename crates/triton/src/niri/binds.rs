//! The shortcuts Triton ships with, and `triton/binds.kdl` rendered from them
//! and the user's changes.

use super::owned::GENERATED_HEADER;
use super::shortcuts::{Bind, Changes, Config};

/// The shortcuts Triton ships with.
pub fn shipped_binds() -> Vec<Bind> {
    BINDS
        .iter()
        .map(|bind| {
            let action = match bind.action {
                Action::Spawn(argv) => {
                    let args: String = argv.iter().map(|arg| format!(" \"{arg}\"")).collect();
                    format!("spawn{args};")
                }
                Action::Niri(action) => format!("{action};"),
            };
            // Hardware keys work behind a lock screen too, and so does asking
            // for the lock again, the way back if the lock screen has died.
            // `triton msg lock` locks by itself when no shell answers.
            let locked = bind.key.starts_with("XF86") || bind.key == "Super+Alt+L";
            Bind {
                title: bind.overlay_title.map(|title| Some(title.to_owned())),
                options: if locked {
                    "allow-when-locked=true".to_owned()
                } else {
                    String::new()
                },
                ..Bind::new(bind.key, action)
            }
        })
        .collect()
}

/// Render `triton/binds.kdl` as Triton ships it.
///
/// `Super+B` toggles the bar and `Super+V` opens clipboard history through
/// `triton msg`; `Super+Shift+V` toggles niri's floating window mode natively.
pub fn render_binds() -> String {
    render_binds_with(&Changes::default(), &Config::default())
}

/// Render `triton/binds.kdl` with the user's changes.
pub fn render_binds_with(changes: &Changes, config: &Config) -> String {
    let mut out = String::from(GENERATED_HEADER);
    out.push_str("binds {\n");
    out.push_str(&changes.lines(&shipped_binds(), config));
    out.push_str("}\n");
    // Alt+Tab is Triton's switcher, not niri's.
    out.push_str("recent-windows {\n    off\n}\n");
    out
}

/// Resolved board shortcuts rendered into `triton/binds.kdl`.
const BINDS: &[Shipped] = &[
    Shipped {
        key: "Super+X",
        overlay_title: Some("Triton: Power Menu"),
        action: Action::Spawn(&["triton", "msg", "panel", "power-menu"]),
    },
    Shipped {
        key: "Super+Space",
        overlay_title: Some("Triton: Launcher"),
        action: Action::Spawn(&["triton", "msg", "panel", "launcher"]),
    },
    Shipped {
        key: "Super+A",
        overlay_title: Some("Triton: Quick Settings"),
        action: Action::Spawn(&["triton", "msg", "panel", "quick-settings"]),
    },
    Shipped {
        key: "Super+N",
        overlay_title: Some("Triton: Notifications"),
        action: Action::Spawn(&["triton", "msg", "panel", "notifications"]),
    },
    Shipped {
        key: "Alt+Tab",
        overlay_title: Some("Triton: Switch Window"),
        action: Action::Spawn(&["triton", "msg", "switcher", "next"]),
    },
    Shipped {
        key: "Alt+Shift+Tab",
        overlay_title: Some("Triton: Previous Window"),
        action: Action::Spawn(&["triton", "msg", "switcher", "previous"]),
    },
    Shipped {
        key: "Alt+Grave",
        overlay_title: Some("Triton: Window of the Same App"),
        action: Action::Spawn(&["triton", "msg", "switcher", "same-app"]),
    },
    Shipped {
        key: "Super+Comma",
        overlay_title: Some("Triton: Settings"),
        action: Action::Spawn(&["triton", "msg", "settings"]),
    },
    Shipped {
        key: "Super+Alt+L",
        overlay_title: Some("Triton: Lock"),
        action: Action::Spawn(&["triton", "msg", "lock"]),
    },
    Shipped {
        key: "XF86AudioRaiseVolume",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "volume", "up"]),
    },
    Shipped {
        key: "XF86AudioLowerVolume",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "volume", "down"]),
    },
    Shipped {
        key: "XF86AudioMute",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "volume", "mute"]),
    },
    Shipped {
        key: "XF86AudioMicMute",
        overlay_title: Some("Triton: Mute Microphone"),
        action: Action::Spawn(&["triton", "msg", "mic-mute"]),
    },
    Shipped {
        key: "XF86MonBrightnessUp",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "brightness", "up"]),
    },
    Shipped {
        key: "XF86MonBrightnessDown",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "brightness", "down"]),
    },
    Shipped {
        key: "XF86AudioPlay",
        overlay_title: Some("Triton: Play or Pause"),
        action: Action::Spawn(&["triton", "msg", "media", "play-pause"]),
    },
    Shipped {
        key: "XF86AudioNext",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "media", "next"]),
    },
    Shipped {
        key: "XF86AudioPrev",
        overlay_title: None,
        action: Action::Spawn(&["triton", "msg", "media", "previous"]),
    },
    Shipped {
        key: "Super+B",
        overlay_title: Some("Triton: Toggle Bar"),
        action: Action::Spawn(&["triton", "msg", "bar", "toggle"]),
    },
    Shipped {
        key: "Super+V",
        overlay_title: Some("Triton: Clipboard History"),
        action: Action::Spawn(&["triton", "msg", "panel", "clipboard"]),
    },
    Shipped {
        key: "Super+Shift+W",
        overlay_title: Some("Triton: Wallpapers"),
        action: Action::Spawn(&["triton", "msg", "panel", "wallpapers"]),
    },
    Shipped {
        key: "Ctrl+Alt+Delete",
        overlay_title: Some("Triton: System Monitor"),
        action: Action::Spawn(&["triton", "msg", "monitor"]),
    },
    Shipped {
        key: "Alt+Shift+R",
        overlay_title: Some("Triton: Rename Workspace"),
        action: Action::Spawn(&["triton", "msg", "panel", "rename"]),
    },
    Shipped {
        key: "Super+Shift+V",
        overlay_title: None,
        action: Action::Niri("toggle-window-floating"),
    },
    // The list of all of these, in place of niri's.
    Shipped {
        key: "Super+Slash",
        overlay_title: Some("Triton: Keyboard Shortcuts"),
        action: Action::Spawn(&["triton", "msg", "panel", "shortcuts"]),
    },
];

/// One generated keybind line inside `binds { ... }`.
#[derive(Debug)]
struct Shipped {
    /// niri key syntax, e.g. `Super+Shift+V`.
    key: &'static str,
    /// Shown in niri's hotkey overlay (`Super+/`).
    overlay_title: Option<&'static str>,
    action: Action,
}

#[derive(Debug)]
enum Action {
    /// `spawn` with an argv, each element quoted.
    Spawn(&'static [&'static str]),
    /// A native niri action such as `toggle-window-floating`.
    Niri(&'static str),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bind that does not parse is a key that does nothing.
    #[test]
    fn every_default_bind_parses() {
        for bind in BINDS {
            if let Action::Spawn(["triton", args @ ..]) = bind.action {
                assert!(crate::parse_args(args.iter().copied()).is_ok(), "{args:?}");
            }
        }
    }
}
