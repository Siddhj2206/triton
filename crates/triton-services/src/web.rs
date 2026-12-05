//! Fetching a page with `curl` and keeping the answer on disk. An address may
//! be a secret or say where the user is, so it is never logged or put on a
//! command line, and its copy is readable by the user only.

use std::collections::BTreeSet;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::AsyncWriteExt;
use tracing::warn;

/// The server an address points at, which is safe to show.
pub fn link_host(link: &str) -> &str {
    let rest = link.split_once("://").map_or(link, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority.rsplit('@').next().unwrap_or(authority)
}

/// Why there is no page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unfetched {
    /// The server answered, and would not give it.
    Refused,
    Failed,
}

/// Ask `curl` for the address, which reaches it on standard input.
pub(crate) async fn fetch(curl: &Path, link: &str) -> Result<String, Unfetched> {
    if link.bytes().any(|b| b < 0x20 || b == 0x7f) {
        warn!("refusing address with control characters");
        return Err(Unfetched::Failed);
    }
    let mut child = tokio::process::Command::new(curl)
        .args([
            "--silent",
            "--fail",
            "--location",
            "--compressed",
            "--max-time",
            "30",
            "--max-filesize",
            "20000000",
            "--proto",
            "=http,https",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| {
            warn!(%err, "could not run curl");
            Unfetched::Failed
        })?;
    let quoted = link.replace('\\', "\\\\").replace('"', "\\\"");
    let mut input = child.stdin.take().ok_or(Unfetched::Failed)?;
    input
        .write_all(format!("url = \"{quoted}\"\n").as_bytes())
        .await
        .map_err(|_| Unfetched::Failed)?;
    drop(input);
    let output = child
        .wait_with_output()
        .await
        .map_err(|_| Unfetched::Failed)?;
    if !output.status.success() {
        warn!(host = link_host(link), status = %output.status, "could not fetch");
        // What `--fail` exits with on an HTTP error.
        return Err(match output.status.code() {
            Some(22) => Unfetched::Refused,
            _ => Unfetched::Failed,
        });
    }
    String::from_utf8(output.stdout).map_err(|_| Unfetched::Failed)
}

/// Where the last answer to `key` is kept.
pub(crate) fn cache_file(dir: &Path, key: &str, extension: &str) -> PathBuf {
    // FNV-1a: the name only has to be the same from one run to the next.
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    dir.join(format!("{hash:016x}.{extension}"))
}

pub(crate) fn keep(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let part = file.with_extension("part");
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&part)?
        .write_all(text.as_bytes())?;
    std::fs::rename(part, file)
}

/// Drop the copies in `dir` of anything but `kept`.
pub(crate) fn forget_others(dir: &Path, kept: &BTreeSet<PathBuf>, extension: &str) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == extension)
            && !kept.contains(&path)
            && let Err(err) = std::fs::remove_file(&path)
        {
            warn!(%err, "could not forget what was fetched");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fetch_rejects_control_characters_in_link() {
        let bad = "https://example.com/cal.ics\"\noutput = \"/tmp/pwned";
        // `/bin/true` succeeds if spawned, proving `fetch` rejected `bad`
        // before launching the child process.
        assert_eq!(
            fetch(Path::new("/bin/true"), bad).await,
            Err(Unfetched::Failed)
        );
    }
}
