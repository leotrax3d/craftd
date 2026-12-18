//! Path-safe file manager for a server's data directory.
//!
//! # Security model
//!
//! The Minecraft container can write anything into its data directory,
//! including symlinks to `/etc` or to other servers, and it can change the
//! tree while craftd works on it. So:
//!
//! - User paths are parsed by [`path::RelPath`]: relative only, no `.`/`..`,
//!   no backslashes, NUL or control characters. They are never decoded here
//!   (axum percent-decodes once) and never joined onto a host path.
//! - Every operation starts from a directory fd of the server root and opens
//!   one component at a time with `openat(O_NOFOLLOW)`. Symlinks are never
//!   followed, whether they point inside or outside the root; listings show
//!   them flagged, and they can only be renamed or deleted (as links). There
//!   is no window between a check and a use: a component swapped for a link
//!   mid-operation makes the open fail with `ELOOP`.
//! - Files are opened with `O_NONBLOCK` and checked to be regular files, so
//!   FIFOs and device nodes cannot block or leak data.
//! - Writes go to a temporary file in the same directory, then `renameat`.
//!   Uploads stream to disk and never replace a file unless asked to.
//! - Archives are extracted by [`unzip`] with zip-slip and zip-bomb guards.
//! - New names follow [`path::validate_new_name`]. There is no file type
//!   blocklist: Minecraft servers legitimately need `.jar` files, and the
//!   container is the trust boundary; the upload size is capped instead.

pub mod fs;
pub mod path;
#[cfg(test)]
mod tests;
pub mod unzip;

pub use fs::Root;
pub use path::RelPath;

/// Largest file that can be opened in the editor.
pub const MAX_EDIT_BYTES: u64 = 5 * 1024 * 1024;
/// Most entries returned for one directory listing.
pub const MAX_LIST_ENTRIES: usize = 5000;

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("invalid path: {0}")]
    InvalidPath(&'static str),
    #[error("invalid file name")]
    InvalidName,
    #[error("file or folder not found")]
    NotFound,
    #[error("symlinks are not followed")]
    Symlink,
    #[error("not a folder")]
    NotADirectory,
    #[error("not a regular file")]
    NotAFile,
    #[error("a file or folder with this name already exists")]
    Exists,
    #[error("the file is too large")]
    TooLarge,
    #[error("the file is not UTF-8 text")]
    NotText,
    #[error("the folder is nested too deeply")]
    TooDeep,
    #[error("the server directory is not usable")]
    RootInvalid,
    #[error("archive refused: {0}")]
    ArchiveRefused(&'static str),
    #[error("archive too large when extracted")]
    ArchiveTooLarge,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl From<rustix::io::Errno> for FileError {
    fn from(e: rustix::io::Errno) -> Self {
        Self::Io(e.into())
    }
}
