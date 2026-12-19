//! Reads and edits `whitelist.json`, `ops.json`, `banned-players.json` and
//! `banned-ips.json` in a server's data directory.
//!
//! # Safety
//!
//! - Only the four fixed file names are used; no part of a path comes from
//!   the user. The server directory itself is built from the server UUID.
//! - Symlink refusal and atomic writes come from [`crate::safefile`].
//! - Entries are handled as raw JSON objects, so fields craftd does not
//!   know survive an edit.
//! - Edits are serialized by a process-wide lock (read-modify-write).

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde_json::{json, Value};
use uuid::Uuid;

use super::{format_ban_date, PlayerList};
use crate::safefile::{self, SafeFileError};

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

impl From<SafeFileError> for FileError {
    fn from(e: SafeFileError) -> Self {
        match e {
            SafeFileError::Unsafe => Self::Unsafe,
            SafeFileError::TooLarge => Self::TooLarge,
            SafeFileError::Io(e) => Self::Io(e),
        }
    }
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
    Ok(safefile::check_target(dir, file.file_name())?)
}

fn read_entries(path: &Path) -> Result<Vec<Value>, FileError> {
    let Some(text) = safefile::read_text(path)? else {
        return Ok(Vec::new());
    };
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
    let mut text = serde_json::to_string_pretty(entries).map_err(|_| FileError::Malformed)?;
    text.push('\n');
    Ok(safefile::write_atomic(dir, path, text.as_bytes())?)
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

fn build_entry(list: PlayerList, e: &NewEntry<'_>, expires: Option<i64>) -> Value {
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
            "expires": expires.map(format_ban_date).unwrap_or_else(|| "forever".into()),
            "reason": e.reason.filter(|r| !r.is_empty()).unwrap_or("Banned by an operator."),
        }),
    }
}

/// Adds a player, unless one with the same UUID or name is there already.
pub fn add(dir: &Path, list: PlayerList, entry: &NewEntry<'_>) -> Result<Change, FileError> {
    add_with_expiry(dir, list, entry, None)
}

pub fn add_with_expiry(
    dir: &Path,
    list: PlayerList,
    entry: &NewEntry<'_>,
    expires: Option<i64>,
) -> Result<Change, FileError> {
    let _guard = EDIT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let path = check_target(dir, list.into())?;
    let mut entries = read_entries(&path)?;
    let uuid = entry.uuid.hyphenated().to_string();
    if expires.is_some() && list == PlayerList::Bans {
        entries.retain(|v| {
            let time = v
                .get("expires")
                .and_then(Value::as_str)
                .and_then(|value| jiff::Timestamp::strptime("%Y-%m-%d %H:%M:%S %z", value).ok());
            let matches_player = entry_name(v)
                .is_some_and(|name| name.eq_ignore_ascii_case(entry.name))
                || v.get("uuid")
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.eq_ignore_ascii_case(&uuid));
            !(matches_player && time.is_some_and(|time| time.as_second() <= entry.now))
        });
    }
    let exists = entries.iter().any(|v| {
        v.get("uuid")
            .and_then(Value::as_str)
            .is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
            || entry_name(v).is_some_and(|n| n.eq_ignore_ascii_case(entry.name))
    });
    if exists {
        return Ok(Change::Unchanged);
    }
    entries.push(build_entry(list, entry, expires));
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
    use std::fs;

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
