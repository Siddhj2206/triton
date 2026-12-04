//! The pure half of the output and surface model: which outputs the app is
//! told about, which output a surface goes on, and how long a removed
//! surface lingers. The runtime and [`crate::HeadlessSession`] both call
//! these, so a hotplug test runs the code the real session runs.

use std::time::{Duration, Instant};

use super::app::{OutputInfo, SurfaceKind, SurfaceSpec};

/// Longest a removed surface lingers waiting for its exit (see [`SurfaceSpec::linger`]).
pub(crate) const MAX_LINGER: Duration = Duration::from_secs(3);

/// The outputs the app was last told about, sorted by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Outputs(Vec<OutputInfo>);

impl Outputs {
    pub(crate) fn list(&self) -> &[OutputInfo] {
        &self.0
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.0.iter().any(|o| o.name == name)
    }

    /// Take `next` as the outputs there are; `true` if the app must hear of
    /// it (they changed).
    pub(crate) fn replace(&mut self, mut next: Vec<OutputInfo>) -> bool {
        next.sort_by(|a, b| a.name.cmp(&b.name));
        if next == self.0 {
            return false;
        }
        self.0 = next;
        true
    }

    /// Add `output`, or update the one with its name.
    pub(crate) fn upsert(&mut self, output: OutputInfo) -> bool {
        let mut next = self.0.clone();
        match next.iter_mut().find(|o| o.name == output.name) {
            Some(existing) => *existing = output,
            None => next.push(output),
        }
        self.replace(next)
    }

    /// Drop the output called `name`.
    pub(crate) fn remove(&mut self, name: &str) -> bool {
        let next = self.0.iter().filter(|o| o.name != name).cloned().collect();
        self.replace(next)
    }
}

/// Where a surface goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement<O> {
    /// No output named: the compositor picks.
    Anywhere,
    /// On this output.
    On(O),
    /// Not made yet: the output it names is missing, or (a lock surface)
    /// every output already has one. It is never moved to another output:
    /// that would be a second bar, or for a lock surface a protocol error.
    Waits,
}

/// Where `spec` goes among `outputs` (name and handle), given which already
/// hold a lock surface: a named output only if it is there, and a lock
/// surface one to an output.
pub(crate) fn place<O: Clone>(
    spec: &SurfaceSpec,
    outputs: &[(String, O)],
    has_lock_surface: impl Fn(&O) -> bool,
) -> Placement<O> {
    let named = match spec.output.as_deref() {
        None => None,
        Some(name) => match outputs.iter().find(|(n, _)| n == name) {
            Some((_, output)) => Some(output.clone()),
            None => return Placement::Waits,
        },
    };
    if spec.kind != SurfaceKind::Lock {
        return named.map_or(Placement::Anywhere, Placement::On);
    }
    let free = match named {
        Some(output) => Some(output).filter(|o| !has_lock_surface(o)),
        None => outputs
            .iter()
            .map(|(_, o)| o)
            .find(|o| !has_lock_surface(o))
            .cloned(),
    };
    free.map_or(Placement::Waits, Placement::On)
}

/// Whether a surface the app no longer lists stays up to play its exit:
/// it asked to linger, it is on screen, something in it is still leaving,
/// and it has not been at it for [`MAX_LINGER`].
pub(crate) fn lingers(
    spec: &SurfaceSpec,
    configured: bool,
    exit_playing: bool,
    since: Instant,
    now: Instant,
) -> bool {
    spec.linger && configured && exit_playing && now.saturating_duration_since(since) < MAX_LINGER
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(output: Option<&str>) -> SurfaceSpec {
        SurfaceSpec {
            output: output.map(str::to_owned),
            ..SurfaceSpec::default()
        }
    }

    fn lock(output: Option<&str>) -> SurfaceSpec {
        SurfaceSpec {
            kind: SurfaceKind::Lock,
            ..layer(output)
        }
    }

    fn screens() -> Vec<(String, u8)> {
        vec![("DP-1".to_owned(), 1), ("eDP-1".to_owned(), 2)]
    }

    #[test]
    fn the_app_hears_of_outputs_only_when_they_change() {
        let mut outputs = Outputs::default();
        let a = OutputInfo::new("eDP-1", (1920, 1080));
        let b = OutputInfo::new("DP-1", (2560, 1440));
        assert!(outputs.replace(vec![a.clone(), b.clone()]));
        assert!(
            !outputs.replace(vec![b.clone(), a.clone()]),
            "order is not a change"
        );
        assert_eq!(outputs.list()[0].name, "DP-1");
        assert!(!outputs.upsert(a.clone()));
        assert!(outputs.upsert(OutputInfo::new("eDP-1", (1280, 800))));
        assert!(outputs.remove("DP-1"));
        assert!(!outputs.remove("DP-1"), "already gone");
        assert!(!outputs.contains("DP-1"));
        assert!(outputs.upsert(b), "a replug is a change");
    }

    #[test]
    fn a_surface_for_a_missing_output_waits_and_is_never_moved() {
        let none = |_: &u8| false;
        assert_eq!(place(&layer(None), &screens(), none), Placement::Anywhere);
        assert_eq!(
            place(&layer(Some("eDP-1")), &screens(), none),
            Placement::On(2)
        );
        assert_eq!(
            place(&layer(Some("HDMI-A-1")), &screens(), none),
            Placement::Waits
        );
        assert_eq!(place(&layer(Some("eDP-1")), &[], none), Placement::Waits);
    }

    #[test]
    fn lock_surfaces_go_one_to_an_output() {
        let taken = |o: &u8| *o == 1;
        assert_eq!(place(&lock(None), &screens(), taken), Placement::On(2));
        assert_eq!(
            place(&lock(Some("DP-1")), &screens(), taken),
            Placement::Waits
        );
        assert_eq!(place(&lock(None), &screens(), |_| true), Placement::Waits);
    }

    #[test]
    fn a_removed_surface_lingers_only_while_its_exit_plays() {
        let t = Instant::now();
        let spec = SurfaceSpec {
            linger: true,
            ..SurfaceSpec::default()
        };
        assert!(lingers(&spec, true, true, t, t));
        assert!(!lingers(&spec, true, false, t, t), "exit done");
        assert!(!lingers(&spec, false, true, t, t), "never shown");
        assert!(!lingers(&spec, true, true, t, t + MAX_LINGER), "gave up");
        assert!(!lingers(&layer(None), true, true, t, t), "did not ask");
    }
}
