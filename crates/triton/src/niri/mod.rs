//! Everything that talks to niri.
//!
//! - [`ipc`]: the socket: the event stream in, actions out.
//! - [`owned`]: the 4 files Triton owns under `<niri config>/triton/`
//!   (`theme.kdl`, `binds.kdl`, `window-rules.kdl`, `settings.kdl`), the
//!   includes in `config.kdl`, and the writes that check with `niri validate`.
//! - [`files`]: reading the user's config as niri does, includes and all.
//! - [`input`], [`layout`], [`shortcuts`], [`window_rules`]: what the user's
//!   files and Triton's own say about input, layout, keys, and window rules.
//! - [`binds`], [`rules`], [`outputs`]: default binds, theme rendering, and
//!   output blocks.

pub mod binds;
pub(crate) mod files;
pub mod input;
pub mod ipc;
pub mod layout;
pub(crate) mod outputs;
pub mod owned;
pub mod rules;
pub mod shortcuts;
pub mod window_rules;

use std::path::Path;

/// What niri's config says, as Settings shows it: read together, off the
/// event loop, in order with Triton's own writes to it.
#[derive(Debug)]
pub struct NiriFiles {
    pub input: input::Input,
    /// The system's keyboard layout, for when niri names none.
    pub system_layout: crate::keyboard::System,
    /// External binds before/after `triton/binds.kdl`.
    pub binds: shortcuts::Config,
    /// Direct binds stored in `triton/binds.kdl`.
    pub triton_binds: Vec<shortcuts::Bind>,
    pub layout: layout::Layout,
    pub window_rules: window_rules::WindowRulesConfig,
    /// The cursor theme and size.
    pub cursor: (String, u8),
}

impl NiriFiles {
    /// Read the config in `dir`, with its includes.
    pub fn read(dir: &Path) -> Self {
        Self {
            input: input::Input::read(dir),
            system_layout: crate::keyboard::System::read(),
            binds: shortcuts::Config::read(dir),
            triton_binds: owned::read_binds(dir),
            layout: layout::Layout::read(dir),
            window_rules: window_rules::WindowRulesConfig::read(dir),
            cursor: owned::read_cursor(dir),
        }
    }
}
