//! Which applications may notify, and which may pop up, kept in
//! `notifications.kdl` beside Triton's settings.

use std::path::{Path, PathBuf};

use kdl::{KdlDocument, KdlEntry, KdlNode, KdlValue};
use tracing::warn;

use crate::fs_util;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeApp {
    pub name: String,
    pub enabled: bool,
    pub banners: bool,
}

/// Every application that has notified.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoticeApps {
    pub apps: Vec<NoticeApp>,
    file: Option<PathBuf>,
}

impl NoticeApps {
    pub fn load(file: PathBuf) -> Self {
        let apps = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| text.parse::<KdlDocument>().ok())
            .map_or_else(Vec::new, |doc| read(&doc));
        Self {
            apps,
            file: Some(file),
        }
    }

    /// The choices for `name`, noting it if it is new.
    pub fn seen(&mut self, name: &str) -> (bool, bool) {
        if let Some(app) = self.apps.iter().find(|a| a.name == name) {
            return (app.enabled, app.banners);
        }
        self.apps.push(NoticeApp {
            name: name.to_owned(),
            enabled: true,
            banners: true,
        });
        self.apps.sort_by_key(|a| a.name.to_lowercase());
        self.save();
        (true, true)
    }

    /// `false` when the choice could not be written down.
    pub fn set(&mut self, name: &str, enabled: bool, banners: bool) -> bool {
        let Some(app) = self.apps.iter_mut().find(|a| a.name == name) else {
            return true;
        };
        app.enabled = enabled;
        app.banners = banners;
        self.save()
    }

    fn save(&self) -> bool {
        let Some(file) = &self.file else {
            return true;
        };
        if let Err((op, path, err)) = fs_util::atomic_write(file, &render(&self.apps), "notices") {
            warn!(op, %err, path = %path.display(), "failed to save the notification choices");
            return false;
        }
        true
    }
}

fn render(apps: &[NoticeApp]) -> String {
    let mut doc = KdlDocument::new();
    for app in apps {
        let mut node = KdlNode::new("app");
        node.push(KdlEntry::new(app.name.clone()));
        node.push(KdlEntry::new_prop("enabled", app.enabled));
        node.push(KdlEntry::new_prop("banners", app.banners));
        doc.nodes_mut().push(node);
    }
    doc.autoformat();
    doc.to_string()
}

fn read(doc: &KdlDocument) -> Vec<NoticeApp> {
    doc.nodes()
        .iter()
        .filter(|node| node.name().value() == "app")
        .filter_map(|node| {
            let flag = |key| node.get(key).and_then(KdlValue::as_bool) != Some(false);
            Some(NoticeApp {
                name: node.get(0)?.as_string()?.to_owned(),
                enabled: flag("enabled"),
                banners: flag("banners"),
            })
        })
        .collect()
}

/// What the lock screen is told: each application with something waiting, and
/// how many.
pub fn lock_file(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("triton-lock-notifications")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_kept_between_runs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("notifications.kdl");
        let mut apps = NoticeApps::load(file.clone());
        assert_eq!(apps.seen("Mail \"Pro\""), (true, true));
        apps.set("Mail \"Pro\"", true, false);
        assert_eq!(NoticeApps::load(file).seen("Mail \"Pro\""), (true, false));
    }
}
