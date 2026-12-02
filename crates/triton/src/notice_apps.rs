//! Which applications may notify, and which may pop up, kept in
//! `notifications.kdl` beside Triton's settings.

use std::path::{Path, PathBuf};

use kdl::{KdlDocument, KdlEntry, KdlNode, KdlValue};
use tracing::warn;
use triton_services::Urgency;

use crate::fs_util;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeApp {
    pub name: String,
    pub enabled: bool,
    pub banners: bool,
    /// Kept in the list once its banner has gone (dux-shell's "No History"
    /// rule off).
    pub history: bool,
    /// How urgent its notifications are taken to be, whatever they say.
    pub urgency: Option<Urgency>,
}

impl NoticeApp {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            enabled: true,
            banners: true,
            history: true,
            urgency: None,
        }
    }
}

const fn urgency_word(urgency: Urgency) -> &'static str {
    match urgency {
        Urgency::Low => "low",
        Urgency::Normal => "normal",
        Urgency::Critical => "critical",
    }
}

fn urgency_from(word: &str) -> Option<Urgency> {
    [Urgency::Low, Urgency::Normal, Urgency::Critical]
        .into_iter()
        .find(|u| urgency_word(*u) == word)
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
    pub fn seen(&mut self, name: &str) -> NoticeApp {
        if let Some(app) = self.get(name) {
            return app.clone();
        }
        let app = NoticeApp::new(name);
        self.apps.push(app.clone());
        self.apps.sort_by_key(|a| a.name.to_lowercase());
        self.save();
        app
    }

    pub fn get(&self, name: &str) -> Option<&NoticeApp> {
        self.apps.iter().find(|a| a.name == name)
    }

    /// `false` when the choice could not be written down.
    pub fn set(&mut self, choice: NoticeApp) -> bool {
        let Some(app) = self.apps.iter_mut().find(|a| a.name == choice.name) else {
            return true;
        };
        *app = choice;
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
        node.push(KdlEntry::new_prop("history", app.history));
        if let Some(urgency) = app.urgency {
            node.push(KdlEntry::new_prop("urgency", urgency_word(urgency)));
        }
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
                history: flag("history"),
                urgency: node
                    .get("urgency")
                    .and_then(KdlValue::as_string)
                    .and_then(urgency_from),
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
        let name = "Mail \"Pro\"";
        let mut app = apps.seen(name);
        assert!(app.enabled && app.banners && app.history && app.urgency.is_none());
        app.banners = false;
        app.history = false;
        app.urgency = Some(Urgency::Critical);
        apps.set(app.clone());
        assert_eq!(NoticeApps::load(file).seen(name), app);
    }
}
