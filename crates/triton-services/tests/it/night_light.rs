//! Night light against a compositor made of just enough of one.

use crate::common;

use std::fs::File;
use std::io::Read;
use std::os::unix::net::UnixListener;
use std::sync::mpsc;

use common::compositor::{self, global};
use common::{Bus, WAIT, start};
use triton_services::{Command, Config};
use wayland_protocols_wlr::gamma_control::v1::server::{
    zwlr_gamma_control_manager_v1::{self, ZwlrGammaControlManagerV1},
    zwlr_gamma_control_v1::{self, ZwlrGammaControlV1},
};
use wayland_server::protocol::wl_output::WlOutput;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle};

const SIZE: u32 = 8;

#[derive(Debug, PartialEq, Eq)]
enum Seen {
    /// The table a client set, read to its end.
    Gamma(Vec<u8>),
    Released,
}

struct Compositor(mpsc::Sender<Seen>);

global!(Compositor, WlOutput);
global!(Compositor, ZwlrGammaControlManagerV1);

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

#[test]
fn switching_on_warms_the_output_and_off_releases_it() {
    let Some(bus) = Bus::start() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("wayland-test");
    let (tx, seen) = mpsc::channel();
    let listener = UnixListener::bind(&socket).expect("bind");
    compositor::serve(listener, Compositor(tx), |display| {
        display.create_global::<Compositor, WlOutput, ()>(1, ());
        display.create_global::<Compositor, ZwlrGammaControlManagerV1, ()>(1, ());
    });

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
