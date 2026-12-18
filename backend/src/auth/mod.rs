//! Authentication: passwords, sessions, login throttling and middleware.
//!
//! Sessions and cookies come from `tower-sessions`, login state from
//! `axum-login`, hashing from `argon2` and IP rate limiting from `governor`.
//! This module only holds the glue around them.

pub mod backend;
pub mod extract;
pub mod limiter;
pub mod middleware;
pub mod password;
pub mod permissions;
pub mod store;
pub mod totp;

use anyhow::anyhow;

use crate::error::ApiError;

pub const USERNAME_MIN: usize = 3;
pub const USERNAME_MAX: usize = 32;
pub const PASSWORD_MIN: usize = 10;
pub const PASSWORD_MAX: usize = 256;

/// `n` random bytes from the OS CSPRNG, hex encoded.
pub fn random_hex(n: usize) -> anyhow::Result<String> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).map_err(|e| anyhow!("OS random generator failed: {e}"))?;
    Ok(hex(&buf))
}

/// A random (version 4) UUID from the OS CSPRNG.
pub fn random_uuid() -> anyhow::Result<uuid::Uuid> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("OS random generator failed: {e}"))?;
    Ok(uuid::Builder::from_random_bytes(bytes).into_uuid())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// Usernames: 3–32 characters from `a-z A-Z 0-9 _ . -`.
pub fn validate_username(username: &str) -> Result<(), ApiError> {
    let len = username.chars().count();
    let ok = (USERNAME_MIN..=USERNAME_MAX).contains(&len)
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if ok {
        Ok(())
    } else {
        Err(ApiError::bad_request(
            "invalid_username",
            format!(
                "username must be {USERNAME_MIN}-{USERNAME_MAX} characters: letters, digits, _ . -"
            ),
        ))
    }
}

pub fn validate_password(password: &str) -> Result<(), ApiError> {
    let len = password.chars().count();
    if (PASSWORD_MIN..=PASSWORD_MAX).contains(&len) {
        Ok(())
    } else {
        Err(ApiError::bad_request(
            "invalid_password",
            format!("password must be {PASSWORD_MIN}-{PASSWORD_MAX} characters"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation() {
        assert!(validate_username("admin").is_ok());
        assert!(validate_username("a.b-c_1").is_ok());
        assert!(validate_username("ab").is_err());
        assert!(validate_username("bad name").is_err());
        assert!(validate_username("ädmin").is_err());
        assert!(validate_password("0123456789").is_ok());
        assert!(validate_password("short").is_err());
        assert!(validate_password(&"x".repeat(PASSWORD_MAX + 1)).is_err());
    }

    #[test]
    fn tokens_are_random_hex() {
        let a = random_hex(32).expect("random");
        assert_eq!(a.len(), 64);
        assert_ne!(a, random_hex(32).expect("random"));
    }
}
