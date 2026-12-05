//! Night light, and each screen's colour profile calibration: gamma ramps
//! through `zwlr_gamma_control_manager_v1`. A screen's ramp is its profile's
//! curves, warmed while night light is on.
//!
//! The ramps last as long as the controls do, so dropping them (or the shell
//! dying) puts the screen back.

use std::collections::HashMap;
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

use crate::icc::Curves;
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

/// A gamma table of `size` steps a channel: red, then green, then blue,
/// through `curves` when the screen has them.
fn ramp(size: u32, white: [f64; 3], curves: Option<&Curves>) -> Vec<u8> {
    let last = f64::from(size.saturating_sub(1).max(1));
    (0..3)
        .flat_map(|ch| {
            (0..size).flat_map(move |step| {
                let x = f64::from(step) / last;
                let level = curves.map_or(x, |c| c.sample(ch, x));
                let value = (level * white[ch]).clamp(0.0, 1.0) * f64::from(u16::MAX);
                (value.round() as u16).to_ne_bytes()
            })
        })
        .collect()
}

fn table(size: u32, white: [f64; 3], curves: Option<&Curves>) -> io::Result<std::fs::File> {
    let mut file = tempfile::tempfile()?;
    file.write_all(&ramp(size, white, curves))?;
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
    /// The connector, such as `eDP-1`, once the output says.
    connector: Option<String>,
}

impl Output {
    fn release(&mut self) {
        if let Some(control) = self.control.take() {
            control.destroy();
        }
    }
}

impl Output {
    fn apply(&self, white: [f64; 3], curves: Option<&Curves>) {
        let (Some(control), true) = (&self.control, self.size > 0) else {
            return;
        };
        match table(self.size, white, curves) {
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
    /// Calibration by connector.
    profiles: HashMap<String, Curves>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            manager: None,
            outputs: Vec::new(),
            on: false,
            kelvin: DEFAULT_KELVIN,
            profiles: HashMap::new(),
        }
    }
}

impl State {
    fn white(&self) -> [f64; 3] {
        if self.on {
            white(self.kelvin)
        } else {
            [1.0; 3]
        }
    }

    fn curves(&self, output: &Output) -> Option<&Curves> {
        output.connector.as_ref().and_then(|c| self.profiles.get(c))
    }

    fn apply(&self, output: &Output) {
        output.apply(self.white(), self.curves(output));
    }

    fn set_temperature(&mut self, kelvin: u32) {
        self.kelvin = kelvin;
        if self.on {
            self.outputs.iter().for_each(|o| self.apply(o));
        }
    }

    /// Hold a control on each output with something to show, warmth or
    /// calibration, let the others go, and draw the ramps again.
    fn sync(&mut self, queue: &QueueHandle<Self>) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        for i in 0..self.outputs.len() {
            let wanted = self.on || self.curves(&self.outputs[i]).is_some();
            let output = &mut self.outputs[i];
            match (wanted, output.control.is_some()) {
                (true, false) => {
                    let control = manager.get_gamma_control(&output.proxy, queue, output.name);
                    output.control = Some(control);
                    output.size = 0;
                }
                (false, true) => output.release(),
                (true, true) => self.apply(&self.outputs[i]),
                (false, false) => {}
            }
        }
    }

    fn set(&mut self, on: bool, queue: &QueueHandle<Self>) {
        self.on = on;
        self.sync(queue);
    }

    /// Each screen's profile, by connector; screens left out have none.
    fn set_profiles(&mut self, profiles: Vec<(String, PathBuf)>, queue: &QueueHandle<Self>) {
        self.profiles = profiles
            .into_iter()
            .filter_map(|(connector, path)| {
                let curves = crate::icc::read(&path).and_then(|p| p.curves);
                if curves.is_none() {
                    debug!(path = %path.display(), "a profile without calibration");
                }
                Some((connector, curves?))
            })
            .collect();
        self.sync(queue);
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
                name,
                interface,
                version,
            } => {
                if interface == wl_output::WlOutput::interface().name {
                    // Four says the connector's name.
                    let proxy = registry.bind(name, version.min(4), queue, name);
                    state.outputs.push(Output {
                        name,
                        proxy,
                        control: None,
                        size: 0,
                        connector: None,
                    });
                } else if interface == ZwlrGammaControlManagerV1::interface().name {
                    state.manager = Some(registry.bind(name, 1, queue, ()));
                }
                state.sync(queue);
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
                let mine = state.outputs.iter_mut().find(|o| o.name == *name);
                if let Some(output) = mine.filter(|o| o.control.as_ref() == Some(control)) {
                    output.size = size;
                }
                if let Some(output) = state.outputs.iter().find(|o| o.name == *name) {
                    state.apply(output);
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

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        name: &u32,
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name: connector } = event
            && let Some(output) = state.outputs.iter_mut().find(|o| o.name == *name)
        {
            output.connector = Some(connector);
            state.sync(queue);
        }
    }
}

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
                        Command::SetColorProfiles(profiles) => state.set_profiles(profiles, &handle),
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
        let bytes = ramp(4, white(DEFAULT_KELVIN), None);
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

    #[test]
    fn a_calibrated_screen_takes_its_curves_under_the_warmth() {
        let profile = crate::icc::parse(&crate::icc::tests::profile()).expect("profile");
        let curves = profile.curves.expect("curves");
        let steps = |bytes: Vec<u8>| -> Vec<u16> {
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_ne_bytes(*b))
                .collect()
        };
        // Day: blue is halved at the top, the rest untouched.
        let day = steps(ramp(3, [1.0; 3], Some(&curves)));
        assert_eq!([day[2], day[5], day[8]], [65535, 65535, 32768]);
        // Night warms on top of it.
        let night = steps(ramp(3, white(DEFAULT_KELVIN), Some(&curves)));
        assert!(night[8] < day[8] && night[5] < day[5]);
    }
}
