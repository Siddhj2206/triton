//! Shared filesystem helpers for owned config writers (`niri::owned` and
//! `theme_pipeline`).

use std::fs;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

pub(crate) use triton_services::files::{atomic_write, atomic_write_bytes_with_mode};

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
