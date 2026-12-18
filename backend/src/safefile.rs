//! Safe access to files with a fixed name in a server's data directory.
//!
//! The container can create symlinks inside its data directory, so craftd
//! must never follow one when it reads or writes a file there.
//!
//! - No part of a path comes from the user: callers pass fixed file names.
//! - Symlinks are refused (checked with `lstat`): the directory, the file
//!   and the temporary file must not be links. `O_NOFOLLOW` closes the gap
//!   between the check and the open.
//! - Writes are atomic: a temporary file next to the target is written,
//!   synced and renamed over it. Mode and owner of the old file are kept so
//!   the container user can still write it.
//!
//! Callers that do read-modify-write must serialize with their own lock.

use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

/// Refuse to load files larger than this.
pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SafeFileError {
    #[error("the server directory or a file in it is a symlink or not a regular file")]
    Unsafe,
    #[error("the file is too large")]
    TooLarge,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Path check without opening: `lstat` must say regular file (or nothing).
pub fn check_target(dir: &Path, file_name: &str) -> Result<PathBuf, SafeFileError> {
    let dir_meta = fs::symlink_metadata(dir)?;
    if !dir_meta.is_dir() {
        return Err(SafeFileError::Unsafe);
    }
    let path = dir.join(file_name);
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => Ok(path),
        Ok(_) => Err(SafeFileError::Unsafe),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(path),
        Err(e) => Err(e.into()),
    }
}

/// Reads a file checked by [`check_target`]; `None` if it does not exist.
/// Content that is not UTF-8 is an `InvalidData` I/O error.
pub fn read_text(path: &Path) -> Result<Option<String>, SafeFileError> {
    let f = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(SafeFileError::Unsafe),
    };
    if f.metadata()?.len() > MAX_FILE_BYTES {
        return Err(SafeFileError::TooLarge);
    }
    let mut text = String::new();
    f.take(MAX_FILE_BYTES).read_to_string(&mut text)?;
    Ok(Some(text))
}

/// Atomically replaces `path` (a result of [`check_target`] for `dir`).
pub fn write_atomic(dir: &Path, path: &Path, data: &[u8]) -> Result<(), SafeFileError> {
    write_atomic_with_mode(dir, path, data, 0o644)
}

/// Like [`write_atomic`]; `new_mode` applies when the file does not exist yet.
pub fn write_atomic_with_mode(
    dir: &Path,
    path: &Path,
    data: &[u8],
    new_mode: u32,
) -> Result<(), SafeFileError> {
    let tmp = dir.join(format!(
        ".{}.craftd-tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
    ));
    // A leftover from a crash. lstat first: never remove through a link.
    if let Ok(m) = fs::symlink_metadata(&tmp) {
        if m.is_file() {
            fs::remove_file(&tmp)?;
        } else {
            return Err(SafeFileError::Unsafe);
        }
    }
    let old = fs::symlink_metadata(path).ok();
    let (mode, uid, gid) = match &old {
        Some(m) => (m.permissions().mode() & 0o777, m.uid(), m.gid()),
        None => {
            let m = fs::symlink_metadata(dir)?;
            (new_mode, m.uid(), m.gid())
        }
    };
    let result = (|| -> Result<(), SafeFileError> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        // Hand the file to the owner of the old one (the container user).
        // Fails without privileges; the mode keeps it readable then.
        let _ = std::os::unix::fs::chown(&tmp, Some(uid), Some(gid));
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
