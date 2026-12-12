//! Locking and signing in: the lock screen, the process that keeps it
//! running, the login screen, and what they share.

pub(crate) mod face;
pub mod greeter;
pub mod installer;
pub mod lock;
pub mod locker;
pub mod oobe;
pub(crate) mod passwd;
pub mod ready;
pub(crate) mod setup;

use triton_engine::{
    OutputInfo, SurfaceAnchor, SurfaceKeyboard, SurfaceLayer, SurfaceSize, SurfaceSpec,
};

/// Retain surface IDs and the first display's keyboard focus across hotplug.
#[derive(Default)]
struct OutputList {
    entries: Vec<(u32, String)>,
    next_id: u32,
}

impl OutputList {
    fn reconcile(&mut self, outputs: &[OutputInfo]) {
        self.entries
            .retain(|(_, name)| outputs.iter().any(|o| o.name == *name));
        for output in outputs {
            if self.entries.iter().all(|(_, name)| *name != output.name) {
                self.entries.push((self.next_id, output.name.clone()));
                self.next_id += 1;
            }
        }
    }

    fn primary(&self) -> Option<u32> {
        self.entries.first().map(|&(id, _)| id)
    }

    /// Fullscreen layer-shell specs across all outputs: first output takes
    /// exclusive keyboard focus, secondary outputs render the matching backdrop.
    fn surface_specs(&self, namespace: &str) -> Vec<(u32, SurfaceSpec)> {
        self.entries
            .iter()
            .enumerate()
            .map(|(index, (id, name))| {
                let spec = SurfaceSpec {
                    layer: SurfaceLayer::Top,
                    anchor: SurfaceAnchor::TOP
                        | SurfaceAnchor::BOTTOM
                        | SurfaceAnchor::LEFT
                        | SurfaceAnchor::RIGHT,
                    sizing: SurfaceSize::Stretch,
                    keyboard: if index == 0 {
                        SurfaceKeyboard::Exclusive
                    } else {
                        SurfaceKeyboard::None
                    },
                    namespace: namespace.to_owned(),
                    exclusive_zone: -1,
                    shaped_input: false,
                    output: Some(name.clone()),
                    ..SurfaceSpec::default()
                };
                (*id, spec)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotplug_keeps_ids_and_promotes_the_next_display() {
        let mut outputs = OutputList::default();
        let panel = OutputInfo::new("panel", (1280, 720));
        let desk = OutputInfo::new("desk", (1920, 1080));
        outputs.reconcile(&[panel.clone(), desk.clone()]);
        outputs.reconcile(&[desk.clone(), panel.clone()]);
        assert_eq!(outputs.primary(), Some(0));
        outputs.reconcile(std::slice::from_ref(&desk));
        assert_eq!(outputs.primary(), Some(1));
        outputs.reconcile(&[panel, desk]);
        let specs = outputs.surface_specs("test");
        assert_eq!(specs[0].0, 1);
        assert_eq!(specs[0].1.keyboard, SurfaceKeyboard::Exclusive);
        assert_eq!(specs[1].0, 2);
        assert_eq!(specs[1].1.keyboard, SurfaceKeyboard::None);
    }
}
