//! Night light against a compositor made of just enough of one.

mod common;

use std::fs::File;
use std::io::Read;
use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;

use common::{Bus, WAIT, start};
use tokio::io::unix::AsyncFd;
use triton_services::{Command, Config};
use wayland_protocols_wlr::gamma_control::v1::server::{
    zwlr_gamma_control_manager_v1::{self, ZwlrGammaControlManagerV1},
    zwlr_gamma_control_v1::{self, ZwlrGammaControlV1},
};
use wayland_server::backend::ClientData;
use wayland_server::protocol::wl_output::WlOutput;
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New};

const SIZE: u32 = 8;

#[derive(Debug, PartialEq, Eq)]
enum Seen {
    /// The table a client set, read to its end.
    Gamma(Vec<u8>),
    Released,
}

struct Compositor(mpsc::Sender<Seen>);

struct Nobody;
impl ClientData for Nobody {}

macro_rules! global {
    ($interface:ty) => {
        impl GlobalDispatch<$interface, ()> for Compositor {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                resource: New<$interface>,
                (): &(),
                init: &mut DataInit<'_, Self>,
            ) {
                init.init(resource, ());
            }
        }
    };
}
global!(WlOutput);
global!(ZwlrGammaControlManagerV1);

impl Dispatch<WlOutput, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlOutput,
        _: <WlOutput as wayland_server::Resource>::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwlrGammaControlManagerV1, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwlrGammaControlManagerV1,
        request: zwlr_gamma_control_manager_v1::Request,
        (): &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwlr_gamma_control_manager_v1::Request::GetGammaControl { id, .. } = request {
            init.init(id, ()).gamma_size(SIZE);
        }
    }
}

impl Dispatch<ZwlrGammaControlV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwlrGammaControlV1,
        request: zwlr_gamma_control_v1::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let seen = match request {
            zwlr_gamma_control_v1::Request::SetGamma { fd } => {
                let mut bytes = Vec::new();
                File::from(fd).read_to_end(&mut bytes).expect("read ramp");
                Seen::Gamma(bytes)
            }
            zwlr_gamma_control_v1::Request::Destroy => Seen::Released,
            _ => return,
        };
        let _ = state.0.send(seen);
    }
}

/// Serve one client on `listener` until it leaves.
fn serve(listener: UnixListener, seen: mpsc::Sender<Seen>) {
    thread::spawn(move || {
        let mut display: Display<Compositor> = Display::new().expect("display");
        let mut handle = display.handle();
        handle.create_global::<Compositor, WlOutput, ()>(1, ());
        handle.create_global::<Compositor, ZwlrGammaControlManagerV1, ()>(1, ());
        let (stream, _) = listener.accept().expect("accept");
        handle
            .insert_client(stream, Arc::new(Nobody))
            .expect("client");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let fd = display.backend().poll_fd().try_clone_to_owned();
            // An `OwnedFd` cannot swap its descriptor, so this is sound.
            #[expect(deprecated)]
            let fd = AsyncFd::new(fd.expect("poll fd")).expect("watch");
            let mut state = Compositor(seen);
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

#[test]
fn switching_on_warms_the_output_and_off_releases_it() {
    let Some(bus) = Bus::start() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("wayland-test");
    let (tx, seen) = mpsc::channel();
    serve(UnixListener::bind(&socket).expect("bind"), tx);

    let (handle, mut events) = start(Config {
        wayland_socket: Some(socket),
        ..bus.config()
    });
    events.until("night light on offer", |s| s.night_light == Some(false));

    handle.send(Command::SetNightLight(true));
    events.until("night light on", |s| s.night_light == Some(true));
    let Ok(Seen::Gamma(ramp)) = seen.recv_timeout(WAIT) else {
        panic!("no gamma table");
    };
    assert_eq!(ramp.len(), SIZE as usize * 3 * 2);
    let top = |channel: usize| {
        let at = (SIZE as usize * (channel + 1) - 1) * 2;
        u16::from_ne_bytes([ramp[at], ramp[at + 1]])
    };
    assert!(top(0) > top(1) && top(1) > top(2), "red kept, blue cut");

    handle.send(Command::SetNightLight(false));
    events.until("night light off", |s| s.night_light == Some(false));
    assert_eq!(seen.recv_timeout(WAIT).ok(), Some(Seen::Released));
}
