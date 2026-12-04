//! Clipboard history against a compositor made of just enough of one.

use crate::common;

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixListener;
use std::sync::mpsc;
use std::thread;

use common::compositor::{self, global};
use common::{Bus, WAIT, start};
use triton_services::{ClipContent, Command, Config, Secret, SystemState};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::server::{
    zwp_virtual_keyboard_manager_v1::{self, ZwpVirtualKeyboardManagerV1},
    zwp_virtual_keyboard_v1::{self, ZwpVirtualKeyboardV1},
};
use wayland_protocols_wlr::data_control::v1::server::{
    zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::{self, ZwlrDataControlManagerV1},
    zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1},
};
use wayland_server::protocol::wl_seat::WlSeat;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, Resource};

/// What a client of ours pasted back to us, and what it typed.
struct Compositor(mpsc::Sender<String>, mpsc::Sender<(u32, u32)>);

global!(Compositor, ZwpVirtualKeyboardManagerV1);

impl Dispatch<ZwpVirtualKeyboardManagerV1, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpVirtualKeyboardManagerV1,
        request: zwp_virtual_keyboard_manager_v1::Request,
        (): &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_virtual_keyboard_manager_v1::Request::CreateVirtualKeyboard { id, .. } = request
        {
            init.init(id, ());
        }
    }
}

impl Dispatch<ZwpVirtualKeyboardV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpVirtualKeyboardV1,
        request: zwp_virtual_keyboard_v1::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwp_virtual_keyboard_v1::Request::Key {
            key, state: down, ..
        } = request
        {
            let _ = state.1.send((key, down));
        }
    }
}

global!(Compositor, WlSeat);
global!(Compositor, ZwlrDataControlManagerV1);

impl Dispatch<WlSeat, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlSeat,
        _: <WlSeat as Resource>::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlManagerV1, ()> for Compositor {
    fn request(
        _: &mut Self,
        client: &Client,
        _: &ZwlrDataControlManagerV1,
        request: zwlr_data_control_manager_v1::Request,
        (): &(),
        display: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwlr_data_control_manager_v1::Request::CreateDataSource { id } => {
                init.init(id, ());
            }
            // Something is already on the clipboard.
            zwlr_data_control_manager_v1::Request::GetDataDevice { id, .. } => {
                let device = init.init(id, ());
                let offer = client
                    .create_resource::<ZwlrDataControlOfferV1, _, Self>(display, 1, ())
                    .expect("offer");
                device.data_offer(&offer);
                offer.offer("text/html".to_owned());
                offer.offer("text/plain;charset=utf-8".to_owned());
                device.selection(Some(&offer));
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwlrDataControlOfferV1,
        request: zwlr_data_control_offer_v1::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwlr_data_control_offer_v1::Request::Receive { fd, .. } = request {
            File::from(fd)
                .write_all(b"from outside")
                .expect("hand over");
        }
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwlrDataControlDeviceV1,
        request: zwlr_data_control_device_v1::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        // Paste whatever was just offered.
        let zwlr_data_control_device_v1::Request::SetSelection {
            source: Some(source),
        } = request
        else {
            return;
        };
        let (mut reader, writer) = std::io::pipe().expect("pipe");
        source.send("text/plain;charset=utf-8".to_owned(), writer.as_fd());
        let pasted = state.0.clone();
        thread::spawn(move || {
            drop(writer);
            let mut text = String::new();
            reader.read_to_string(&mut text).expect("paste");
            let _ = pasted.send(text);
        });
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwlrDataControlSourceV1,
        _: zwlr_data_control_source_v1::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

fn texts(state: &SystemState) -> Vec<&str> {
    state
        .clipboard
        .iter()
        .flatten()
        .filter_map(|entry| match &entry.content {
            ClipContent::Text(text) => Some(&**text),
            _ => None,
        })
        .collect()
}

#[test]
fn copies_are_kept_offered_again_and_forgotten() {
    let Some(bus) = Bus::start() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("wayland-test");
    let (tx, pasted) = mpsc::channel();
    let (keys, typed) = mpsc::channel();
    let listener = UnixListener::bind(&socket).expect("bind");
    compositor::serve(listener, Compositor(tx, keys), |display| {
        display.create_global::<Compositor, WlSeat, ()>(1, ());
        display.create_global::<Compositor, ZwlrDataControlManagerV1, ()>(1, ());
        display.create_global::<Compositor, ZwpVirtualKeyboardManagerV1, ()>(1, ());
    });
    let (handle, mut events) = start(Config {
        wayland_socket: Some(socket),
        ..bus.config()
    });
    events.until("the selection kept", |s| texts(s) == ["from outside"]);

    handle.send(Command::CopyText(Secret::new("from the shell")));
    events.until("our own text first", |s| {
        texts(s) == ["from the shell", "from outside"]
    });
    assert_eq!(pasted.recv_timeout(WAIT).as_deref(), Ok("from the shell"));

    let entries = events.state.clipboard.clone().unwrap_or_default();
    handle.send(Command::CopyClip(entries[1].id));
    events.until("moved to the front", |s| {
        texts(s) == ["from outside", "from the shell"]
    });
    assert_eq!(pasted.recv_timeout(WAIT).as_deref(), Ok("from outside"));

    handle.send(Command::PasteKeys { terminal: false });
    let strokes: Vec<(u32, u32)> = (0..4)
        .filter_map(|_| typed.recv_timeout(WAIT).ok())
        .collect();
    assert_eq!(strokes, [(29, 1), (47, 1), (47, 0), (29, 0)], "Ctrl+V");

    handle.send(Command::PinClip(entries[1].id, true));
    handle.send(Command::ClearClipboard);
    events.until("only the pin left", |s| texts(s) == ["from outside"]);
}
