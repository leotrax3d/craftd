//! TOTP two-factor authentication helpers.
//!
//! - Code generation and checking come from `totp-rs` (RFC 6238, SHA-1,
//!   6 digits, 30 s steps, ±1 step of clock skew).
//! - Secrets are encrypted at rest with XChaCha20-Poly1305
//!   (`chacha20poly1305`). The 256-bit key is generated on first start and
//!   kept in `CRAFTD_DATA_DIR/totp.key` with mode 0600. The user id is bound
//!   as associated data, so a ciphertext cannot be moved to another user.
//! - The enrollment QR code is rendered server-side as SVG (`qrcode`); no
//!   external service ever sees the secret.
//! - Backup codes are 80-bit random values; only their SHA-256 is stored.

use std::path::Path;

use anyhow::{anyhow, bail, Context};
use chacha20poly1305::{aead::Aead, Key, KeyInit, XChaCha20Poly1305, XNonce};
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;
use totp_rs::{Builder, Secret, Totp};

use crate::db::{self, users::User};

/// Issuer shown in authenticator apps.
pub const ISSUER: &str = "craftd";
pub const BACKUP_CODE_COUNT: usize = 10;
const KEY_FILE: &str = "totp.key";
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;
const SECRET_LEN: usize = 20;
/// Alphabet for backup codes: RFC 4648 base32, lowercase. It has no `0`, `1`
/// or `8`, so these are mapped to the letters they are confused with.
const BACKUP_ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Encrypts and decrypts TOTP secrets. Deliberately has no `Debug`.
pub struct SecretBox {
    cipher: XChaCha20Poly1305,
}

impl SecretBox {
    fn from_key(key: &[u8; KEY_LEN]) -> Self {
        Self {
            cipher: XChaCha20Poly1305::new(&Key::from(*key)),
        }
    }

    /// Loads the key from `<data_dir>/totp.key`, creating it on first start.
    /// The file must hold exactly 32 bytes; its permissions are tightened to
    /// 0600 if they are looser.
    pub fn load_or_create(data_dir: &Path) -> anyhow::Result<Self> {
        let path = data_dir.join(KEY_FILE);
        match std::fs::read(&path) {
            Ok(bytes) => {
                restrict_permissions(&path)?;
                let key: [u8; KEY_LEN] = bytes.as_slice().try_into().map_err(|_| {
                    anyhow!(
                        "{} is corrupt: expected {KEY_LEN} bytes, found {}",
                        path.display(),
                        bytes.len()
                    )
                })?;
                Ok(Self::from_key(&key))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let key = random_array::<KEY_LEN>()?;
                write_new_private(&path, &key)
                    .with_context(|| format!("failed to create {}", path.display()))?;
                tracing::info!("generated new 2FA encryption key in {}", path.display());
                Ok(Self::from_key(&key))
            }
            Err(e) => Err(e).with_context(|| format!("failed to read {}", path.display())),
        }
    }

    /// A box with a random in-memory key, for tests.
    #[cfg(test)]
    pub fn random() -> Self {
        Self::from_key(&random_array().expect("random"))
    }

    fn aad(user_id: i64) -> Vec<u8> {
        format!("craftd-totp:{user_id}").into_bytes()
    }

    /// Returns `nonce || ciphertext`.
    pub fn encrypt(&self, user_id: i64, plaintext: &[u8]) -> anyhow::Result<Vec<u8>> {
        let nonce = random_array::<NONCE_LEN>()?;
        let aad = Self::aad(user_id);
        let ct = self
            .cipher
            .encrypt(
                &XNonce::from(nonce),
                chacha20poly1305::aead::Payload {
                    msg: plaintext,
                    aad: &aad,
                },
            )
            .map_err(|_| anyhow!("secret encryption failed"))?;
        let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    pub fn decrypt(&self, user_id: i64, blob: &[u8]) -> anyhow::Result<Vec<u8>> {
        if blob.len() <= NONCE_LEN {
            bail!("stored 2FA secret is truncated");
        }
        let (nonce, ct) = blob.split_at(NONCE_LEN);
        let nonce: [u8; NONCE_LEN] = nonce.try_into()?;
        let aad = Self::aad(user_id);
        self.cipher
            .decrypt(
                &XNonce::from(nonce),
                chacha20poly1305::aead::Payload { msg: ct, aad: &aad },
            )
            .map_err(|_| anyhow!("stored 2FA secret cannot be decrypted (wrong totp.key?)"))
    }
}

#[cfg(unix)]
fn write_new_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(data)?;
    f.sync_all()
}

#[cfg(not(unix))]
fn write_new_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    f.write_all(data)?;
    f.sync_all()
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)?.permissions().mode();
    if mode & 0o077 != 0 {
        tracing::warn!(
            "{} was accessible by other users; restricting it to 0600",
            path.display()
        );
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("failed to chmod {}", path.display()))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) -> anyhow::Result<()> {
    Ok(())
}

fn random_array<const N: usize>() -> anyhow::Result<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| anyhow!("OS random generator failed: {e}"))?;
    Ok(buf)
}

/// A new random 160-bit TOTP secret (RFC 4226 recommendation).
pub fn generate_secret() -> anyhow::Result<Vec<u8>> {
    Ok(random_array::<SECRET_LEN>()?.to_vec())
}

fn build(secret: Vec<u8>, username: &str) -> anyhow::Result<Totp> {
    Builder::new()
        .with_secret(Secret::new(secret.into_boxed_slice()))
        .with_issuer(Some(ISSUER))
        .with_account_name(username)
        .build()
        .map_err(|e| anyhow!("invalid TOTP parameters: {e}"))
}

/// What a user needs to add the secret to an authenticator app.
pub struct Enrollment {
    /// Base32 secret for manual entry.
    pub secret: String,
    pub otpauth_url: String,
    /// QR code of `otpauth_url` as a standalone SVG document.
    pub qr_svg: String,
}

pub fn enrollment(secret: Vec<u8>, username: &str) -> anyhow::Result<Enrollment> {
    let totp = build(secret, username)?;
    let otpauth_url = totp
        .to_url()
        .map_err(|e| anyhow!("failed to build otpauth URL: {e}"))?;
    let qr_svg = qrcode::QrCode::new(otpauth_url.as_bytes())
        .map_err(|e| anyhow!("failed to render QR code: {e:?}"))?
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(200, 200)
        .build();
    Ok(Enrollment {
        secret: totp.secret().to_base32(),
        otpauth_url,
        qr_svg,
    })
}

/// Checks a 6-digit code at `now` (unix seconds) and returns the matching
/// time step. Callers must reject steps that were already used.
pub fn check_code(secret: Vec<u8>, username: &str, code: &str, now: i64) -> Option<i64> {
    let totp = build(secret, username).ok()?;
    let now = u64::try_from(now).ok()?;
    totp.check(code, now)
        .and_then(|step| i64::try_from(step).ok())
}

/// A code as typed by the user, classified by its shape.
pub enum Code {
    /// Six digits (spaces removed).
    Totp(String),
    /// Anything else, normalized like [`normalize_backup_code`].
    Backup(String),
}

pub fn classify(input: &str) -> Code {
    let digits: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.len() == 6 && digits.chars().all(|c| c.is_ascii_digit()) {
        Code::Totp(digits)
    } else {
        Code::Backup(normalize_backup_code(input))
    }
}

/// Lowercase, without separators, with look-alike digits mapped to letters.
pub fn normalize_backup_code(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| match c.to_ascii_lowercase() {
            '0' => 'o',
            '1' => 'l',
            '8' => 'b',
            c => c,
        })
        .take(64)
        .collect()
}

pub fn hash_backup_code(normalized: &str) -> Vec<u8> {
    Sha256::digest(normalized.as_bytes()).to_vec()
}

/// [`BACKUP_CODE_COUNT`] new codes formatted as `xxxx-xxxx-xxxx-xxxx`, and
/// their hashes.
pub fn generate_backup_codes() -> anyhow::Result<(Vec<String>, Vec<Vec<u8>>)> {
    let mut codes = Vec::with_capacity(BACKUP_CODE_COUNT);
    let mut hashes = Vec::with_capacity(BACKUP_CODE_COUNT);
    for _ in 0..BACKUP_CODE_COUNT {
        let bytes = random_array::<10>()?;
        let mut bits = bytes
            .iter()
            .fold(0u128, |acc, b| (acc << 8) | u128::from(*b));
        let mut raw = [0u8; 16];
        for c in raw.iter_mut().rev() {
            *c = BACKUP_ALPHABET[(bits & 31) as usize];
            bits >>= 5;
        }
        let raw = String::from_utf8_lossy(&raw).into_owned();
        hashes.push(hash_backup_code(&raw));
        codes.push(format!(
            "{}-{}-{}-{}",
            &raw[0..4],
            &raw[4..8],
            &raw[8..12],
            &raw[12..16]
        ));
    }
    Ok((codes, hashes))
}

/// Which second factor was used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Factor {
    Totp,
    BackupCode,
}

/// Verifies a code typed by a user with enabled 2FA and marks it as used:
/// a TOTP code's time step can never be accepted again (replay protection),
/// a backup code only once. Returns `None` for a wrong or reused code, or if
/// the user has no enabled 2FA. Run it inside a write transaction.
pub async fn verify(
    conn: &mut SqliteConnection,
    secrets: &SecretBox,
    user: &User,
    input: &str,
    now: i64,
) -> anyhow::Result<Option<Factor>> {
    let Some(row) = db::totp::get(&mut *conn, user.id).await? else {
        return Ok(None);
    };
    if !row.enabled {
        return Ok(None);
    }
    match classify(input) {
        Code::Totp(code) => {
            let secret = secrets.decrypt(user.id, &row.secret_enc)?;
            match check_code(secret, &user.username, &code, now) {
                Some(step) if db::totp::consume_step(conn, user.id, step).await? => {
                    Ok(Some(Factor::Totp))
                }
                _ => Ok(None),
            }
        }
        Code::Backup(code) if !code.is_empty() => {
            let used =
                db::totp::use_backup_code(conn, user.id, &hash_backup_code(&code), now).await?;
            Ok(used.then_some(Factor::BackupCode))
        }
        Code::Backup(_) => Ok(None),
    }
}

/// Current code for `secret`, for tests.
#[cfg(test)]
pub fn code_at(secret: &[u8], now: i64) -> String {
    build(secret.to_vec(), "test")
        .expect("totp")
        .generate(now as u64)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_roundtrip_bound_to_user() {
        let b = SecretBox::random();
        let blob = b.encrypt(7, b"secret").expect("encrypt");
        assert!(!blob.windows(6).any(|w| w == b"secret"));
        assert_eq!(b.decrypt(7, &blob).expect("decrypt"), b"secret");
        assert!(b.decrypt(8, &blob).is_err());
        assert!(SecretBox::random().decrypt(7, &blob).is_err());
        assert!(b.decrypt(7, &blob[..10]).is_err());
    }

    #[test]
    fn key_file_is_created_private_and_reused() {
        let dir = std::env::temp_dir().join(format!(
            "craftd-totp-{}",
            crate::auth::random_hex(8).expect("rnd")
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let a = SecretBox::load_or_create(&dir).expect("create");
        let blob = a.encrypt(1, b"x").expect("encrypt");
        let b = SecretBox::load_or_create(&dir).expect("load");
        assert_eq!(b.decrypt(1, &blob).expect("decrypt"), b"x");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join(KEY_FILE);
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
            SecretBox::load_or_create(&dir).expect("load");
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::write(dir.join(KEY_FILE), b"short").expect("write");
        assert!(SecretBox::load_or_create(&dir).is_err());
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn check_code_returns_step_with_skew() {
        let secret = generate_secret().expect("secret");
        let now = 1_700_000_000;
        let code = code_at(&secret, now);
        assert_eq!(check_code(secret.clone(), "u", &code, now), Some(now / 30));
        assert_eq!(
            check_code(secret.clone(), "u", &code, now + 30),
            Some(now / 30)
        );
        assert_eq!(check_code(secret.clone(), "u", &code, now + 90), None);
        assert_eq!(check_code(secret, "u", "abcdef", now), None);
    }

    #[test]
    fn enrollment_has_qr_and_url() {
        let e = enrollment(generate_secret().expect("secret"), "alice").expect("enroll");
        assert!(e.otpauth_url.starts_with("otpauth://totp/craftd:alice?"));
        assert!(e.otpauth_url.contains(&format!("secret={}", e.secret)));
        assert!(e.qr_svg.contains("<svg"));
        assert_eq!(e.secret.len(), 32);
    }

    #[test]
    fn backup_codes_are_unique_and_normalize() {
        let (codes, hashes) = generate_backup_codes().expect("codes");
        assert_eq!(codes.len(), BACKUP_CODE_COUNT);
        let mut sorted = codes.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), BACKUP_CODE_COUNT);
        let code = &codes[0];
        assert_eq!(code.len(), 19);
        let typed = format!(" {} ", code.to_uppercase().replace('-', " "));
        assert_eq!(hash_backup_code(&normalize_backup_code(&typed)), hashes[0]);
        assert!(matches!(classify("123 456"), Code::Totp(c) if c == "123456"));
        assert!(matches!(classify(code), Code::Backup(_)));
        assert_eq!(normalize_backup_code("O0-l1-B8"), "oollbb");
    }
}
