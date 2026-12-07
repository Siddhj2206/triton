//! Locking and signing in: the lock screen, the process that keeps it
//! running, the login screen, and what they share.

pub(crate) mod face;
pub mod greeter;
pub mod installer;
pub mod lock;
pub mod locker;
pub mod oobe;
pub(crate) mod passwd;
pub mod ready;
pub(crate) mod setup;
pub(crate) mod signin;
