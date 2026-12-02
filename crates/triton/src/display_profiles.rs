//! How the screens were last arranged for each set of screens, kept in
//! `display-profiles.kdl` beside Triton's settings. When a set connects again,
//! its arrangement comes back, as GNOME's `monitors.xml` does.

use std::path::{Path, PathBuf};

use kdl::{KdlDocument, KdlEntry, KdlNode, KdlValue};
use tracing::warn;

use crate::displays::{Display, Mode, Setup, Transform};

/// One arrangement: each screen by the name its `output` block goes by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub screens: Vec<(String, Setup)>,
}

impl Profile {
    /// The screens it is for, sorted.
    pub fn set(&self) -> Vec<String> {
        let mut names: Vec<String> = self.screens.iter().map(|(n, _)| n.clone()).collect();
        names.sort();
        names
    }
}

/// The screens connected, by the names their `output` blocks go by, sorted.
pub fn set_of(displays: &[Display]) -> Vec<String> {
    let mut names: Vec<String> = displays.iter().map(Display::config_name).collect();
    names.sort();
    names
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profiles {
    pub profiles: Vec<Profile>,
    file: Option<PathBuf>,
}

impl Profiles {
    /// The arrangements kept in `file`, none when there is no file yet, and
    /// `None` when the file is there but cannot be read: writing it again
    /// would lose every arrangement in it.
    pub fn load(file: PathBuf) -> Option<Self> {
        let profiles = match std::fs::read_to_string(&file) {
            Ok(text) => match text.parse::<KdlDocument>() {
                Ok(doc) => read(&doc),
                Err(err) => {
                    warn!(%err, path = %file.display(), "the display arrangements do not parse");
                    return None;
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(err) => {
                warn!(%err, path = %file.display(), "cannot read the display arrangements");
                return None;
            }
        };
        Some(Self {
            profiles,
            file: Some(file),
        })
    }

    /// Where they are written down, if anywhere.
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// The file's contents.
    pub fn render(&self) -> String {
        render(&self.profiles)
    }

    /// Keep `displays` as the arrangement for the screens they are.
    pub fn remember(&mut self, displays: &[Display]) {
        let profile = Profile {
            screens: displays
                .iter()
                .map(|d| (d.config_name(), d.setup))
                .collect(),
        };
        let set = profile.set();
        self.profiles.retain(|p| p.set() != set);
        self.profiles.push(profile);
    }

    pub fn forget(&mut self, at: usize) {
        if at < self.profiles.len() {
            self.profiles.remove(at);
        }
    }

    /// `displays` arranged as they were last kept, if this set of screens
    /// has been arranged before and each can still take its mode.
    pub fn for_screens(&self, displays: &[Display]) -> Option<Vec<Display>> {
        let set = set_of(displays);
        let profile = self.profiles.iter().find(|p| p.set() == set)?;
        let mut arranged = displays.to_vec();
        for display in &mut arranged {
            let name = display.config_name();
            let (_, setup) = profile.screens.iter().find(|(n, _)| *n == name)?;
            if setup.on && !display.modes.contains(&setup.mode) {
                return None;
            }
            display.setup = *setup;
        }
        // At least one screen stays on.
        arranged.iter().any(|d| d.setup.on).then_some(arranged)
    }
}

/// Where the arrangements are kept, beside `prefs_file`.
pub fn file_beside(prefs_file: &Path) -> Option<PathBuf> {
    Some(prefs_file.parent()?.join("display-profiles.kdl"))
}

fn render(profiles: &[Profile]) -> String {
    let mut doc = KdlDocument::new();
    for profile in profiles {
        let mut node = KdlNode::new("profile");
        let children = node.ensure_children();
        for (name, setup) in &profile.screens {
            let mut screen = KdlNode::new("output");
            screen.push(KdlEntry::new(name.clone()));
            let number = |n: i64| KdlEntry::new(KdlValue::Integer(i128::from(n)));
            for (key, value) in [
                ("on", KdlEntry::new(setup.on)),
                ("width", number(setup.mode.width.into())),
                ("height", number(setup.mode.height.into())),
                ("refresh", number(setup.mode.refresh.into())),
                ("scale", number(setup.scale.into())),
                ("transform", KdlEntry::new(setup.transform.config())),
                ("x", number(setup.x.into())),
                ("y", number(setup.y.into())),
                ("vrr", KdlEntry::new(setup.vrr)),
            ] {
                let mut entry = value;
                entry.set_name(Some(key));
                screen.push(entry);
            }
            children.nodes_mut().push(screen);
        }
        doc.nodes_mut().push(node);
    }
    doc.autoformat();
    doc.to_string()
}

fn read(doc: &KdlDocument) -> Vec<Profile> {
    doc.nodes()
        .iter()
        .filter(|node| node.name().value() == "profile")
        .filter_map(|node| {
            let screens: Option<Vec<(String, Setup)>> = node
                .children()?
                .nodes()
                .iter()
                .filter(|n| n.name().value() == "output")
                .map(|n| {
                    let int = |key| n.get(key).and_then(KdlValue::as_integer);
                    let unsigned = |key| int(key).and_then(|v| u32::try_from(v).ok());
                    let signed = |key| int(key).and_then(|v| i32::try_from(v).ok());
                    let transform = n.get("transform").and_then(KdlValue::as_string)?;
                    let setup = Setup {
                        on: n.get("on").and_then(KdlValue::as_bool)?,
                        mode: Mode {
                            width: unsigned("width")?,
                            height: unsigned("height")?,
                            refresh: unsigned("refresh")?,
                        },
                        scale: unsigned("scale")?,
                        transform: Transform::from_config(transform)?,
                        x: signed("x")?,
                        y: signed("y")?,
                        vrr: n.get("vrr").and_then(KdlValue::as_bool).unwrap_or(false),
                    };
                    Some((n.get(0)?.as_string()?.to_owned(), setup))
                })
                .collect();
            screens
                .filter(|s| !s.is_empty())
                .map(|screens| Profile { screens })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::displays::fake;

    #[test]
    fn an_arrangement_comes_back_for_the_same_screens() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("display-profiles.kdl");
        let mut displays = fake();
        displays[1].setup.x = -1920;
        displays[0].setup.on = false;
        let load = || Profiles::load(file.clone()).expect("readable");
        assert!(load().for_screens(&displays).is_none());
        let mut profiles = load();
        profiles.remember(&displays);
        std::fs::write(&file, profiles.render()).expect("write");

        let loaded = load();
        assert_eq!(loaded.profiles, profiles.profiles, "read back as written");
        let arranged = loaded.for_screens(&fake()).expect("known screens");
        assert_eq!(arranged, displays);

        // Another set of screens is another arrangement.
        assert!(loaded.for_screens(&fake()[..1]).is_none());
        profiles.forget(0);
        std::fs::write(&file, profiles.render()).expect("write");
        assert!(load().profiles.is_empty());
    }

    #[test]
    fn a_file_that_does_not_parse_is_not_taken_for_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("display-profiles.kdl");
        std::fs::write(&file, "profile {{{").expect("write");
        assert!(Profiles::load(file.clone()).is_none());
        std::fs::remove_file(&file).expect("remove");
        assert_eq!(Profiles::load(file).map(|p| p.profiles), Some(Vec::new()));
    }

    #[test]
    fn a_mode_the_screen_no_longer_has_is_not_forced_on_it() {
        let mut displays = fake();
        displays[0].setup.mode.refresh = 1;
        let profiles = Profiles {
            profiles: vec![Profile {
                screens: displays
                    .iter()
                    .map(|d| (d.config_name(), d.setup))
                    .collect(),
            }],
            file: None,
        };
        assert!(profiles.for_screens(&fake()).is_none());
    }
}
