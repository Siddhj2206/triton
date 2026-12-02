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
