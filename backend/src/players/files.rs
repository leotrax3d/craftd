//! Reads and edits `whitelist.json`, `ops.json`, `banned-players.json` and
//! `banned-ips.json` in a server's data directory.
//!
//! # Safety
//!
//! - Only the four fixed file names are used; no part of a path comes from
//!   the user. The server directory itself is built from the server UUID.
//! - Symlinks are refused (checked with `lstat`): the server directory, the
//!   file and the temporary file must not be links, because the container
//!   can create them.
//! - Writes are atomic: a temporary file next to the target is written,
//!   synced and renamed over it. Mode and owner of the old file are kept so
//!   the container user can still write it.
//! - Entries are handled as raw JSON objects, so fields craftd does not
//!   know survive an edit.
//! - Edits are serialized by a process-wide lock (read-modify-write).

use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde_json::{json, Value};
use uuid::Uuid;

use super::{format_ban_date, PlayerList};

/// Refuse to load files larger than this.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

static EDIT_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("the server directory or a list file is a symlink or not a regular file")]
    Unsafe,
    #[error("the list file is too large")]
    TooLarge,
    #[error("the list file is not a JSON array of objects")]
    Malformed,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Files with player lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListFile {
    Whitelist,
    Ops,
    Bans,
    BannedIps,
}

impl ListFile {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Whitelist => "whitelist.json",
            Self::Ops => "ops.json",
            Self::Bans => "banned-players.json",
            Self::BannedIps => "banned-ips.json",
        }
    }
}

impl From<PlayerList> for ListFile {
    fn from(l: PlayerList) -> Self {
        match l {
            PlayerList::Whitelist => Self::Whitelist,
            PlayerList::Ops => Self::Ops,
            PlayerList::Bans => Self::Bans,
        }
    }
}

/// Opens-free path check: `lstat` must say regular file (or nothing).
fn check_target(dir: &Path, file: ListFile) -> Result<PathBuf, FileError> {
    let dir_meta = fs::symlink_metadata(dir)?;
    if !dir_meta.is_dir() {
        return Err(FileError::Unsafe);
    }
    let path = dir.join(file.file_name());
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => Ok(path),
        Ok(_) => Err(FileError::Unsafe),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(path),
        Err(e) => Err(e.into()),
    }
}

fn read_entries(path: &Path) -> Result<Vec<Value>, FileError> {
    // O_NOFOLLOW closes the gap between the lstat and the open.
    let f = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(FileError::Unsafe),
    };
    if f.metadata()?.len() > MAX_FILE_BYTES {
        return Err(FileError::TooLarge);
    }
    let mut text = String::new();
    f.take(MAX_FILE_BYTES).read_to_string(&mut text)?;
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Array(items)) if items.iter().all(Value::is_object) => Ok(items),
        _ => Err(FileError::Malformed),
    }
}

/// Reads a list file; a missing file is an empty list.
pub fn read(dir: &Path, file: ListFile) -> Result<Vec<Value>, FileError> {
    let path = check_target(dir, file)?;
    read_entries(&path)
}

fn write_atomic(dir: &Path, path: &Path, entries: &[Value]) -> Result<(), FileError> {
    let tmp = dir.join(format!(
        ".{}.craftd-tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("list")
    ));
    // A leftover from a crash. lstat first: never remove through a link.
    if let Ok(m) = fs::symlink_metadata(&tmp) {
        if m.is_file() {
            fs::remove_file(&tmp)?;
        } else {
            return Err(FileError::Unsafe);
        }
    }
    let old = fs::symlink_metadata(path).ok();
    let (mode, uid, gid) = match &old {
        Some(m) => (m.permissions().mode() & 0o777, m.uid(), m.gid()),
        None => {
            let m = fs::symlink_metadata(dir)?;
            (0o644, m.uid(), m.gid())
        }
    };
    let result = (|| -> Result<(), FileError> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp)?;
        let mut text = serde_json::to_string_pretty(entries).map_err(|_| FileError::Malformed)?;
        text.push('\n');
        f.write_all(text.as_bytes())?;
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

/// Name (case-insensitive) of an entry.
fn entry_name(entry: &Value) -> Option<&str> {
    entry.get("name").and_then(Value::as_str)
}

/// What an edit did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Added,
    /// Already on the list (an existing entry is never rewritten).
    Unchanged,
    Removed,
    /// Not on the list.
    NotFound,
}

/// Parameters of a new entry.
pub struct NewEntry<'a> {
    pub uuid: Uuid,
    pub name: &'a str,
    pub reason: Option<&'a str>,
    /// Unix seconds, for ban entries.
    pub now: i64,
}

fn build_entry(list: PlayerList, e: &NewEntry<'_>) -> Value {
    let uuid = e.uuid.hyphenated().to_string();
    match list {
        PlayerList::Whitelist => json!({ "uuid": uuid, "name": e.name }),
        // Level 4 is the default `op-permission-level`.
        PlayerList::Ops => {
            json!({ "uuid": uuid, "name": e.name, "level": 4, "bypassesPlayerLimit": false })
        }
        PlayerList::Bans => json!({
            "uuid": uuid,
            "name": e.name,
            "created": format_ban_date(e.now),
            "source": "craftd",
            "expires": "forever",
            "reason": e.reason.filter(|r| !r.is_empty()).unwrap_or("Banned by an operator."),
        }),
    }
}

/// Adds a player, unless one with the same UUID or name is there already.
pub fn add(dir: &Path, list: PlayerList, entry: &NewEntry<'_>) -> Result<Change, FileError> {
    let _guard = EDIT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let path = check_target(dir, list.into())?;
    let mut entries = read_entries(&path)?;
    let uuid = entry.uuid.hyphenated().to_string();
    let exists = entries.iter().any(|v| {
        v.get("uuid")
            .and_then(Value::as_str)
            .is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
            || entry_name(v).is_some_and(|n| n.eq_ignore_ascii_case(entry.name))
    });
    if exists {
        return Ok(Change::Unchanged);
    }
    entries.push(build_entry(list, entry));
    write_atomic(dir, &path, &entries)?;
    Ok(Change::Added)
}

/// Removes the player with this name, whatever the other fields say.
pub fn remove(dir: &Path, list: PlayerList, name: &str) -> Result<Change, FileError> {
    let _guard = EDIT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let path = check_target(dir, list.into())?;
    let mut entries = read_entries(&path)?;
    let before = entries.len();
    entries.retain(|v| !entry_name(v).is_some_and(|n| n.eq_ignore_ascii_case(name)));
    if entries.len() == before {
        return Ok(Change::NotFound);
    }
    write_atomic(dir, &path, &entries)?;
    Ok(Change::Removed)
}

/// Picks a string field of an entry.
pub fn str_field(entry: &Value, key: &str) -> Option<String> {
    entry.get(key).and_then(Value::as_str).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "craftd-players-{}",
            crate::auth::random_hex(8).expect("rnd")
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn entry(n: u128, name: &str) -> NewEntry<'_> {
        NewEntry {
            uuid: Uuid::from_u128(n),
            name,
            reason: None,
            now: 0,
        }
    }

    #[test]
    fn roundtrip_preserves_unknown_fields() {
        let dir = temp_dir();
        let original = r#"[
  {"uuid": "00000000-0000-0000-0000-000000000009", "name": "Old", "level": 2,
   "bypassesPlayerLimit": true, "custom": {"a": [1, 2]}}
]"#;
        fs::write(dir.join("ops.json"), original).expect("write");

        assert_eq!(
            add(&dir, PlayerList::Ops, &entry(1, "New")).expect("add"),
            Change::Added
        );
        let entries = read(&dir, ListFile::Ops).expect("read");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["custom"], json!({"a": [1, 2]}));
        assert_eq!(entries[0]["level"], 2);
        assert_eq!(entries[1]["name"], "New");
        assert_eq!(entries[1]["level"], 4);

        // Same player again (other capitalization): nothing changes.
        assert_eq!(
            add(&dir, PlayerList::Ops, &entry(2, "NEW")).expect("add"),
            Change::Unchanged
        );
        assert_eq!(
            remove(&dir, PlayerList::Ops, "old").expect("remove"),
            Change::Removed
        );
        assert_eq!(
            remove(&dir, PlayerList::Ops, "old").expect("remove"),
            Change::NotFound
        );
        let entries = read(&dir, ListFile::Ops).expect("read");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["name"], "New");
        // No temporary file is left behind.
        assert!(!dir.join(".ops.json.craftd-tmp").exists());
    }

    #[test]
    fn missing_file_is_empty_and_gets_created() {
        let dir = temp_dir();
        assert!(read(&dir, ListFile::Whitelist).expect("read").is_empty());
        add(&dir, PlayerList::Whitelist, &entry(1, "Alice")).expect("add");
        let entries = read(&dir, ListFile::Whitelist).expect("read");
        assert_eq!(entries[0]["uuid"], "00000000-0000-0000-0000-000000000001");
    }

    #[test]
    fn ban_entries_have_the_vanilla_fields() {
        let dir = temp_dir();
        let e = NewEntry {
            reason: Some("griefing"),
            now: 1_714_566_600,
            ..entry(3, "Eve")
        };
        add(&dir, PlayerList::Bans, &e).expect("add");
        let entries = read(&dir, ListFile::Bans).expect("read");
        assert_eq!(entries[0]["reason"], "griefing");
        assert_eq!(entries[0]["expires"], "forever");
        assert_eq!(entries[0]["created"], "2024-05-01 12:30:00 +0000");
    }

    #[test]
    fn refuses_symlinks_and_malformed_files() {
        let dir = temp_dir();
        let outside = temp_dir().join("secret.json");
        fs::write(&outside, "[]").expect("write");
        std::os::unix::fs::symlink(&outside, dir.join("whitelist.json")).expect("link");
        assert!(matches!(
            read(&dir, ListFile::Whitelist),
            Err(FileError::Unsafe)
        ));
        assert!(matches!(
            add(&dir, PlayerList::Whitelist, &entry(1, "Alice")),
            Err(FileError::Unsafe)
        ));
        assert_eq!(fs::read_to_string(&outside).expect("read"), "[]");

        fs::write(dir.join("ops.json"), "{\"not\": \"an array\"}").expect("write");
        assert!(matches!(
            read(&dir, ListFile::Ops),
            Err(FileError::Malformed)
        ));

        // A symlinked server directory is refused as well.
        let link = temp_dir().join("link");
        std::os::unix::fs::symlink(&dir, &link).expect("link");
        assert!(matches!(read(&link, ListFile::Ops), Err(FileError::Unsafe)));
    }
}
