//! Night light: warmer gamma ramps on every output, through
//! `zwlr_gamma_control_manager_v1`.
//!
//! The ramps last as long as the controls do, so dropping them (or the shell
//! dying) puts the screen back.

use std::io::{self, Seek, SeekFrom, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use tokio::sync::mpsc;
use tracing::{debug, warn};
use wayland_client::protocol::{wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols_wlr::gamma_control::v1::client::{
    zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1,
    zwlr_gamma_control_v1::{self, ZwlrGammaControlV1},
};

use crate::model::{Command, Update};
use crate::runtime::{Sink, drain_latest};
use crate::wire::{Failure, Wire};

/// The warmth until told otherwise, in kelvin.
const DEFAULT_KELVIN: u32 = 4000;

/// Red, green and blue of a black body at `kelvin`, up to daylight (Tanner
/// Helland's fit).
fn white(kelvin: u32) -> [f64; 3] {
    let hundreds = f64::from(kelvin.clamp(1000, 6500)) / 100.0;
    let share = |value: f64| (value / 255.0).clamp(0.0, 1.0);
    let green = 99.470_802_586_1 * hundreds.ln() - 161.119_568_166_1;
    let blue = if hundreds <= 19.0 {
        0.0
    } else {
        138.517_731_223_1 * (hundreds - 10.0).ln() - 305.044_792_730_7
    };
    [1.0, share(green), share(blue)]
}

/// Where the compositor listens, by the usual environment variables.
#[must_use]
pub fn wayland_socket_from_env() -> Option<PathBuf> {
    let display = PathBuf::from(std::env::var_os("WAYLAND_DISPLAY")?);
    if display.is_absolute() {
        return Some(display);
    }
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(display))
}

/// A gamma table of `size` steps a channel: red, then green, then blue.
fn ramp(size: u32, white: [f64; 3]) -> Vec<u8> {
    let last = f64::from(size.saturating_sub(1).max(1));
    white
        .iter()
        .flat_map(|share| {
            (0..size).flat_map(move |step| {
                let value = f64::from(step) / last * share * f64::from(u16::MAX);
                (value.round() as u16).to_ne_bytes()
            })
        })
        .collect()
}

fn table(size: u32, kelvin: u32) -> io::Result<std::fs::File> {
    let mut file = tempfile::tempfile()?;
    file.write_all(&ramp(size, white(kelvin)))?;
    // The compositor reads from where the file stands.
    file.seek(SeekFrom::Start(0))?;
    Ok(file)
}

struct Output {
    /// The registry name, which outlives the proxy in removal events.
    name: u32,
    proxy: wl_output::WlOutput,
    control: Option<ZwlrGammaControlV1>,
    /// The table size the control asked for.
    size: u32,
}

impl Output {
    fn release(&mut self) {
        if let Some(control) = self.control.take() {
            control.destroy();
        }
    }
}

impl Output {
    fn apply(&self, kelvin: u32) {
        let (Some(control), true) = (&self.control, self.size > 0) else {
            return;
        };
        match table(self.size, kelvin) {
            Ok(file) => control.set_gamma(file.as_fd()),
            Err(err) => warn!(%err, "no room for a gamma table"),
        }
    }
}

struct State {
    manager: Option<ZwlrGammaControlManagerV1>,
    outputs: Vec<Output>,
    on: bool,
    kelvin: u32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            manager: None,
            outputs: Vec::new(),
            on: false,
            kelvin: DEFAULT_KELVIN,
        }
    }
}

impl State {
    fn set_temperature(&mut self, kelvin: u32) {
        self.kelvin = kelvin;
        self.outputs.iter().for_each(|o| o.apply(kelvin));
    }

    /// Take a control for every output that lacks one.
    fn warm(&mut self, queue: &QueueHandle<Self>) {
        let (true, Some(manager)) = (self.on, &self.manager) else {
            return;
        };
        for output in self.outputs.iter_mut().filter(|o| o.control.is_none()) {
            let control = manager.get_gamma_control(&output.proxy, queue, output.name);
            output.control = Some(control);
        }
    }

    fn set(&mut self, on: bool, queue: &QueueHandle<Self>) {
        self.on = on;
        if on {
            self.warm(queue);
        } else {
            self.outputs.iter_mut().for_each(Output::release);
        }
    }

    fn report(&self) -> Option<bool> {
        self.manager.as_ref().map(|_| self.on)
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name, interface, ..
            } => {
                if interface == wl_output::WlOutput::interface().name {
                    let proxy = registry.bind(name, 1, queue, ());
                    state.outputs.push(Output {
                        name,
                        proxy,
                        control: None,
                        size: 0,
                    });
                } else if interface == ZwlrGammaControlManagerV1::interface().name {
                    state.manager = Some(registry.bind(name, 1, queue, ()));
                }
                state.warm(queue);
            }
            wl_registry::Event::GlobalRemove { name } => {
                for output in state.outputs.iter_mut().filter(|o| o.name == name) {
                    output.release();
                }
                state.outputs.retain(|o| o.name != name);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrGammaControlV1, u32> for State {
    fn event(
        state: &mut Self,
        control: &ZwlrGammaControlV1,
        event: zwlr_gamma_control_v1::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_gamma_control_v1::Event::GammaSize { size } => {
                let kelvin = state.kelvin;
                let mine = state.outputs.iter_mut().find(|o| o.name == *name);
                if let Some(output) = mine.filter(|o| o.control.as_ref() == Some(control)) {
                    output.size = size;
                    output.apply(kelvin);
                }
            }
            // Another client holds it, or the output cannot do it.
            zwlr_gamma_control_v1::Event::Failed => {
                warn!("gamma control refused");
                for output in state.outputs.iter_mut().filter(|o| o.name == *name) {
                    output.release();
                }
                // With nothing warmed, the switch must not claim to be on.
                if state.outputs.iter().all(|o| o.control.is_none()) {
                    state.on = false;
                }
            }
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(State: ignore wl_output::WlOutput);
wayland_client::delegate_noop!(State: ZwlrGammaControlManagerV1);

pub(crate) async fn run(socket: PathBuf, commands: mpsc::Receiver<Command>, sink: Sink) {
    if let Err(err) = serve(&socket, commands, &sink).await {
        debug!(%err, "night light unavailable");
    }
    sink.update(Update::NightLight(None));
}

async fn serve(
    socket: &Path,
    mut commands: mpsc::Receiver<Command>,
    sink: &Sink,
) -> Result<(), Failure> {
    let mut wire: Wire<State> = Wire::connect(socket)?;
    let handle = wire.handle();
    let mut state = State::default();
    let mut told = None;
    loop {
        wire.settle(&mut state)?;
        if state.report() != told {
            told = state.report();
            sink.update(Update::NightLight(told));
        }
        tokio::select! {
            read = wire.read() => read?,
            command = commands.recv() => {
                let Some(first) = command else { return Ok(()) };
                // A temperature drag becomes one ramp.
                for command in drain_latest(first, &mut commands) {
                    match command {
                        Command::SetNightLight(on) => state.set(on, &handle),
                        Command::SetNightLightTemperature(kelvin) => state.set_temperature(kelvin),
                        _ => {}
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ramp_runs_from_black_to_the_warm_white() {
        let bytes = ramp(4, white(DEFAULT_KELVIN));
        let steps: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_ne_bytes(*b))
            .collect();
        assert_eq!(steps.len(), 12);
        assert_eq!([steps[0], steps[4], steps[8]], [0, 0, 0]);
        assert_eq!([steps[3], steps[7], steps[11]], [65535, 52895, 42683]);
    }
}
