//! Modrinth integration: search, install, update and remove mods and
//! plugins, and resolve modpacks for new servers.
//!
//! # Security model
//!
//! - Only `https://api.modrinth.com/v2/...` is queried, and files are only
//!   downloaded from `https://cdn.modrinth.com` ([`validate_download_url`]).
//!   Redirects are never followed.
//! - IDs, slugs and search text from users are validated or percent-encoded
//!   before they become part of a URL ([`validate_project_ref`]).
//! - A downloaded file must match the SHA-512 Modrinth lists for it, must
//!   not exceed [`MAX_JAR_BYTES`] and needs a plain `.jar` name
//!   ([`validate_filename`]). It is streamed into a temporary file and only
//!   moved into place after verification, through the same `openat` based
//!   file code as the file manager.
//! - Responses are cached in memory; a `429` makes the client stop talking
//!   to Modrinth for the time it asked for.

pub mod client;
pub mod facets;
pub mod http;
pub mod install;
#[cfg(test)]
pub mod tests;

use std::time::Duration;

pub use client::Client;

pub const API_BASE: &str = "https://api.modrinth.com/v2";
pub const CDN_HOST: &str = "cdn.modrinth.com";
/// Largest mod or plugin file craftd downloads.
pub const MAX_JAR_BYTES: u64 = 256 * 1024 * 1024;
/// Largest JSON response read from the API.
pub const MAX_JSON_BYTES: u64 = 8 * 1024 * 1024;
pub const USER_AGENT: &str = concat!(
    "craftd/",
    env!("CARGO_PKG_VERSION"),
    " (github.com/leotrax3d/craftd)"
);
/// Without a `Retry-After` header, back off this long after a `429`.
pub const DEFAULT_BACKOFF: Duration = Duration::from_secs(60);
/// Upper bound for what Modrinth can make us wait.
pub const MAX_BACKOFF: Duration = Duration::from_secs(300);

#[derive(Debug, thiserror::Error)]
pub enum ModrinthError {
    #[error("Modrinth asked to slow down, retry in {0} s")]
    RateLimited(u64),
    #[error("not found on Modrinth")]
    NotFound,
    #[error("Modrinth returned HTTP {0}")]
    Http(u16),
    #[error("cannot reach Modrinth: {0}")]
    Network(String),
    #[error("failed to store the download: {0}")]
    Io(String),
    #[error("unexpected response from Modrinth: {0}")]
    BadResponse(String),
    #[error("the download is larger than allowed")]
    TooLarge,
    #[error("the downloaded file does not match its SHA-512 checksum")]
    HashMismatch,
    #[error("download URL is not on cdn.modrinth.com")]
    UrlNotAllowed,
    #[error("unsafe file name: {0}")]
    UnsafeFilename(String),
    #[error("{0}")]
    Invalid(&'static str),
}

fn is_ref_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_')
}

/// A project ID (`P7dR8mSH`) or slug (`fabric-api`): 2-64 characters of
/// letters, digits, `-` and `_`.
pub fn validate_project_ref(s: &str) -> Result<&str, ModrinthError> {
    if (2..=64).contains(&s.len()) && s.chars().all(is_ref_char) {
        Ok(s)
    } else {
        Err(ModrinthError::Invalid("invalid project id or slug"))
    }
}

/// A version ID such as `bQZpGIz0`.
pub fn validate_version_id(s: &str) -> Result<&str, ModrinthError> {
    if (1..=16).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric()) {
        Ok(s)
    } else {
        Err(ModrinthError::Invalid("invalid version id"))
    }
}

/// Only HTTPS URLs whose host is exactly [`CDN_HOST`]: no user info, port,
/// backslashes, whitespace or control characters.
pub fn validate_download_url(url: &str) -> Result<&str, ModrinthError> {
    let rest = url
        .strip_prefix("https://")
        .ok_or(ModrinthError::UrlNotAllowed)?;
    let (authority, path) = match rest.find('/') {
        Some(i) => rest.split_at(i),
        None => return Err(ModrinthError::UrlNotAllowed),
    };
    let clean = url
        .chars()
        .all(|c| c.is_ascii() && !c.is_ascii_control() && c != ' ' && c != '\\');
    if authority == CDN_HOST && path.len() > 1 && clean {
        Ok(url)
    } else {
        Err(ModrinthError::UrlNotAllowed)
    }
}

/// The name a downloaded file is stored under: ASCII letters, digits and
/// `. _ - + ( ) [ ]` and spaces inside, at most 128 bytes, ending in `.jar`.
/// Never starts with a dot or space and never contains `..`.
pub fn validate_filename(name: &str) -> Result<&str, ModrinthError> {
    let ok = name.len() <= 128
        && name
            .get(name.len().saturating_sub(4)..)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(".jar"))
        && name.len() > 4
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !name.contains("..")
        && name.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '.' | '_' | '-' | '+' | '(' | ')' | '[' | ']' | ' ')
        });
    if ok {
        Ok(name)
    } else {
        Err(ModrinthError::UnsafeFilename(
            name.chars().take(64).collect(),
        ))
    }
}

/// Percent-encodes everything but RFC 3986 unreserved characters.
pub fn url_encode(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}
