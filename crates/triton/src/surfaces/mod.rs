//! The layer-shell surfaces the shell draws: the bar, its panels, the
//! notifications, the OSD, previews, the switcher and the screenshot tool.

pub mod bar;
pub mod bar_layout;
pub(crate) mod display_label;
pub(crate) mod notifications;
pub(crate) mod osd;
pub mod panel;
pub(crate) mod preview;
pub(crate) mod screenshot;
pub mod switcher;
