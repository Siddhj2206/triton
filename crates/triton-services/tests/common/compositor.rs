//! Just enough of a compositor to test the Wayland services against.

// Each test binary uses only part of this.
#![allow(
    dead_code,
    unused_macros,
    unused_imports,
    reason = "each test binary uses only part of this"
)]

use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::thread;

use tokio::io::unix::AsyncFd;
use wayland_server::backend::ClientData;
use wayland_server::{Display, DisplayHandle};

struct Nobody;
impl ClientData for Nobody {}

/// A global that needs no more than to exist.
macro_rules! global {
    ($state:ty, $interface:ty) => {
        impl wayland_server::GlobalDispatch<$interface, ()> for $state {
            fn bind(
                _: &mut Self,
                _: &wayland_server::DisplayHandle,
                _: &wayland_server::Client,
                resource: wayland_server::New<$interface>,
                (): &(),
                init: &mut wayland_server::DataInit<'_, Self>,
            ) {
                init.init(resource, ());
            }
        }
    };
}
pub(crate) use global;

/// Serve every client of `listener`; each service connects on its own.
pub fn serve<S: Send + 'static>(
    listener: UnixListener,
    mut state: S,
    globals: impl FnOnce(&DisplayHandle) + Send + 'static,
) {
    thread::spawn(move || {
        let mut display: Display<S> = Display::new().expect("display");
        let mut handle = display.handle();
        globals(&handle);
        thread::spawn(move || {
            while let Ok((stream, _)) = listener.accept() {
                if handle.insert_client(stream, Arc::new(Nobody)).is_err() {
                    break;
                }
            }
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let fd = display.backend().poll_fd().try_clone_to_owned();
            #[expect(
                deprecated,
                reason = "an OwnedFd cannot swap its descriptor, so this is sound"
            )]
            let fd = AsyncFd::new(fd.expect("poll fd")).expect("watch");
            while let Ok(mut ready) = fd.readable().await {
                let served = display.dispatch_clients(&mut state);
                if served.is_err() || display.flush_clients().is_err() {
                    break;
                }
                ready.clear_ready();
            }
        });
    });
}
