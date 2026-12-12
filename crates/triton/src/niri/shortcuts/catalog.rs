use super::Category;

/// A discoverable action for the Settings Shortcuts UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionSpec {
    pub label: &'static str,
    pub action_kdl: &'static str,
    pub category: Category,
}

pub const TRITON_ACTIONS: &[ActionSpec] = &[
    ActionSpec {
        label: "Launcher",
        action_kdl: "spawn \"triton\" \"msg\" \"panel\" \"launcher\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Clipboard History",
        action_kdl: "spawn \"triton\" \"msg\" \"panel\" \"clipboard\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Quick Settings",
        action_kdl: "spawn \"triton\" \"msg\" \"panel\" \"quick-settings\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Power Menu",
        action_kdl: "spawn \"triton\" \"msg\" \"panel\" \"power-menu\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Notifications",
        action_kdl: "spawn \"triton\" \"msg\" \"panel\" \"notifications\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Settings",
        action_kdl: "spawn \"triton\" \"msg\" \"settings\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Wallpapers",
        action_kdl: "spawn \"triton\" \"msg\" \"panel\" \"wallpapers\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Toggle Bar",
        action_kdl: "spawn \"triton\" \"msg\" \"bar\" \"toggle\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Rename Workspace",
        action_kdl: "spawn \"triton\" \"msg\" \"panel\" \"rename\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Keyboard Shortcuts",
        action_kdl: "spawn \"triton\" \"msg\" \"panel\" \"shortcuts\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Switch Window",
        action_kdl: "spawn \"triton\" \"msg\" \"switcher\" \"next\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Previous Window",
        action_kdl: "spawn \"triton\" \"msg\" \"switcher\" \"previous\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Window of the Same App",
        action_kdl: "spawn \"triton\" \"msg\" \"switcher\" \"same-app\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "Lock Screen",
        action_kdl: "spawn \"triton\" \"msg\" \"lock\";",
        category: Category::Shell,
    },
    ActionSpec {
        label: "System Monitor",
        action_kdl: "spawn \"triton\" \"msg\" \"monitor\";",
        category: Category::Shell,
    },
];

pub const NIRI_ACTIONS: &[ActionSpec] = &[
    ActionSpec {
        label: "Toggle Overview",
        action_kdl: "toggle-overview;",
        category: Category::System,
    },
    ActionSpec {
        label: "Close Window",
        action_kdl: "close-window;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Maximize Column",
        action_kdl: "maximize-column;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Fullscreen Window",
        action_kdl: "fullscreen-window;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Expand Column to Available Width",
        action_kdl: "expand-column-to-available-width;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Toggle Window Floating",
        action_kdl: "toggle-window-floating;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Switch Focus Between Floating and Tiling",
        action_kdl: "switch-focus-between-floating-and-tiling;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Toggle Column Tabbed Display",
        action_kdl: "toggle-column-tabbed-display;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Center Column",
        action_kdl: "center-column;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Center Visible Columns",
        action_kdl: "center-visible-columns;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Switch Preset Column Width",
        action_kdl: "switch-preset-column-width;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Switch Preset Window Height",
        action_kdl: "switch-preset-window-height;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Reset Window Height",
        action_kdl: "reset-window-height;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Consume or Expel Window Left",
        action_kdl: "consume-or-expel-window-left;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Consume or Expel Window Right",
        action_kdl: "consume-or-expel-window-right;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Expel Window From Column",
        action_kdl: "expel-window-from-column;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Focus Column Left",
        action_kdl: "focus-column-left;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Focus Column Right",
        action_kdl: "focus-column-right;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Focus Window Up",
        action_kdl: "focus-window-up;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Focus Window Down",
        action_kdl: "focus-window-down;",
        category: Category::Windows,
    },
    ActionSpec {
        label: "Focus Workspace Up",
        action_kdl: "focus-workspace-up;",
        category: Category::Workspaces,
    },
    ActionSpec {
        label: "Focus Workspace Down",
        action_kdl: "focus-workspace-down;",
        category: Category::Workspaces,
    },
    ActionSpec {
        label: "Move Column to Workspace Up",
        action_kdl: "move-column-to-workspace-up;",
        category: Category::Workspaces,
    },
    ActionSpec {
        label: "Move Column to Workspace Down",
        action_kdl: "move-column-to-workspace-down;",
        category: Category::Workspaces,
    },
    ActionSpec {
        label: "Screenshot",
        action_kdl: "screenshot;",
        category: Category::Screenshots,
    },
    ActionSpec {
        label: "Screenshot Screen",
        action_kdl: "screenshot-screen;",
        category: Category::Screenshots,
    },
    ActionSpec {
        label: "Screenshot Window",
        action_kdl: "screenshot-window;",
        category: Category::Screenshots,
    },
    ActionSpec {
        label: "Power Off Monitors",
        action_kdl: "power-off-monitors;",
        category: Category::System,
    },
    ActionSpec {
        label: "Quit niri",
        action_kdl: "quit;",
        category: Category::System,
    },
];
