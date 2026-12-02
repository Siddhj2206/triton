//! Signing in without the greeter at boot: greetd's `[initial_session]`,
//! which it runs once when it starts. GNOME keeps the same switch on its
//! Users page; dux-shell writes it with a root helper. This writes it as
//! root through `pkexec`, keeping the rest of the file as it is.

use std::path::PathBuf;

use tracing::warn;

/// `$1` the config, `$2` the user or nothing to switch it off, `$3` the
/// session command. The old section goes, whatever it said.
const SCRIPT: &str = r#"set -e
new="$1.triton"
awk '
    /^[[:space:]]*\[/ { skip = ($0 ~ /^[[:space:]]*\[initial_session\]/) }
    skip { next }
    /^[[:space:]]*$/ { blank = blank $0 "\n"; next }
    { printf "%s", blank; blank = ""; print }
' "$1" > "$new"
if [ -n "$2" ]; then
    printf '\n[initial_session]\ncommand = "%s"\nuser = "%s"\n' "$3" "$2" >> "$new"
fi
chmod --reference="$1" "$new"
chown --reference="$1" "$new"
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
        Some(initial_user(&text).as_deref() == Some(user))
    }

    /// Ask for it on or off; the user may be prompted for a password.
    pub(crate) async fn write(&self, user: &str, on: bool) -> bool {
        if !self.config.is_file() {
            return false;
        }
        let status = tokio::process::Command::new(&self.elevate)
            .args(["sh", "-c", SCRIPT, "sh"])
            .arg(&self.config)
            .arg(if on { user } else { "" })
            .arg(&self.session)
            .status()
            .await;
        let set = status.as_ref().is_ok_and(std::process::ExitStatus::success);
        if !set {
            warn!(?status, "automatic login was not changed");
        }
        set
    }
}

/// The `user` of the `[initial_session]` table.
fn initial_user(toml: &str) -> Option<String> {
    let mut inside = false;
    for line in toml.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[initial_session]";
        } else if inside
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "user"
        {
            return Some(value.trim().trim_matches('"').to_owned());
        }
    }
    None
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
