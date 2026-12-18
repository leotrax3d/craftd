//! Argon2id password hashing.
//!
//! Hashing runs on the blocking thread pool and is limited to a few
//! concurrent operations, because every hash needs ~19 MiB of memory.

use anyhow::{anyhow, Context};
use argon2::{
    password_hash::{PasswordHasher as _, PasswordVerifier as _},
    Argon2,
};
use tokio::sync::Semaphore;

use super::random_hex;

const MAX_CONCURRENT_HASHES: usize = 2;

pub struct Passwords {
    permits: Semaphore,
    /// Hash of a random password, verified against when a username does not
    /// exist so that the response time does not reveal whether it does.
    dummy_hash: String,
}

impl Passwords {
    pub fn new() -> anyhow::Result<Self> {
        let dummy = random_hex(32).context("failed to generate dummy password")?;
        Ok(Self {
            permits: Semaphore::new(MAX_CONCURRENT_HASHES),
            dummy_hash: hash_blocking(&dummy)?,
        })
    }

    pub async fn hash(&self, password: String) -> anyhow::Result<String> {
        let _permit = self.permits.acquire().await?;
        tokio::task::spawn_blocking(move || hash_blocking(&password)).await?
    }

    /// Verifies `password` against `hash`, or against the dummy hash when
    /// `hash` is `None` (in which case the result is always `false`).
    pub async fn verify(&self, password: String, hash: Option<String>) -> anyhow::Result<bool> {
        let _permit = self.permits.acquire().await?;
        let exists = hash.is_some();
        let hash = hash.unwrap_or_else(|| self.dummy_hash.clone());
        let ok = tokio::task::spawn_blocking(move || {
            Argon2::default()
                .verify_password(password.as_bytes(), hash.as_str())
                .is_ok()
        })
        .await?;
        Ok(exists && ok)
    }
}

fn hash_blocking(password: &str) -> anyhow::Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| anyhow!("password hashing failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::Passwords;

    #[tokio::test]
    async fn hash_and_verify() {
        let p = Passwords::new().expect("init");
        let hash = p.hash("correct horse".into()).await.expect("hash");
        assert!(hash.starts_with("$argon2id$"));
        assert!(p
            .verify("correct horse".into(), Some(hash.clone()))
            .await
            .expect("verify"));
        assert!(!p.verify("wrong".into(), Some(hash)).await.expect("verify"));
        assert!(!p.verify("x".into(), None).await.expect("verify"));
    }
}
