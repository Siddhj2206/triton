//! Shared filesystem helpers for owned config writers (`niri_config` and
//! `theme_pipeline`).

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Resolve the XDG config root (`$XDG_CONFIG_HOME`, falling back to
/// `~/.config`). Returns `None` when neither variable is set.
///
/// Tests and isolated sessions should pass an explicit config directory
/// directly rather than calling this.
pub(crate) fn xdg_config_home() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg));
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|home| PathBuf::from(home).join(".config"))
}

/// Write `content` to `dest` atomically: write to a unique sibling temp file,
/// `fsync`, and `rename` over `dest` so watchers never see half a file.
///
/// These are often the user's files, so a symlink is followed to what it points
/// at (the link stays a link), an existing file keeps its permissions, and
/// missing parent directories are made. On failure the temp file is removed.
pub(crate) fn atomic_write(
    dest: &Path,
    content: &str,
    fallback_name: &str,
) -> Result<(), (&'static str, PathBuf, std::io::Error)> {
    static NEXT_NONCE: AtomicU64 = AtomicU64::new(0);
    let nonce = NEXT_NONCE.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dest = &resolve_links(dest);
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|source| ("create directory", parent.to_path_buf(), source))?;
    }
    let file_name = dest.file_name().map_or_else(
        || fallback_name.to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    let tmp = dest.with_file_name(format!(".{file_name}.{pid}.{nonce}.tmp"));

    let mut file =
        fs::File::create(&tmp).map_err(|source| ("create temp file", tmp.clone(), source))?;
    let written = fs::metadata(dest)
        .map_or(Ok(()), |meta| file.set_permissions(meta.permissions()))
        .and_then(|()| file.write_all(content.as_bytes()))
        .and_then(|()| file.sync_all());
    if let Err(source) = written {
        let _ = fs::remove_file(&tmp);
        return Err(("write", tmp, source));
    }
    drop(file);

    if let Err(source) = fs::rename(&tmp, dest) {
        let _ = fs::remove_file(&tmp);
        return Err(("rename", dest.clone(), source));
    }
    Ok(())
}

/// [`atomic_write`] for a file only the user may read.
pub(crate) fn private_write(
    dest: &Path,
    content: &str,
) -> Result<(), (&'static str, PathBuf, std::io::Error)> {
    // The write keeps an existing file's permissions, so set them first.
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|source| ("create directory", parent.to_path_buf(), source))?;
    }
    fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(dest)
        .and_then(|file| file.set_permissions(fs::Permissions::from_mode(0o600)))
        .map_err(|source| ("protect", dest.to_path_buf(), source))?;
    atomic_write(dest, content, "private")
}

/// Follow `path` through symlinks, including ones that point at nothing yet.
fn resolve_links(path: &Path) -> PathBuf {
    let mut path = path.to_path_buf();
    // As many hops as Linux itself follows.
    for _ in 0..40 {
        let Ok(target) = fs::read_link(&path) else {
            break;
        };
        path = path
            .parent()
            .map_or_else(|| target.clone(), |p| p.join(&target));
    }
    path
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn a_linked_private_file_stays_linked_and_private() {
        let dir = tempfile::tempdir().expect("temp dir");
        let real = dir.path().join("dotfiles/config");
        fs::create_dir_all(dir.path().join("dotfiles")).expect("mkdir");
        fs::write(&real, "old").expect("write");
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).expect("chmod");
        let link = dir.path().join("config");
        symlink("dotfiles/config", &link).expect("link");

        atomic_write(&link, "new", "config").expect("write");

        assert!(fs::symlink_metadata(&link).expect("stat").is_symlink());
        assert_eq!(fs::read_to_string(&real).expect("read"), "new");
        let mode = fs::metadata(&real).expect("stat").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
