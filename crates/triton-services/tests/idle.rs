//! Idle notification against a compositor made of just enough of one.

mod common;

use std::os::unix::net::UnixListener;
use std::time::Duration;

use common::compositor::{self, global};
use common::{Bus, start};
use triton_services::{Config, Event, Idle, IdleTimes};
use wayland_protocols::ext::idle_notify::v1::server::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::{self, ExtIdleNotifierV1},
};
use wayland_server::protocol::wl_seat::WlSeat;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle};

struct Compositor;

global!(Compositor, WlSeat);
global!(Compositor, ExtIdleNotifierV1);

impl Dispatch<WlSeat, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlSeat,
        _: <WlSeat as wayland_server::Resource>::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtIdleNotifierV1,
        request: ext_idle_notifier_v1::Request,
        (): &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let ext_idle_notifier_v1::Request::GetIdleNotification { id, timeout, .. } = request {
            let notification = init.init(id, ());
            // Whoever asked for the shorter wait is already idle, then back.
            if timeout == 1000 {
                notification.idled();
                notification.resumed();
            }
        }
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtIdleNotificationV1,
        _: ext_idle_notification_v1::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

#[test]
fn idling_and_coming_back_are_reported() {
    let Some(bus) = Bus::start() else { return };
    let socket = bus.dir.path().join("wayland-0");
    let listener = UnixListener::bind(&socket).expect("listen");
    compositor::serve(listener, Compositor, |handle| {
        handle.create_global::<Compositor, WlSeat, _>(1, ());
        handle.create_global::<Compositor, ExtIdleNotifierV1, _>(1, ());
    });
    let config = Config {
        wayland_socket: Some(socket),
        idle: Some(IdleTimes {
            dim: Duration::from_secs(1),
            off: Duration::from_secs(2),
            ..IdleTimes::default()
        }),
        ..bus.config()
    };
    let (_services, mut seen) = start(config);
    seen.until_event("coming back", |e| *e == Event::Idle(Idle::Active));
    assert!(seen.others.contains(&Event::Idle(Idle::Dim)));
    assert!(!seen.others.contains(&Event::Idle(Idle::Off)));
}
