//! `server.properties`: a faithful Java properties parser and writer plus
//! the rules for editing it from the panel.
//!
//! # Faithfulness
//!
//! The file is kept as a list of lines. Comments, blank lines and entries
//! that were not changed are written back byte for byte (including line
//! continuations and the line ending style), so an edit only touches the
//! keys that actually changed. Changed and new entries are written as
//! `key=value` with everything outside ASCII escaped as `\uXXXX`, which
//! every Minecraft version reads correctly. Lines this parser cannot read
//! stay as they are. Unknown keys are never dropped.
//!
//! # Safety
//!
//! File access goes through [`crate::safefile`] (fixed name, no symlinks,
//! atomic write). The keys in [`fields::MANAGED`] are never read into a
//! view and never written.
//!
//! # itzg
//!
//! The image only writes keys for environment variables that are set.
//! craftd sets none of the keys edited here, so edits persist across
//! restarts, see `docs/server-properties.md`.

pub mod fields;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Mutex,
};

use crate::safefile::{self, SafeFileError};

const FILE_NAME: &str = "server.properties";

static EDIT_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error(transparent)]
    Safe(#[from] SafeFileError),
    #[error("server.properties is not valid UTF-8")]
    NotUtf8,
}

#[derive(Debug, Clone)]
struct Entry {
    key: String,
    value: String,
    /// Original text (physical lines joined by `\n`) while unchanged.
    raw: Option<String>,
}

#[derive(Debug, Clone)]
enum Line {
    /// Comment, blank line or something unparsable: kept verbatim.
    Raw(String),
    Entry(Entry),
}

/// A parsed `server.properties`.
#[derive(Debug, Clone, Default)]
pub struct Document {
    lines: Vec<Line>,
    crlf: bool,
}

fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{c}')
}

/// Resolves escapes in `s` into UTF-16 units; `None` for a bad `\u`.
fn unescape(s: &str) -> Option<String> {
    let mut out: Vec<u16> = Vec::new();
    let mut chars = s.chars();
    let push = |c: char, out: &mut Vec<u16>| {
        let mut buf = [0u16; 2];
        out.extend_from_slice(c.encode_utf16(&mut buf));
    };
    while let Some(c) = chars.next() {
        if c != '\\' {
            push(c, &mut out);
            continue;
        }
        match chars.next() {
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if hex.len() != 4 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                out.push(u16::from_str_radix(&hex, 16).ok()?);
            }
            Some('t') => out.push(9),
            Some('n') => out.push(10),
            Some('r') => out.push(13),
            Some('f') => out.push(12),
            Some(other) => push(other, &mut out),
            None => {} // a trailing lone backslash is dropped, as in Java
        }
    }
    String::from_utf16(&out).ok()
}

/// Splits a logical line into raw key and raw value (still escaped).
fn split_key_value(line: &str) -> (&str, &str) {
    let mut end = line.len();
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '=' || c == ':' || is_ws(c) {
            end = i;
            break;
        }
    }
    let key = &line[..end];
    let mut rest = line[end..].trim_start_matches(is_ws);
    if let Some(r) = rest.strip_prefix(['=', ':']) {
        rest = r.trim_start_matches(is_ws);
    }
    (key, rest)
}

fn escape(s: &str, is_key: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{c}' => out.push_str("\\f"),
            ' ' if is_key || i == 0 => out.push_str("\\ "),
            '=' | ':' | '#' | '!' if is_key => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out
}

impl Document {
    pub fn parse(text: &str) -> Self {
        let crlf = text.split('\n').next().is_some_and(|l| l.ends_with('\r'));
        let mut physical: Vec<&str> = text.split('\n').collect();
        if physical.last() == Some(&"") {
            physical.pop();
        }
        let physical: Vec<&str> = physical
            .into_iter()
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();

        let mut lines = Vec::new();
        let mut i = 0;
        while i < physical.len() {
            let first = physical[i];
            i += 1;
            let trimmed = first.trim_start_matches(is_ws);
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
                lines.push(Line::Raw(first.to_string()));
                continue;
            }
            // Join continuation lines (odd number of trailing backslashes).
            let mut raw = first.to_string();
            let mut logical = trimmed.to_string();
            while logical.chars().rev().take_while(|&c| c == '\\').count() % 2 == 1 {
                logical.pop();
                let Some(next) = physical.get(i) else {
                    break;
                };
                i += 1;
                raw.push('\n');
                raw.push_str(next);
                logical.push_str(next.trim_start_matches(is_ws));
            }
            let (k, v) = split_key_value(&logical);
            match (unescape(k), unescape(v)) {
                (Some(key), Some(value)) => lines.push(Line::Entry(Entry {
                    key,
                    value,
                    raw: Some(raw),
                })),
                _ => lines.push(Line::Raw(raw)),
            }
        }
        Self { lines, crlf }
    }

    pub fn render(&self) -> String {
        let eol = if self.crlf { "\r\n" } else { "\n" };
        let mut out = String::new();
        for line in &self.lines {
            let text = match line {
                Line::Raw(t) => t.replace('\n', eol),
                Line::Entry(Entry { raw: Some(r), .. }) => r.replace('\n', eol),
                Line::Entry(e) => format!("{}={}", escape(&e.key, true), escape(&e.value, false)),
            };
            out.push_str(&text);
            out.push_str(eol);
        }
        out
    }

    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.lines.iter().filter_map(|l| match l {
            Line::Entry(e) => Some(e),
            Line::Raw(_) => None,
        })
    }

    /// Value of a key; the last occurrence wins, as in Java.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries()
            .filter(|e| e.key == key)
            .last()
            .map(|e| e.value.as_str())
    }

    /// All keys with their effective value, in file order, each key once.
    pub fn pairs(&self) -> Vec<(&str, &str)> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for e in self.entries() {
            if seen.insert(e.key.as_str()) {
                out.push((e.key.as_str(), self.get(&e.key).unwrap_or_default()));
            }
        }
        out
    }

    /// Sets a value; returns whether anything changed.
    pub fn set(&mut self, key: &str, value: &str) -> bool {
        if self.get(key) == Some(value) {
            return false;
        }
        let last = self
            .lines
            .iter()
            .rposition(|l| matches!(l, Line::Entry(e) if e.key == key));
        let entry = Entry {
            key: key.to_string(),
            value: value.to_string(),
            raw: None,
        };
        match last {
            Some(i) => self.lines[i] = Line::Entry(entry),
            None => self.lines.push(Line::Entry(entry)),
        }
        true
    }

    /// Removes every occurrence of a key; returns whether there was one.
    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.lines.len();
        self.lines
            .retain(|l| !matches!(l, Line::Entry(e) if e.key == key));
        self.lines.len() != before
    }
}

/// Whether the editor shows (and may replace) an entry as a free-form one:
/// not managed, not a known field and expressible within the input rules.
/// Anything else in the file is left alone.
pub fn is_editable_extra(key: &str, value: &str) -> bool {
    !fields::is_managed(key)
        && fields::find(key).is_none()
        && fields::validate_extra_key(key)
        && fields::validate_extra_value(value)
}

/// A requested change.
#[derive(Debug, Default, Clone)]
pub struct Update {
    /// Known fields to set.
    pub fields: BTreeMap<String, String>,
    /// The complete set of free-form entries after the edit.
    pub extra: Vec<(String, String)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum UpdateError {
    /// A craftd-managed key.
    Managed(String),
    /// Key in `fields` that is not a known field.
    UnknownField(String),
    /// Key in `extra` with a bad name, a known field or a duplicate.
    InvalidKey(String),
    Invalid {
        key: String,
        reason: &'static str,
    },
    TooMany,
}

impl Update {
    pub fn validate(&self) -> Result<(), UpdateError> {
        for (key, value) in &self.fields {
            if fields::is_managed(key) {
                return Err(UpdateError::Managed(key.clone()));
            }
            let spec = fields::find(key).ok_or_else(|| UpdateError::UnknownField(key.clone()))?;
            fields::validate_value(spec, value).map_err(|reason| UpdateError::Invalid {
                key: key.clone(),
                reason,
            })?;
        }
        if self.extra.len() > fields::MAX_EXTRA {
            return Err(UpdateError::TooMany);
        }
        let mut seen = BTreeSet::new();
        for (key, value) in &self.extra {
            if fields::is_managed(key) {
                return Err(UpdateError::Managed(key.clone()));
            }
            if !fields::validate_extra_key(key)
                || fields::find(key).is_some()
                || !seen.insert(key.as_str())
            {
                return Err(UpdateError::InvalidKey(key.clone()));
            }
            if !fields::validate_extra_value(value) {
                return Err(UpdateError::Invalid {
                    key: key.clone(),
                    reason: "one line, no control characters, at most 1024 characters",
                });
            }
        }
        Ok(())
    }

    /// Applies a validated update; returns the keys that changed (sorted),
    /// never any values. Managed keys in the file are left alone.
    pub fn apply(&self, doc: &mut Document) -> Vec<String> {
        let mut changed = BTreeSet::new();
        for (key, value) in &self.fields {
            if doc.set(key, value) {
                changed.insert(key.clone());
            }
        }
        let wanted: BTreeSet<&str> = self.extra.iter().map(|(k, _)| k.as_str()).collect();
        let stale: Vec<String> = doc
            .pairs()
            .into_iter()
            .filter(|(k, v)| is_editable_extra(k, v))
            .map(|(k, _)| k)
            .filter(|k| !wanted.contains(k))
            .map(str::to_string)
            .collect();
        for key in stale {
            doc.remove(&key);
            changed.insert(key);
        }
        for (key, value) in &self.extra {
            if doc.set(key, value) {
                changed.insert(key.clone());
            }
        }
        changed.into_iter().collect()
    }
}

/// Reads `server.properties`; a missing file is an empty document.
pub fn read(dir: &Path) -> Result<Option<Document>, FileError> {
    let path = safefile::check_target(dir, FILE_NAME)?;
    read_path(&path)
}

fn read_path(path: &Path) -> Result<Option<Document>, FileError> {
    match safefile::read_text(path) {
        Ok(text) => Ok(text.as_deref().map(Document::parse)),
        Err(SafeFileError::Io(e)) if e.kind() == std::io::ErrorKind::InvalidData => {
            Err(FileError::NotUtf8)
        }
        Err(e) => Err(e.into()),
    }
}

/// Read-modify-write under a process-wide lock. `edit` returns whether to
/// write the document back.
pub fn edit<T>(dir: &Path, edit: impl FnOnce(&mut Document) -> (T, bool)) -> Result<T, FileError> {
    let _guard = EDIT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let path = safefile::check_target(dir, FILE_NAME)?;
    let mut doc = read_path(&path)?.unwrap_or_default();
    let (result, write) = edit(&mut doc);
    if write {
        safefile::write_atomic(dir, &path, doc.render().as_bytes())?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
