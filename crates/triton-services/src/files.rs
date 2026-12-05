//! Writing files others watch: whole or not at all.

use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Write `content` to `dest` atomically: write to a unique sibling temp file,
/// `fsync`, and `rename` over `dest` so watchers never see half a file.
///
/// These are often the user's files, so a symlink is followed to what it points
/// at (the link stays a link), an existing file keeps its permissions, and
/// missing parent directories are made. On failure the temp file is removed.
pub fn atomic_write(
    dest: &Path,
    content: &str,
    fallback_name: &str,
) -> Result<(), (&'static str, PathBuf, std::io::Error)> {
    atomic_write_bytes(dest, content.as_bytes(), fallback_name)
}

/// [`atomic_write`] for what is not text.
pub fn atomic_write_bytes(
    dest: &Path,
    content: &[u8],
    fallback_name: &str,
) -> Result<(), (&'static str, PathBuf, std::io::Error)> {
    atomic_write_bytes_with_mode(dest, content, fallback_name, None)
}

/// [`atomic_write_bytes`] setting POSIX `mode` on the temp file before `rename`
/// so readers (such as the greeter user) never observe a restrictive mode.
pub fn atomic_write_bytes_with_mode(
    dest: &Path,
    content: &[u8],
    fallback_name: &str,
    mode: Option<u32>,
) -> Result<(), (&'static str, PathBuf, std::io::Error)> {
    static NEXT_NONCE: AtomicU64 = AtomicU64::new(0);
    let nonce = NEXT_NONCE.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dest = &resolve_links(dest);
    // A file that already says this is left alone: no write, no fsync, and
    // no reload for whatever watches it.
    if fs::read(dest).is_ok_and(|held| held == content) {
        if let Some(mode) = mode
            && fs::metadata(dest).is_ok_and(|m| m.permissions().mode() & 0o777 != mode)
        {
            fs::set_permissions(dest, fs::Permissions::from_mode(mode))
                .map_err(|source| ("chmod", dest.clone(), source))?;
        }
        return Ok(());
    }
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
    let perms = match mode {
        Some(mode) => file.set_permissions(fs::Permissions::from_mode(mode)),
        None => fs::metadata(dest).map_or(Ok(()), |meta| file.set_permissions(meta.permissions())),
    };
    let written = perms
        .and_then(|()| file.write_all(content))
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

/// [`atomic_write`] with the step that failed folded into the error.
pub fn write(dest: &Path, content: &str) -> io::Result<()> {
    atomic_write(dest, content, "file").map_err(|(op, path, err)| {
        io::Error::new(err.kind(), format!("{op} {}: {err}", path.display()))
    })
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
