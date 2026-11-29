//! Print what the real services report for a few seconds. Sends no commands,
//! so it only reads: `cargo run -p triton-services --example probe`.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use triton_services::{Config, Event, SystemState};

fn main() -> std::io::Result<()> {
    let (tx, rx) = mpsc::channel();
    // Reading only: never claim the notification name on a real session.
    let config = Config {
        serve_notifications: false,
        polkit: None,
        idle: None,
        // Binding to the compositor changes nothing until a command.
        wayland_socket: triton_services::wayland_socket_from_env(),
        ..Config::default()
    };
    let _services = triton_services::spawn(config, move |event| {
        let _ = tx.send(event);
    })?;
    let mut state = SystemState::default();
    let deadline = Instant::now() + Duration::from_secs(4);
    while let Ok(event) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        if let Event::Update(update) = event {
            state.apply(update);
        }
    }
    println!("{state:#?}");
    Ok(())
}
