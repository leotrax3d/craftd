//! `tar.zst` archives of a server directory, and safe extraction.
//!
//! Everything here blocks; run it with [`run_low_priority`].
//!
//! # Creating
//!
//! The directory is walked from a directory fd with `openat(O_NOFOLLOW)`,
//! like the file manager does, because the container can plant symlinks in
//! its data directory. Symlinks, sockets, FIFOs and devices are **skipped**,
//! never followed or stored. Files are streamed (nothing is read into
//! memory), and a file that grows or shrinks while it is read is cut or
//! zero-padded to the size announced in its header, so the archive stays
//! valid. The archive is written to `<name>.partial`, synced and renamed.
//!
//! # Extracting
//!
//! Archives are untrusted input (a disk can be tampered with). Entries are
//! never unpacked by the `tar` crate; each one is checked and created by
//! hand below a fresh directory fd, like zip extraction in the file manager:
//!
//! - Only regular files and directories are accepted. Symlinks, hard links,
//!   devices and everything else refuse the whole archive.
//! - Entry names must be UTF-8 and pass [`RelPath::parse`]: no absolute
//!   paths, no `.` or `..`, no backslashes or control characters.
//! - Files are created with `O_EXCL | O_NOFOLLOW`, so a duplicate entry or
//!   a name that is already a link cannot write anywhere else.
//! - Entry count and total size are limited.

use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Write},
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::Path,
    sync::atomic::Ordering,
    time::{Duration, UNIX_EPOCH},
};

use rustix::fs::{Dir, Mode};
use tar::{EntryType, Header};

use super::{BackupError, Progress};
use crate::{
    docker::SLEEP_MARKER,
    files::{
        fs::{self, lstat_at, DIR_FLAGS, READ_FLAGS},
        path::{MAX_DEPTH, MAX_NAME_BYTES},
        RelPath, Root,
    },
};

/// zstd compression level: a good ratio at moderate CPU use, which matters
/// on a Raspberry Pi.
const ZSTD_LEVEL: i32 = 3;
/// Read buffer for files.
const READ_BUF: usize = 256 * 1024;
/// Most entries accepted when extracting.
pub const MAX_ENTRIES: u64 = 2_000_000;
/// Most uncompressed bytes accepted when extracting (1 TiB).
pub const MAX_TOTAL_BYTES: u64 = 1 << 40;
/// Niceness of backup threads.
const NICE: i32 = 10;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveStats {
    pub files: u64,
    pub dirs: u64,
    /// Uncompressed bytes of file contents.
    pub bytes: u64,
    /// Entries that were not archived (links, special files, odd names).
    pub skipped: u64,
}

/// Runs blocking work on its own thread at low CPU priority, so that a
/// backup does not compete with the Minecraft servers. A dedicated thread
/// (not the blocking pool) keeps the lowered priority from leaking into
/// other tasks: it ends with the thread.
pub async fn run_low_priority<T, F>(f: F) -> Result<T, BackupError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, BackupError> + Send + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("craftd-backup".to_string())
        .spawn(move || {
            // Per-thread on Linux; failing is harmless.
            let _ = rustix::process::setpriority_process(None, NICE);
            let _ = tx.send(f());
        })
        .map_err(BackupError::Io)?;
    rx.await
        .map_err(|_| BackupError::Internal("backup thread panicked".to_string()))?
}

// --- Creating --------------------------------------------------------------

/// Names craftd itself leaves in a server directory; not worth archiving.
fn is_transient(depth: usize, name: &str) -> bool {
    (depth == 0 && name == SLEEP_MARKER) || (name.starts_with(".craftd-") && name.ends_with(".tmp"))
}

/// Names that [`RelPath`] would refuse on restore are not archived.
fn is_archivable_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.len() <= MAX_NAME_BYTES
        && !name.contains('\\')
        && !name.chars().any(char::is_control)
}

/// Sum of the sizes of all regular files, for the progress bar. Best
/// effort: errors count as zero.
fn measure(dir: BorrowedFd<'_>, prefix: &str, depth: usize, exclusions: &[String]) -> u64 {
    if depth >= MAX_DEPTH {
        return 0;
    }
    let Ok(listing) = Dir::read_from(dir) else {
        return 0;
    };
    let mut total = 0;
    for entry in listing.flatten() {
        let raw = entry.file_name();
        if raw == c"." || raw == c".." {
            continue;
        }
        let Ok(name) = raw.to_str() else { continue };
        let path = format!("{prefix}{name}");
        if is_transient(depth, name) || exclusions.contains(&path) {
            continue;
        }
        let Ok(Some(m)) = lstat_at(dir, raw) else {
            continue;
        };
        if m.is_file() {
            total += m.len();
        } else if m.is_dir() {
            if let Ok(sub) = rustix::fs::openat(dir, raw, DIR_FLAGS, Mode::empty()) {
                total += measure(sub.as_fd(), &format!("{path}/"), depth + 1, exclusions);
            }
        }
    }
    total
}

/// Yields exactly `remaining` bytes: a file that ends early is padded with
/// zeros, extra data is ignored. Counts bytes for the progress bar.
struct ExactReader<'p> {
    inner: File,
    remaining: u64,
    progress: &'p Progress,
}

impl Read for ExactReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 || buf.is_empty() {
            return Ok(0);
        }
        let want = usize::try_from(self.remaining)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let got = match self.inner.read(&mut buf[..want]) {
            Ok(0) => {
                buf[..want].fill(0);
                want
            }
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => return self.read(buf),
            Err(e) => return Err(e),
        };
        self.remaining -= got as u64;
        self.progress.done.fetch_add(got as u64, Ordering::Relaxed);
        Ok(got)
    }
}

#[cfg(test)]
pub fn tests_exact_reader(inner: File, size: u64, progress: &Progress) -> impl Read + '_ {
    ExactReader {
        inner,
        remaining: size,
        progress,
    }
}

struct Walk<'p, W: Write> {
    tar: tar::Builder<W>,
    progress: &'p Progress,
    exclusions: &'p [String],
    stats: ArchiveStats,
}

fn header(kind: EntryType, size: u64, mode: u32, mtime: i64) -> Header {
    let mut h = Header::new_gnu();
    h.set_entry_type(kind);
    h.set_size(size);
    h.set_mode(mode & 0o7777);
    h.set_mtime(u64::try_from(mtime).unwrap_or(0));
    // Ownership is decided on restore, not by whoever ran the container.
    h.set_uid(0);
    h.set_gid(0);
    h
}

impl<W: Write> Walk<'_, W> {
    fn dir(&mut self, dir: BorrowedFd<'_>, prefix: &str, depth: usize) -> Result<(), BackupError> {
        let mut names = Vec::new();
        for entry in Dir::read_from(dir)? {
            let entry = entry?;
            let raw = entry.file_name();
            if raw != c"." && raw != c".." {
                names.push(raw.to_owned());
            }
        }
        // A stable order makes archives reproducible and easier to compare.
        names.sort();
        for raw in names {
            let Ok(name) = raw.to_str() else {
                self.stats.skipped += 1;
                continue;
            };
            if is_transient(depth, name) {
                continue;
            }
            if !is_archivable_name(name) || depth + 1 >= MAX_DEPTH {
                self.stats.skipped += 1;
                continue;
            }
            let Some(m) = lstat_at(dir, &*raw).map_err(file_error)? else {
                continue; // removed meanwhile
            };
            let path = format!("{prefix}{name}");
            if self.exclusions.contains(&path) {
                continue;
            }
            if m.is_dir() {
                let sub = match rustix::fs::openat(dir, &*raw, DIR_FLAGS, Mode::empty()) {
                    Ok(fd) => fd,
                    // Swapped for a link or removed since the lstat.
                    Err(
                        rustix::io::Errno::LOOP
                        | rustix::io::Errno::NOTDIR
                        | rustix::io::Errno::NOENT,
                    ) => {
                        self.stats.skipped += 1;
                        continue;
                    }
                    Err(e) => return Err(std::io::Error::from(e).into()),
                };
                let h = header(EntryType::Directory, 0, m.mode(), m.mtime());
                self.tar
                    .append_data(&mut h.clone(), format!("{path}/"), std::io::empty())?;
                self.stats.dirs += 1;
                self.dir(sub.as_fd(), &format!("{path}/"), depth + 1)?;
            } else if m.is_file() {
                self.file(dir, &raw, &path)?;
            } else {
                // Symlinks, sockets, FIFOs, devices.
                self.stats.skipped += 1;
            }
        }
        Ok(())
    }

    fn file(
        &mut self,
        dir: BorrowedFd<'_>,
        raw: &std::ffi::CStr,
        path: &str,
    ) -> Result<(), BackupError> {
        let fd = match rustix::fs::openat(dir, raw, READ_FLAGS, Mode::empty()) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::LOOP | rustix::io::Errno::NOENT | rustix::io::Errno::NXIO) => {
                self.stats.skipped += 1;
                return Ok(());
            }
            Err(e) => return Err(std::io::Error::from(e).into()),
        };
        let file = File::from(fd);
        let m = file.metadata()?;
        if !m.is_file() {
            self.stats.skipped += 1;
            return Ok(());
        }
        let size = m.len();
        let reader = BufReader::with_capacity(
            READ_BUF,
            ExactReader {
                inner: file,
                remaining: size,
                progress: self.progress,
            },
        );
        let mut h = header(EntryType::Regular, size, m.mode(), m.mtime());
        self.tar.append_data(&mut h, path, reader)?;
        self.stats.files += 1;
        self.stats.bytes += size;
        Ok(())
    }
}

fn file_error(e: crate::files::FileError) -> BackupError {
    use crate::files::FileError;
    match e {
        FileError::Io(e) => BackupError::Io(e),
        FileError::RootInvalid | FileError::Symlink => BackupError::ServerDirInvalid,
        _ => BackupError::ArchiveRefused("unexpected entry"),
    }
}

/// Archives `server_dir` into `dest` (a `.tar.zst` path that must not
/// exist). On failure nothing is left behind.
pub fn create(
    server_dir: &Path,
    dest: &Path,
    progress: &Progress,
    exclusions: &[String],
) -> Result<(ArchiveStats, u64), BackupError> {
    let root = Root::open(server_dir).map_err(file_error)?;
    progress
        .total
        .store(measure(root.fd(), "", 0, exclusions), Ordering::Relaxed);

    let partial = {
        let mut name = dest.as_os_str().to_owned();
        name.push(".partial");
        std::path::PathBuf::from(name)
    };
    let result = write_archive(&root, &partial, progress, exclusions).and_then(|(stats, file)| {
        file.sync_all()?;
        std::fs::rename(&partial, dest)?;
        let size = std::fs::metadata(dest)?.len();
        Ok((stats, size))
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

fn write_archive(
    root: &Root,
    partial: &Path,
    progress: &Progress,
    exclusions: &[String],
) -> Result<(ArchiveStats, File), BackupError> {
    // Backups can hold secrets (RCON password in server.properties).
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(partial)?;
    let out = BufWriter::with_capacity(READ_BUF, file);
    let mut enc = zstd::stream::write::Encoder::new(out, ZSTD_LEVEL)?;
    enc.include_checksum(true)?;
    let mut walk = Walk {
        tar: tar::Builder::new(enc),
        progress,
        exclusions,
        stats: ArchiveStats::default(),
    };
    walk.dir(root.fd(), "", 0)?;
    let enc = walk.tar.into_inner()?;
    let out = enc.finish()?;
    let file = out.into_inner().map_err(|e| e.into_error())?;
    Ok((walk.stats, file))
}

// --- Extracting ------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct ExtractLimits {
    pub max_entries: u64,
    pub max_total_bytes: u64,
}

impl Default for ExtractLimits {
    fn default() -> Self {
        Self {
            max_entries: MAX_ENTRIES,
            max_total_bytes: MAX_TOTAL_BYTES,
        }
    }
}

fn open_archive(path: &Path) -> Result<File, BackupError> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(BackupError::ArchiveRefused("not a regular file"));
    }
    Ok(file)
}

/// Checks the name of an archive entry and splits it into components.
/// Directory entries end with `/`.
fn entry_path(raw: &[u8]) -> Result<RelPath, BackupError> {
    let name = std::str::from_utf8(raw)
        .map_err(|_| BackupError::ArchiveRefused("entry name is not UTF-8"))?;
    let name = name.strip_suffix('/').unwrap_or(name);
    let path =
        RelPath::parse(name).map_err(|_| BackupError::ArchiveRefused("unsafe entry name"))?;
    if path.is_root() {
        return Err(BackupError::ArchiveRefused("unsafe entry name"));
    }
    Ok(path)
}

/// Extracts `archive` into the new directory `dest` (which must not exist).
/// `dest` gets the owner and mode of `like` (the live server directory), so
/// the container user can write what is restored. On error the caller
/// removes `dest`.
pub fn extract(
    archive: &Path,
    dest: &Path,
    like: &Path,
    progress: &Progress,
    limits: ExtractLimits,
) -> Result<ArchiveStats, BackupError> {
    let decoder = zstd::stream::read::Decoder::new(BufReader::with_capacity(
        READ_BUF,
        open_archive(archive)?,
    ))
    .map_err(|_| BackupError::ArchiveRefused("not a zstd archive"))?;
    let mut tar = tar::Archive::new(decoder);

    std::fs::create_dir(dest)?;
    if let Ok(m) = std::fs::symlink_metadata(like) {
        let _ = std::os::unix::fs::chown(dest, Some(m.uid()), Some(m.gid()));
        let _ = std::fs::set_permissions(dest, std::fs::Permissions::from_mode(m.mode() & 0o7777));
    }
    let root = Root::open(dest).map_err(file_error)?;
    let dest_fd = rustix::fs::openat(root.fd(), ".", DIR_FLAGS, Mode::empty())
        .map_err(std::io::Error::from)?;

    let mut stats = ArchiveStats::default();
    let mut entries = 0u64;
    for entry in tar.entries().map_err(corrupt)? {
        let mut entry = entry.map_err(corrupt)?;
        entries += 1;
        if entries > limits.max_entries {
            return Err(BackupError::ArchiveRefused("too many entries"));
        }
        let kind = entry.header().entry_type();
        match kind {
            EntryType::Directory | EntryType::Regular => {}
            // Metadata for the archive as a whole; carries no file.
            EntryType::XGlobalHeader => continue,
            _ => return Err(BackupError::ArchiveRefused("unsupported entry type")),
        }
        let path = entry_path(&entry.path_bytes())?;
        if kind == EntryType::Directory {
            fs::ensure_dir(dest_fd.as_fd(), path.components()).map_err(unsafe_entry)?;
            stats.dirs += 1;
            continue;
        }
        let size = entry.header().size().map_err(corrupt)?;
        stats.bytes = stats.bytes.saturating_add(size);
        if stats.bytes > limits.max_total_bytes {
            return Err(BackupError::ArchiveRefused("archive too large"));
        }
        let mode = entry.header().mode().unwrap_or(0o644);
        let mtime = entry.header().mtime().unwrap_or(0);
        let Some((parents, name)) = path.split_last() else {
            continue;
        };
        let parent: OwnedFd = fs::ensure_dir(dest_fd.as_fd(), parents).map_err(unsafe_entry)?;
        let mut out = fs::create_new(parent.as_fd(), name).map_err(unsafe_entry)?;
        let written = copy_counted(&mut entry, &mut out, progress)?;
        if written != size {
            return Err(BackupError::ArchiveRefused("damaged archive"));
        }
        let exec = mode & 0o100 != 0;
        out.set_permissions(std::fs::Permissions::from_mode(if exec {
            0o755
        } else {
            0o644
        }))?;
        let _ = out.set_modified(UNIX_EPOCH + Duration::from_secs(mtime));
        stats.files += 1;
    }
    Ok(stats)
}

fn corrupt(_: std::io::Error) -> BackupError {
    BackupError::ArchiveRefused("damaged archive")
}

fn unsafe_entry(e: crate::files::FileError) -> BackupError {
    use crate::files::FileError;
    match e {
        FileError::Io(e) => BackupError::Io(e),
        _ => BackupError::ArchiveRefused("unsafe entry"),
    }
}

fn copy_counted(
    from: &mut impl Read,
    to: &mut impl Write,
    progress: &Progress,
) -> Result<u64, BackupError> {
    let mut buf = vec![0u8; 128 * 1024];
    let mut total = 0u64;
    loop {
        let n = from.read(&mut buf).map_err(corrupt)?;
        if n == 0 {
            return Ok(total);
        }
        to.write_all(&buf[..n])?;
        total += n as u64;
        progress.done.fetch_add(n as u64, Ordering::Relaxed);
    }
}

// --- Swapping ----------------------------------------------------------------

/// Puts the directory `fresh` in place of `live` and returns where the old
/// data is now (`None` if there was none).
///
/// The two are exchanged atomically (`renameat2(RENAME_EXCHANGE)`), so
/// there is no moment without a server directory; the old data then moves
/// to `previous`. On filesystems without exchange the old directory is
/// renamed away first and moved back if the second rename fails. All three
/// paths must be on the same filesystem.
pub fn swap(
    live: &Path,
    fresh: &Path,
    previous: &Path,
) -> std::io::Result<Option<std::path::PathBuf>> {
    use rustix::{
        fs::{renameat_with, RenameFlags, CWD},
        io::Errno,
    };
    match renameat_with(CWD, fresh, CWD, live, RenameFlags::EXCHANGE) {
        // `fresh` holds the old data now.
        Ok(()) => {
            return Ok(Some(match std::fs::rename(fresh, previous) {
                Ok(()) => previous.to_path_buf(),
                Err(_) => fresh.to_path_buf(),
            }))
        }
        Err(Errno::NOENT) if std::fs::symlink_metadata(live).is_err() => {
            std::fs::rename(fresh, live)?;
            return Ok(None);
        }
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {}
        Err(e) => return Err(e.into()),
    }
    std::fs::rename(live, previous)?;
    if let Err(e) = std::fs::rename(fresh, live) {
        let _ = std::fs::rename(previous, live);
        return Err(e);
    }
    Ok(Some(previous.to_path_buf()))
}
