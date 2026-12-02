//! Everything that talks to niri.
//!
//! - [`ipc`]: the socket: the event stream in, actions out.
//! - [`owned`]: the files Triton owns under `<niri config>/triton/`, the
//!   include in `config.kdl` and the writes that check with `niri validate`.
//! - [`files`]: reading the user's config as niri does, includes and all.
//! - [`input`], [`layout`], [`shortcuts`]: what the user's files and Triton's
//!   own say about input, windows and keys.
//! - [`binds`], [`rules`], [`outputs`]: the owned files rendered from the
//!   shipped shortcuts, the shell's look and the screens.

pub mod binds;
pub(crate) mod files;
pub mod input;
pub mod ipc;
pub mod layout;
pub(crate) mod outputs;
pub mod owned;
pub mod rules;
pub mod shortcuts;

use std::path::Path;

/// What niri's config says, as Settings shows it: read together, off the
/// event loop, in order with Triton's own writes to it.
#[derive(Debug)]
pub struct NiriFiles {
    pub input: input::Input,
    /// The system's keyboard layout, for when niri names none.
    pub system_layout: crate::keyboard::System,
    pub binds: shortcuts::Config,
    pub changes: shortcuts::Changes,
    pub layout: layout::Layout,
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
            changes: owned::read_changes(dir),
            layout: layout::Layout::read(dir),
            cursor: owned::read_cursor(dir),
        }
    }
}
