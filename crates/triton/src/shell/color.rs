//! Each screen's colour profile: kept beside the settings as one
//! `connector<TAB>path` line a screen, and handed to the gamma service,
//! which applies the profile's calibration.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use triton_engine::AppCommand;
use triton_services::Command;

use super::events::redraw;
use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::util::fs_util;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// What `file` holds; lines that do not read are skipped.
pub(crate) fn load(text: &str) -> BTreeMap<String, PathBuf> {
    text.lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(screen, path)| (screen.trim().to_owned(), PathBuf::from(path.trim())))
        .filter(|(screen, path)| !screen.is_empty() && path.is_absolute())
        .collect()
}

fn text(profiles: &BTreeMap<String, PathBuf>) -> String {
    profiles
        .iter()
        .map(|(screen, path)| format!("{screen}\t{}\n", path.display()))
        .collect()
}

impl TritonShell {
    /// Read the profiles kept in `file`, and keep them there from now on.
    pub fn set_color_profiles_file(&mut self, file: PathBuf) {
        self.state.color_profiles = std::fs::read_to_string(&file)
            .map(|held| load(&held))
            .unwrap_or_default();
        self.files.color_profiles = Some(file);
    }

    fn tell_profiles(&mut self) {
        let profiles = self.state.color_profiles.clone().into_iter().collect();
        self.tell(Command::SetColorProfiles(profiles));
    }

    /// Apply them, once the services are up.
    pub fn follow_color_profiles(&mut self) {
        if !self.state.color_profiles.is_empty() {
            self.tell_profiles();
        }
    }

    /// The profiles on offer, as the Displays page opens.
    pub(super) fn read_color_profiles(&mut self) {
        self.state.catalog.icc_profiles =
            triton_services::icc::display_profiles(&triton_services::icc::folders())
                .into_iter()
                .map(|(path, profile)| {
                    let name = if profile.description.is_empty() {
                        path.file_stem()
                            .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
                    } else {
                        profile.description
                    };
                    (path, name, profile.curves.is_some())
                })
                .collect();
    }

    pub(super) fn set_color_profile(
        &mut self,
        screen: String,
        profile: Option<PathBuf>,
        _now: Instant,
    ) -> Commands {
        if let Some(open) = &mut self.state.settings {
            open.list = None;
        }
        let before = self.state.color_profiles.clone();
        match profile {
            Some(path) => self.state.color_profiles.insert(screen, path),
            None => self.state.color_profiles.remove(&screen),
        };
        if self.state.color_profiles == before {
            return redraw();
        }
        if let Some(file) = self.files.color_profiles.clone() {
            let contents = text(&self.state.color_profiles);
            let to = file.clone();
            let work = move || {
                fs_util::atomic_write(&to, &contents, "color profiles")
                    .map_err(|(op, _, err)| format!("{op}: {err}"))
            };
            self.write(
                Target::Other,
                file,
                "Could not save the color profile",
                work,
            );
        }
        self.tell_profiles();
        redraw()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_read_back_as_written() {
        let mut held = BTreeMap::new();
        held.insert("eDP-1".to_owned(), PathBuf::from("/a/b c.icc"));
        held.insert("DP-2".to_owned(), PathBuf::from("/x.icm"));
        assert_eq!(load(&text(&held)), held);
        assert!(load("eDP-1\trelative.icc\nnonsense\n").is_empty());
    }
}
