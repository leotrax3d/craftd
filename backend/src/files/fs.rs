//! Directory-fd based file operations. See the module docs of
//! [`crate::files`] for the security model. All functions block; call them
//! from `spawn_blocking`.

use std::{
    ffi::{CStr, CString},
    fs::{File, Metadata},
    io::{Read, Write},
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::Path,
    sync::Arc,
};

use rustix::{
    fs::{AtFlags, Dir, Mode, OFlags, RenameFlags},
    io::Errno,
};
use serde::Serialize;
use ts_rs::TS;

use super::{
    path::{validate_new_name, RelPath},
    FileError, MAX_EDIT_BYTES, MAX_LIST_ENTRIES,
};

pub(crate) const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
pub(crate) const READ_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);
const CREATE_FLAGS: OFlags = OFlags::WRONLY
    .union(OFlags::CREATE)
    .union(OFlags::EXCL)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
/// Recursion limit for deleting folders.
const MAX_DELETE_DEPTH: usize = 128;

/// An open handle on a server's data directory; the anchor of every path.
pub struct Root(OwnedFd);

impl Root {
    /// Opens (and if needed creates) the server directory. `dir` is built
    /// from the server UUID, never from user input; its last component must
    /// not be a symlink.
    pub fn open(dir: &Path) -> Result<Self, FileError> {
        let open = || rustix::fs::open(dir, DIR_FLAGS, Mode::empty());
        match open() {
            Ok(fd) => Ok(Self(fd)),
            Err(Errno::NOENT) => {
                std::fs::create_dir_all(dir)?;
                open().map(Self).map_err(|_| FileError::RootInvalid)
            }
            Err(Errno::LOOP | Errno::NOTDIR) => Err(FileError::RootInvalid),
            Err(e) => Err(e.into()),
        }
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum FileKind {
    File,
    Dir,
    /// Shown but never followed.
    Symlink,
    /// FIFOs, sockets, devices: shown, not opened.
    Other,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FileEntry {
    pub name: String,
    pub kind: FileKind,
    /// Bytes; 0 for anything but files.
    pub size: u64,
    /// Unix seconds.
    pub modified: i64,
}

fn kind_of(m: &Metadata) -> FileKind {
    let t = m.file_type();
    if t.is_symlink() {
        FileKind::Symlink
    } else if t.is_dir() {
        FileKind::Dir
    } else if t.is_file() {
        FileKind::File
    } else {
        FileKind::Other
    }
}

fn metadata(fd: BorrowedFd<'_>) -> Result<Metadata, FileError> {
    Ok(File::from(fd.try_clone_to_owned()?).metadata()?)
}

/// `lstat` relative to `dir`: never follows a final symlink.
pub fn lstat_at<P: rustix::path::Arg>(
    dir: BorrowedFd<'_>,
    name: P,
) -> Result<Option<Metadata>, FileError> {
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match rustix::fs::openat(dir, name, flags, Mode::empty()) {
        Ok(fd) => Ok(Some(File::from(fd).metadata()?)),
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Opens the sub-directory `name` of `dir` without following symlinks.
pub(crate) fn open_dir_at(dir: BorrowedFd<'_>, name: &str) -> Result<OwnedFd, FileError> {
    match rustix::fs::openat(dir, name, DIR_FLAGS, Mode::empty()) {
        Ok(fd) => Ok(fd),
        Err(Errno::NOENT) => Err(FileError::NotFound),
        Err(Errno::LOOP) => Err(FileError::Symlink),
        // Linux reports a symlink opened with `O_DIRECTORY | O_NOFOLLOW`
        // as `ENOTDIR`; tell the two apart for the error message. If it is
        // a directory again by now, it was swapped concurrently.
        Err(Errno::NOTDIR) => Err(match lstat_at(dir, name)? {
            Some(m) if m.file_type().is_symlink() => FileError::Symlink,
            None => FileError::NotFound,
            Some(_) => FileError::NotADirectory,
        }),
        Err(e) => Err(e.into()),
    }
}

/// Walks `comps` from the root, one `openat(O_NOFOLLOW)` per component.
pub fn open_dir(root: &Root, comps: &[String]) -> Result<OwnedFd, FileError> {
    let mut fd = rustix::fs::openat(root.fd(), ".", DIR_FLAGS, Mode::empty())?;
    for c in comps {
        fd = open_dir_at(fd.as_fd(), c)?;
    }
    Ok(fd)
}

/// Like [`open_dir`], but creates missing directories (owned like their
/// parent).
pub fn ensure_dir(base: BorrowedFd<'_>, comps: &[String]) -> Result<OwnedFd, FileError> {
    let mut fd = rustix::fs::openat(base, ".", DIR_FLAGS, Mode::empty())?;
    for c in comps {
        let created = match rustix::fs::mkdirat(fd.as_fd(), c.as_str(), Mode::from_raw_mode(0o755))
        {
            Ok(()) => true,
            Err(Errno::EXIST) => false,
            Err(e) => return Err(e.into()),
        };
        let next = open_dir_at(fd.as_fd(), c)?;
        if created {
            give_to_parent_owner(fd.as_fd(), next.as_fd());
        }
        fd = next;
    }
    Ok(fd)
}

/// Opens the parent directory of `path`; refuses the root itself.
pub fn open_parent<'p>(root: &Root, path: &'p RelPath) -> Result<(OwnedFd, &'p str), FileError> {
    let (parent, name) = path.split_last().ok_or(FileError::InvalidPath(
        "the server folder itself cannot be used here",
    ))?;
    Ok((open_dir(root, parent)?, name))
}

/// Hands a new file or folder to the owner of its parent (the container
/// user), so the server can still write it. Fails silently without
/// privileges; the mode keeps it readable then.
fn give_to_parent_owner(parent: BorrowedFd<'_>, fd: BorrowedFd<'_>) {
    if let Ok(m) = metadata(parent) {
        let _ = std::os::unix::fs::fchown(fd, Some(m.uid()), Some(m.gid()));
    }
}

pub fn list(root: &Root, path: &RelPath) -> Result<(Vec<FileEntry>, bool), FileError> {
    let dir = open_dir(root, path.components())?;
    let mut entries = Vec::new();
    let mut truncated = false;
    for entry in Dir::read_from(&dir)? {
        let entry = entry?;
        let raw = entry.file_name();
        if raw == c"." || raw == c".." {
            continue;
        }
        // Names that are not UTF-8 cannot be addressed by the API.
        let Ok(name) = raw.to_str() else { continue };
        if entries.len() >= MAX_LIST_ENTRIES {
            truncated = true;
            break;
        }
        let Some(m) = lstat_at(dir.as_fd(), raw)? else {
            continue; // removed meanwhile
        };
        let kind = kind_of(&m);
        entries.push(FileEntry {
            name: name.to_string(),
            kind,
            size: if kind == FileKind::File { m.len() } else { 0 },
            modified: m.mtime(),
        });
    }
    entries.sort_by(|a, b| {
        (b.kind == FileKind::Dir)
            .cmp(&(a.kind == FileKind::Dir))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok((entries, truncated))
}

/// Opens a regular file for reading. Symlinks, folders, FIFOs and devices
/// are refused.
pub fn open_file(root: &Root, path: &RelPath) -> Result<(File, Metadata), FileError> {
    let (dir, name) = open_parent(root, path)?;
    let fd = match rustix::fs::openat(dir.as_fd(), name, READ_FLAGS, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Err(FileError::NotFound),
        Err(Errno::LOOP) => return Err(FileError::Symlink),
        Err(e) => return Err(e.into()),
    };
    let file = File::from(fd);
    let m = file.metadata()?;
    if !m.is_file() {
        return Err(FileError::NotAFile);
    }
    Ok((file, m))
}

/// Reads a text file for the editor: at most [`MAX_EDIT_BYTES`], UTF-8,
/// no NUL bytes (binary files).
pub fn read_text(root: &Root, path: &RelPath) -> Result<(String, Metadata), FileError> {
    let (file, m) = open_file(root, path)?;
    if m.len() > MAX_EDIT_BYTES {
        return Err(FileError::TooLarge);
    }
    let mut buf = Vec::new();
    file.take(MAX_EDIT_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_EDIT_BYTES {
        return Err(FileError::TooLarge);
    }
    if buf.contains(&0) {
        return Err(FileError::NotText);
    }
    let text = String::from_utf8(buf).map_err(|_| FileError::NotText)?;
    Ok((text, m))
}

fn temp_name() -> Result<String, FileError> {
    let hex = crate::auth::random_hex(8).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(format!(".craftd-{hex}.tmp"))
}

/// A temporary file in a target directory. Dropped without
/// [`TempFile::commit`], it is removed.
pub struct TempFile {
    dir: Arc<OwnedFd>,
    tmp: String,
    name: String,
    committed: bool,
}

impl TempFile {
    /// Creates `.craftd-<random>.tmp` next to `name` with `O_EXCL`.
    fn create(
        dir: Arc<OwnedFd>,
        name: &str,
        mode: u32,
        owner: Option<(u32, u32)>,
    ) -> Result<(Self, File), FileError> {
        let tmp = temp_name()?;
        let fd = rustix::fs::openat(
            dir.as_fd(),
            tmp.as_str(),
            CREATE_FLAGS,
            Mode::from_raw_mode(mode),
        )?;
        let guard = Self {
            dir,
            tmp,
            name: name.to_string(),
            committed: false,
        };
        let file = File::from(fd);
        // The umask may have narrowed the mode.
        file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        match owner {
            Some((uid, gid)) => {
                let _ = std::os::unix::fs::fchown(&file, Some(uid), Some(gid));
            }
            None => give_to_parent_owner(guard.dir.as_fd(), file.as_fd()),
        }
        Ok((guard, file))
    }

    /// Moves the file into place. Without `overwrite`, an existing target
    /// is never replaced (`RENAME_NOREPLACE`). With it, only a regular file
    /// is replaced; a symlink in the way is replaced as a link, never
    /// followed.
    pub fn commit(mut self, overwrite: bool) -> Result<(), FileError> {
        let dir = self.dir.as_fd();
        let (tmp, name) = (self.tmp.as_str(), self.name.as_str());
        if overwrite {
            if let Some(m) = lstat_at(dir, name)? {
                if !m.is_file() {
                    return Err(FileError::Exists);
                }
            }
            rustix::fs::renameat(dir, tmp, dir, name)?;
        } else {
            match rustix::fs::renameat_with(dir, tmp, dir, name, RenameFlags::NOREPLACE) {
                Ok(()) => {}
                Err(Errno::EXIST) => return Err(FileError::Exists),
                // Filesystem without RENAME_NOREPLACE: check, then rename.
                Err(Errno::INVAL) => {
                    if lstat_at(dir, name)?.is_some() {
                        return Err(FileError::Exists);
                    }
                    rustix::fs::renameat(dir, tmp, dir, name)?;
                }
                Err(e) => return Err(e.into()),
            }
        }
        self.committed = true;
        Ok(())
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = rustix::fs::unlinkat(self.dir.as_fd(), self.tmp.as_str(), AtFlags::empty());
        }
    }
}

/// Atomically writes `data` to `path`. Creates the file if needed (the
/// parent must exist); replaces only regular files and keeps their mode
/// and owner.
pub fn write_text(root: &Root, path: &RelPath, data: &[u8]) -> Result<(), FileError> {
    let (dir, name) = open_parent(root, path)?;
    let (mode, owner) = match lstat_at(dir.as_fd(), name)? {
        Some(m) if m.file_type().is_symlink() => return Err(FileError::Symlink),
        Some(m) if !m.is_file() => return Err(FileError::NotAFile),
        Some(m) => (m.mode() & 0o777, Some((m.uid(), m.gid()))),
        None => {
            validate_new_name(name)?;
            (0o644, None)
        }
    };
    let (tmp, mut file) = TempFile::create(Arc::new(dir), name, mode, owner)?;
    file.write_all(data)?;
    file.sync_all()?;
    tmp.commit(true)
}

/// Prepares an upload into the folder `dir`: validates the name and
/// returns a temporary file to stream into.
pub fn prepare_upload(
    root: &Root,
    dir: &RelPath,
    name: &str,
    overwrite: bool,
) -> Result<(TempFile, File), FileError> {
    validate_new_name(name)?;
    let dir = open_dir(root, dir.components())?;
    if let Some(m) = lstat_at(dir.as_fd(), name)? {
        if !overwrite || !m.is_file() {
            return Err(FileError::Exists);
        }
    }
    TempFile::create(Arc::new(dir), name, 0o644, None)
}

pub fn mkdir(root: &Root, path: &RelPath) -> Result<(), FileError> {
    let (dir, name) = open_parent(root, path)?;
    validate_new_name(name)?;
    match rustix::fs::mkdirat(dir.as_fd(), name, Mode::from_raw_mode(0o755)) {
        Ok(()) => {}
        Err(Errno::EXIST) => return Err(FileError::Exists),
        Err(e) => return Err(e.into()),
    }
    let new = open_dir_at(dir.as_fd(), name)?;
    give_to_parent_owner(dir.as_fd(), new.as_fd());
    Ok(())
}

/// Renames or moves within the root. Never replaces an existing target.
/// Symlinks are moved as links.
pub fn rename(root: &Root, from: &RelPath, to: &RelPath) -> Result<(), FileError> {
    if to.components().starts_with(from.components()) {
        return Err(FileError::InvalidPath(
            "a folder cannot be moved into itself",
        ));
    }
    let (from_dir, from_name) = open_parent(root, from)?;
    let (to_dir, to_name) = open_parent(root, to)?;
    validate_new_name(to_name)?;
    if lstat_at(from_dir.as_fd(), from_name)?.is_none() {
        return Err(FileError::NotFound);
    }
    let (a, b) = (from_dir.as_fd(), to_dir.as_fd());
    match rustix::fs::renameat_with(a, from_name, b, to_name, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(Errno::EXIST | Errno::NOTEMPTY) => Err(FileError::Exists),
        Err(Errno::NOENT) => Err(FileError::NotFound),
        Err(Errno::INVAL) => {
            if lstat_at(b, to_name)?.is_some() {
                return Err(FileError::Exists);
            }
            match rustix::fs::renameat(a, from_name, b, to_name) {
                Ok(()) => Ok(()),
                Err(Errno::INVAL) => Err(FileError::InvalidPath(
                    "a folder cannot be moved into itself",
                )),
                Err(e) => Err(e.into()),
            }
        }
        Err(e) => Err(e.into()),
    }
}

/// Deletes a file, a symlink (the link only) or a folder with everything
/// in it. Never follows symlinks while descending.
pub fn delete(root: &Root, path: &RelPath) -> Result<(), FileError> {
    let (dir, name) = open_parent(root, path)?;
    let name = CString::new(name).map_err(|_| FileError::InvalidPath("NUL in path"))?;
    remove_at(dir.as_fd(), &name, 0)
}

fn remove_at(dir: BorrowedFd<'_>, name: &CStr, depth: usize) -> Result<(), FileError> {
    let m = lstat_at(dir, name)?.ok_or(FileError::NotFound)?;
    if !m.is_dir() {
        return rustix::fs::unlinkat(dir, name, AtFlags::empty()).map_err(Into::into);
    }
    if depth >= MAX_DELETE_DEPTH {
        return Err(FileError::TooDeep);
    }
    let sub = match rustix::fs::openat(dir, name, DIR_FLAGS, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::LOOP | Errno::NOTDIR) => return Err(FileError::Symlink),
        Err(e) => return Err(e.into()),
    };
    let mut names = Vec::new();
    for entry in Dir::read_from(&sub)? {
        let entry = entry?;
        let n = entry.file_name();
        if n != c"." && n != c".." {
            names.push(n.to_owned());
        }
    }
    for n in names {
        remove_at(sub.as_fd(), &n, depth + 1)?;
    }
    rustix::fs::unlinkat(dir, name, AtFlags::REMOVEDIR).map_err(Into::into)
}

/// Opens a file for extraction: must not exist yet (`O_EXCL`), never
/// through a symlink.
pub fn create_new(dir: BorrowedFd<'_>, name: &str) -> Result<File, FileError> {
    match rustix::fs::openat(dir, name, CREATE_FLAGS, Mode::from_raw_mode(0o644)) {
        Ok(fd) => {
            let file = File::from(fd);
            give_to_parent_owner(dir, file.as_fd());
            Ok(file)
        }
        Err(Errno::EXIST) => Err(FileError::Exists),
        Err(e) => Err(e.into()),
    }
}

/// Removes a file created by [`create_new`] after a failed extraction.
pub fn remove_file(dir: BorrowedFd<'_>, name: &str) {
    let _ = rustix::fs::unlinkat(dir, name, AtFlags::empty());
}

/// Whether `comps` exists below `base`; symlinks on the way are refused.
pub fn exists_below(base: BorrowedFd<'_>, comps: &[String]) -> Result<bool, FileError> {
    let Some((last, parents)) = comps.split_last() else {
        return Ok(true);
    };
    let mut fd = rustix::fs::openat(base, ".", DIR_FLAGS, Mode::empty())?;
    for c in parents {
        fd = match open_dir_at(fd.as_fd(), c) {
            Ok(fd) => fd,
            Err(FileError::NotFound) => return Ok(false),
            Err(e) => return Err(e),
        };
    }
    Ok(lstat_at(fd.as_fd(), last.as_str())?.is_some())
}
