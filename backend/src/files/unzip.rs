//! Safe ZIP extraction.
//!
//! Before anything is written, every entry is checked:
//!
//! - **Zip slip:** entry names must pass [`RelPath::parse`] (no absolute
//!   paths, `..`, backslashes, NUL) and be UTF-8. Symlink entries and
//!   encrypted entries refuse the whole archive.
//! - **Zip bombs:** entry count, total uncompressed size and per-entry
//!   compression ratio are limited. The declared sizes are not trusted:
//!   extraction reads at most the declared size plus one byte per entry and
//!   fails if an entry is larger.
//! - **No overwrites:** existing files are refused up front, and files are
//!   created with `O_EXCL`; folders that already exist are merged into.
//!   Everything is created below the destination's directory fd with
//!   `O_NOFOLLOW`, so nothing lands outside the server root.
//!
//! On failure, files created so far are removed again (folders stay).

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    os::fd::{AsFd, OwnedFd},
};

use super::{fs, FileError, RelPath, Root};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_entries: usize,
    pub max_total_bytes: u64,
    /// Highest uncompressed/compressed ratio for entries above
    /// [`RATIO_MIN_BYTES`].
    pub max_ratio: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entries: 20_000,
            max_total_bytes: 4 * 1024 * 1024 * 1024,
            max_ratio: 200,
        }
    }
}

/// Entries smaller than this are not ratio-checked (tiny text files
/// compress very well and cannot be a bomb on their own).
pub const RATIO_MIN_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
}

struct Entry {
    index: usize,
    path: RelPath,
    is_dir: bool,
    size: u64,
}

/// Number of entries from the end-of-central-directory record, read before
/// the zip crate parses the central directory into memory. `None` if the
/// record is not found or uses the ZIP64 marker (the crate's count is then
/// checked after parsing).
fn declared_entries(file: &mut File) -> std::io::Result<Option<u64>> {
    let len = file.seek(SeekFrom::End(0))?;
    let tail_len = len.min(22 + 65_535);
    file.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = Vec::new();
    (&mut *file).take(tail_len).read_to_end(&mut tail)?;
    file.seek(SeekFrom::Start(0))?;
    let Some(pos) = tail.windows(4).rposition(|w| w == [0x50, 0x4b, 0x05, 0x06]) else {
        return Ok(None);
    };
    let count = tail
        .get(pos + 10..pos + 12)
        .map(|b| u16::from_le_bytes([b[0], b[1]]));
    Ok(match count {
        Some(0xFFFF) | None => None,
        Some(n) => Some(u64::from(n)),
    })
}

fn plan<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    limits: Limits,
) -> Result<Vec<Entry>, FileError> {
    if archive.len() > limits.max_entries {
        return Err(FileError::ArchiveRefused("too many entries"));
    }
    let mut entries = Vec::with_capacity(archive.len());
    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let f = archive
            .by_index_raw(index)
            .map_err(|_| FileError::ArchiveRefused("damaged archive"))?;
        if f.encrypted() {
            return Err(FileError::ArchiveRefused("encrypted entries"));
        }
        if f.is_symlink() {
            return Err(FileError::ArchiveRefused("symlink entries"));
        }
        let name = std::str::from_utf8(f.name_raw())
            .map_err(|_| FileError::ArchiveRefused("entry name is not UTF-8"))?;
        let is_dir = name.ends_with('/');
        let path = RelPath::parse(name.strip_suffix('/').unwrap_or(name))
            .map_err(|_| FileError::ArchiveRefused("unsafe entry name"))?;
        if path.is_root() {
            return Err(FileError::ArchiveRefused("unsafe entry name"));
        }
        let size = if is_dir { 0 } else { f.size() };
        total = total.checked_add(size).ok_or(FileError::ArchiveTooLarge)?;
        if total > limits.max_total_bytes {
            return Err(FileError::ArchiveTooLarge);
        }
        if size >= RATIO_MIN_BYTES && size / f.compressed_size().max(1) > limits.max_ratio {
            return Err(FileError::ArchiveTooLarge);
        }
        entries.push(Entry {
            index,
            path,
            is_dir,
            size,
        });
    }
    Ok(entries)
}

/// Extracts the archive at `archive` into the folder `dest`.
pub fn extract(
    root: &Root,
    archive: &RelPath,
    dest: &RelPath,
    limits: Limits,
) -> Result<Stats, FileError> {
    let (mut file, _) = fs::open_file(root, archive)?;
    if let Some(n) = declared_entries(&mut file)? {
        if n > limits.max_entries as u64 {
            return Err(FileError::ArchiveRefused("too many entries"));
        }
    }
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|_| FileError::ArchiveRefused("not a valid ZIP archive"))?;
    let entries = plan(&mut zip, limits)?;
    let dest_fd = fs::open_dir(root, dest.components())?;

    for e in entries.iter().filter(|e| !e.is_dir) {
        if fs::exists_below(dest_fd.as_fd(), e.path.components())? {
            return Err(FileError::Exists);
        }
    }

    let mut created: Vec<(OwnedFd, String)> = Vec::new();
    let result = write_entries(&mut zip, &entries, &dest_fd, limits, &mut created);
    if result.is_err() {
        for (dir, name) in &created {
            fs::remove_file(dir.as_fd(), name);
        }
    }
    result
}

fn write_entries<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    entries: &[Entry],
    dest: &OwnedFd,
    limits: Limits,
    created: &mut Vec<(OwnedFd, String)>,
) -> Result<Stats, FileError> {
    let mut stats = Stats::default();
    for e in entries {
        if e.is_dir {
            fs::ensure_dir(dest.as_fd(), e.path.components())?;
            stats.dirs += 1;
            continue;
        }
        let Some((parents, name)) = e.path.split_last() else {
            continue;
        };
        let dir = fs::ensure_dir(dest.as_fd(), parents)?;
        let mut out = fs::create_new(dir.as_fd(), name)?;
        created.push((dir, name.to_string()));
        let reader = zip
            .by_index(e.index)
            .map_err(|_| FileError::ArchiveRefused("damaged archive"))?;
        // Never trust the declared size: read one byte more to notice lies.
        let written = std::io::copy(&mut reader.take(e.size + 1), &mut out).map_err(|err| {
            if err.kind() == std::io::ErrorKind::InvalidData {
                FileError::ArchiveRefused("damaged archive")
            } else {
                err.into()
            }
        })?;
        if written > e.size {
            return Err(FileError::ArchiveTooLarge);
        }
        stats.bytes += written;
        if stats.bytes > limits.max_total_bytes {
            return Err(FileError::ArchiveTooLarge);
        }
        stats.files += 1;
    }
    Ok(stats)
}
