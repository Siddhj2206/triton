//! What a panic does to a Triton process.
//!
//! A panic on the main thread unwinds out of `main` and the process exits
//! non-zero; systemd (or the shell, for the lock screen) starts it again. A
//! panic on any other thread aborts the whole process: a dead IPC, niri or
//! services thread would otherwise leave a shell that draws but whose
//! keybindings, workspaces or quick settings no longer work, which nothing
//! restarts. The exception is work that reads what others made (pictures),
//! run through [`contained`]: its panic is logged and counts as a failure.

use std::backtrace::Backtrace;
use std::cell::Cell;
use std::panic::{self, AssertUnwindSafe};
use std::thread;

use tracing::error;

thread_local! {
    /// Set while this thread runs inside [`contained`].
    static CONTAINED: Cell<bool> = const { Cell::new(false) };
}

/// Log every panic with its backtrace, then end the process unless the panic
/// is on the main thread (which unwinds) or [`contained`].
pub fn install_panic_hook() {
    panic::set_hook(Box::new(|info| {
        let current = thread::current();
        let name = current.name();
        let contained = CONTAINED.get();
        let backtrace = Backtrace::force_capture();
        error!(
            panic = %info,
            thread = name.unwrap_or("unnamed"),
            %backtrace,
            "panic in triton"
        );
        if aborts(name, contained) {
            error!("a worker thread panicked; ending the process so it starts whole");
            std::process::abort();
        }
    }));
}

/// Whether a panic on the thread called `thread` ends the process at once.
fn aborts(thread: Option<&str>, contained: bool) -> bool {
    !contained && thread != Some("main")
}

/// Run `work`, turning a panic in it into `None`. For decoding files and data
/// other programs made, where a decoder bug must not take the shell down.
pub(crate) fn contained<T>(work: impl FnOnce() -> T) -> Option<T> {
    let before = CONTAINED.replace(true);
    let result = panic::catch_unwind(AssertUnwindSafe(work));
    CONTAINED.set(before);
    result.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_worker_panic_that_is_not_contained_aborts() {
        assert!(!aborts(Some("main"), false));
        assert!(!aborts(Some("main"), true));
        assert!(aborts(Some("triton-ipc"), false));
        assert!(aborts(None, false));
        assert!(!aborts(Some("triton-picture"), true));
    }

    #[test]
    fn a_contained_panic_is_a_failure_and_the_flag_comes_back() {
        assert_eq!(contained(|| 2), Some(2));
        let failed: Option<()> = contained(|| panic!("bad picture"));
        assert_eq!(failed, None);
        assert!(!CONTAINED.get());
        let nested = contained(|| {
            let inner: Option<()> = contained(|| panic!("inner"));
            (inner, CONTAINED.get())
        });
        assert_eq!(nested, Some((None, true)));
    }
}
