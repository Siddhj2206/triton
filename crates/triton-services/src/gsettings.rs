//! GNOME's settings (`gsettings`), which GTK and other applications follow:
//! the one place the services read and write them.

use std::process::Stdio;

/// Run `gsettings` with `args` and return what it printed.
async fn gsettings(args: &[&str]) -> std::io::Result<String> {
    let output = tokio::process::Command::new("gsettings")
        .kill_on_drop(true)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .await?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

/// `key` of `schema`, as `GVariant` text (strings keep their quotes).
pub(crate) async fn get(schema: &str, key: &str) -> std::io::Result<String> {
    gsettings(&["get", schema, key])
        .await
        .map(|text| text.trim().to_owned())
}

/// Set `key` of `schema` to `value`, given as `GVariant` text, unless it
/// already is: dconf writes its whole database out for every change, even to
/// the same value.
pub(crate) async fn set(schema: &str, key: &str, value: &str) -> std::io::Result<()> {
    let held = get(schema, key).await.unwrap_or_default();
    if held == value || held.strip_prefix('\'').and_then(|h| h.strip_suffix('\'')) == Some(value) {
        return Ok(());
    }
    write(schema, key, value).await
}

pub(crate) async fn write(schema: &str, key: &str, value: &str) -> std::io::Result<()> {
    gsettings(&["set", schema, key, value]).await.map(drop)
}

/// Every key of `schema` and its children, one `schema key value` a line.
pub(crate) async fn list(schema: &str) -> std::io::Result<String> {
    gsettings(&["list-recursively", schema]).await
}
