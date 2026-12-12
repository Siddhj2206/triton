//! Signing in without the greeter at boot: greetd's `[initial_session]`,
//! which it runs once when it starts. GNOME keeps the same switch on its
//! Users page; dux-shell writes it with a root helper. This writes it as
//! root through `pkexec`, keeping the rest of the file as it is.

use std::path::PathBuf;

use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use toml_edit::DocumentMut;
use tracing::warn;

/// Only replace the file we read. The elevated command receives data on
/// stdin and compares the original digest after authentication.
const SCRIPT: &str = r#"set -eu
new=$(mktemp "$1.triton.XXXXXX")
trap 'rm -f "$new"' EXIT
cat > "$new"
chmod --reference="$1" "$new"
chown --reference="$1" "$new"
[ "$(sha256sum < "$1")" = "$2  -" ]
mv "$new" "$1""#;

/// Where greetd's settings are and how they are written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoLogin {
    pub config: PathBuf,
    /// Runs what follows as root.
    pub elevate: PathBuf,
    /// What starts the session: niri's own.
    pub session: String,
}

impl Default for AutoLogin {
    fn default() -> Self {
        Self {
            config: PathBuf::from("/etc/greetd/config.toml"),
            elevate: PathBuf::from("pkexec"),
            session: "niri-session".to_owned(),
        }
    }
}

impl AutoLogin {
    /// Whether `user` signs in by themselves; `None` without greetd, or when
    /// its file cannot be read.
    pub(crate) fn read(&self, user: &str) -> Option<bool> {
        let text = std::fs::read_to_string(&self.config).ok()?;
        let doc = text.parse::<DocumentMut>().ok()?;
        Some(
            doc.get("initial_session")
                .and_then(|s| s.get("user"))
                .and_then(toml_edit::Item::as_str)
                == Some(user),
        )
    }

    /// Ask for it on or off; the user may be prompted for a password.
    pub(crate) async fn write(&self, user: &str, on: bool) -> bool {
        let Ok(text) = tokio::fs::read_to_string(&self.config).await else {
            return false;
        };
        let Ok(mut doc) = text.parse::<DocumentMut>() else {
            return false;
        };
        doc.remove("initial_session");
        if on {
            let mut session = toml_edit::Table::new();
            session["command"] = toml_edit::value(&self.session);
            session["user"] = toml_edit::value(user);
            doc["initial_session"] = toml_edit::Item::Table(session);
        }
        let updated = doc.to_string();
        if updated == text {
            return true;
        }
        let Ok(mut child) = tokio::process::Command::new(&self.elevate)
            .kill_on_drop(true)
            .stdin(std::process::Stdio::piped())
            .env("LC_ALL", "C")
            .args(["sh", "-c", SCRIPT, "sh"])
            .arg(&self.config)
            .arg(format!("{:x}", Sha256::digest(text.as_bytes())))
            .spawn()
        else {
            return false;
        };
        let Some(mut stdin) = child.stdin.take() else {
            return false;
        };
        if stdin.write_all(updated.as_bytes()).await.is_err() {
            return false;
        }
        drop(stdin);
        let status = child.wait().await;
        let set = status.as_ref().is_ok_and(std::process::ExitStatus::success);
        if !set {
            warn!(?status, "automatic login was not changed");
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREETD: &str =
        "[terminal]\nvt = 1\n\n[default_session]\ncommand = \"greeter\"\nuser = \"greeter\"\n";

    #[tokio::test]
    async fn it_is_switched_on_and_off_keeping_the_rest() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = dir.path().join("config.toml");
        std::fs::write(&config, GREETD).expect("write");
        let auto = AutoLogin {
            config: config.clone(),
            elevate: PathBuf::from("env"),
            session: "niri-session".to_owned(),
        };
        assert_eq!(
            auto.read("sid"),
            Some(false),
            "the greeter's user is not it"
        );

        assert!(auto.write("sid", true).await);
        assert_eq!(auto.read("sid"), Some(true));
        // Twice is still one section.
        assert!(auto.write("sid", true).await);
        let text = std::fs::read_to_string(&config).expect("read");
        assert_eq!(text.matches("[initial_session]").count(), 1, "{text}");
        assert!(text.contains("command = \"niri-session\""));

        assert!(auto.write("name\"quoted", true).await);
        assert_eq!(auto.read("name\"quoted"), Some(true));
        assert!(auto.write("sid", false).await);
        let text = std::fs::read_to_string(&config).expect("read");
        assert_eq!(text, GREETD);
        assert_eq!(auto.read("sid"), Some(false));
    }

    #[test]
    fn without_greetd_it_is_unknown() {
        let auto = AutoLogin {
            config: PathBuf::from("/nonexistent/greetd.toml"),
            ..AutoLogin::default()
        };
        assert_eq!(auto.read("sid"), None);
    }
}
