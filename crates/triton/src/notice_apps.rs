//! Which applications may notify, and which may pop up, kept in
//! `triton/config.json` under `"notifications": { "apps": [...] }`.

use std::io;
use std::path::{Path, PathBuf};

use kdl::{KdlDocument, KdlValue};
use serde_json::{Map, Value};
use triton_services::Urgency;

use crate::prefs::read_json;
use crate::util::fs_util;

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

    fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("name".to_owned(), Value::from(self.name.clone()));
        map.insert("enabled".to_owned(), Value::from(self.enabled));
        map.insert("banners".to_owned(), Value::from(self.banners));
        map.insert("history".to_owned(), Value::from(self.history));
        if let Some(urgency) = self.urgency {
            map.insert("urgency".to_owned(), Value::from(urgency_word(urgency)));
        }
        Value::Object(map)
    }

    fn from_json(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        let name = obj.get("name")?.as_str()?.to_owned();
        let flag = |key| obj.get(key).and_then(Value::as_bool) != Some(false);
        Some(Self {
            name,
            enabled: flag("enabled"),
            banners: flag("banners"),
            history: flag("history"),
            urgency: obj
                .get("urgency")
                .and_then(Value::as_str)
                .and_then(urgency_from),
        })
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
        let apps = read_json(&file)
            .ok()
            .flatten()
            .and_then(|root| {
                let arr = root
                    .get("notifications")?
                    .as_object()?
                    .get("apps")?
                    .as_array()?;
                Some(arr.iter().filter_map(NoticeApp::from_json).collect())
            })
            .unwrap_or_default();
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
        app
    }

    pub fn get(&self, name: &str) -> Option<&NoticeApp> {
        self.apps.iter().find(|a| a.name == name)
    }

    pub fn set(&mut self, choice: NoticeApp) {
        if let Some(app) = self.apps.iter_mut().find(|a| a.name == choice.name) {
            *app = choice;
        }
    }

    /// Update `"notifications": { "apps": [...] }` inside the `config.json` at
    /// `self.file`, preserving all other sections and unknown keys atomically.
    pub fn save(&self) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let text = render_into_config(file, &self.apps)?;
        fs_util::atomic_write(file, &text, "notices").map_err(|(_, _, err)| err)
    }

    /// Where the choices are written down, and what to write.
    pub fn to_save(&self) -> Option<(PathBuf, String)> {
        let file = self.file.clone()?;
        let text = render_into_config(&file, &self.apps).ok()?;
        Some((file, text))
    }
}

pub(crate) fn write_apps_to_map(root: &mut Map<String, Value>, apps: &[NoticeApp]) {
    let notif = root
        .entry("notifications".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !notif.is_object() {
        *notif = Value::Object(Map::new());
    }
    if let Some(obj) = notif.as_object_mut() {
        let arr: Vec<Value> = apps.iter().map(NoticeApp::to_json).collect();
        obj.insert("apps".to_owned(), Value::Array(arr));
    }
}

fn render_into_config(file: &Path, apps: &[NoticeApp]) -> io::Result<String> {
    let mut root = read_json(file)?.unwrap_or_default();
    if !root.contains_key("schema_version") {
        root.insert(
            "schema_version".to_owned(),
            Value::from(crate::migrate::CURRENT_VERSION),
        );
    }
    write_apps_to_map(&mut root, apps);
    let mut text = serde_json::to_string_pretty(&Value::Object(root))
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    text.push('\n');
    Ok(text)
}

/// Read a legacy `triton/notifications.kdl` file, for v1 migration.
pub(crate) fn load_legacy_kdl(path: &Path) -> Vec<NoticeApp> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.parse::<KdlDocument>().ok())
        .map_or_else(Vec::new, |doc| read_kdl(&doc))
}

fn read_kdl(doc: &KdlDocument) -> Vec<NoticeApp> {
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
        let file = dir.path().join("config.json");
        let mut apps = NoticeApps::load(file.clone());
        let name = "Mail \"Pro\"";
        let mut app = apps.seen(name);
        assert!(app.enabled && app.banners && app.history && app.urgency.is_none());
        app.banners = false;
        app.history = false;
        app.urgency = Some(Urgency::Critical);
        apps.set(app.clone());
        apps.save().expect("save");
        assert_eq!(NoticeApps::load(file).seen(name), app);
    }

    #[test]
    fn saving_notice_apps_preserves_other_config_keys() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("config.json");
        std::fs::write(
            &file,
            r#"{
  "schema_version": 1,
  "bar": {
    "mode": "pinned"
  },
  "extra": 42
}
"#,
        )
        .expect("write");

        let mut apps = NoticeApps::load(file.clone());
        let _ = apps.seen("Slack");
        apps.save().expect("save");

        let raw = std::fs::read_to_string(&file).expect("read");
        let parsed: Value = serde_json::from_str(&raw).expect("json");
        assert_eq!(parsed["schema_version"], 1);
        assert_eq!(parsed["bar"]["mode"], "pinned");
        assert_eq!(parsed["extra"], 42);
        assert_eq!(parsed["notifications"]["apps"][0]["name"], "Slack");
    }

    #[test]
    fn legacy_kdl_apps_are_parsed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("notifications.kdl");
        std::fs::write(
            &path,
            "app \"Firefox\" enabled=#true banners=#false history=#true urgency=\"critical\"\n",
        )
        .expect("write");
        let apps = load_legacy_kdl(&path);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Firefox");
        assert!(apps[0].enabled);
        assert!(!apps[0].banners);
        assert!(apps[0].history);
        assert_eq!(apps[0].urgency, Some(Urgency::Critical));
    }
}
