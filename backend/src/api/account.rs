//! Account security of the logged-in user: TOTP 2FA and backup codes.

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{auth::record_backup_code_use, ApiJson, ClientIp};
use crate::{
    auth::{
        self,
        extract::CurrentUser,
        totp::{self, Factor},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        users::User,
    },
    error::ApiError,
    state::SharedState,
};

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct TotpStatus {
    pub enabled: bool,
    /// Unused backup codes (0 while 2FA is disabled).
    pub backup_codes_left: i64,
}

// No `Debug`: contains a plaintext password.
#[derive(Deserialize, TS)]
#[ts(export)]
pub struct TotpSetupRequest {
    pub password: String,
}

/// A new TOTP secret, shown once while enrolling. It is never returned again.
// No `Debug`: contains the secret.
#[derive(Serialize, TS)]
#[ts(export)]
pub struct TotpSetup {
    /// Base32 secret for manual entry.
    pub secret: String,
    pub otpauth_url: String,
    /// QR code of `otpauth_url` as an SVG document.
    pub qr_svg: String,
}

// No `Debug`: contains a one-time code.
#[derive(Deserialize, TS)]
#[ts(export)]
pub struct TotpEnableRequest {
    pub code: String,
}

/// Re-authentication for sensitive 2FA changes.
// No `Debug`: contains a password and a one-time code.
#[derive(Deserialize, TS)]
#[ts(export)]
pub struct TotpConfirmRequest {
    pub password: String,
    /// A 6-digit TOTP code or a backup code.
    pub code: String,
}

/// New backup codes, shown once. Only their hashes are stored.
// No `Debug`: contains the codes.
#[derive(Serialize, TS)]
#[ts(export)]
pub struct BackupCodes {
    pub codes: Vec<String>,
}

fn invalid_password() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "invalid_current_password",
        "current password is wrong",
    )
}

fn invalid_code() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "invalid_totp_code",
        "invalid authentication code",
    )
}

fn not_enabled() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "totp_not_enabled",
        "two-factor authentication is not enabled",
    )
}

/// Throttles password and code guesses on these endpoints exactly like
/// login attempts: per IP and per account.
pub(super) fn throttle(
    state: &SharedState,
    ip: Option<std::net::IpAddr>,
    key: &str,
) -> Result<(), ApiError> {
    let too_many = |retry_after| ApiError::TooManyAttempts { retry_after };
    if let Some(ip) = ip {
        state.limiter.hit_ip(ip).map_err(too_many)?;
    }
    state.limiter.check_account(key).map_err(too_many)
}

pub(super) async fn check_password(
    state: &SharedState,
    user: &User,
    password: String,
) -> Result<(), ApiError> {
    if password.len() > 4 * auth::PASSWORD_MAX {
        return Err(invalid_password());
    }
    let hash = db::users::find_by_id(&state.db, user.id)
        .await?
        .map(|u| u.password_hash)
        .ok_or_else(ApiError::unauthorized)?;
    if state.passwords.verify(password, Some(hash)).await? {
        Ok(())
    } else {
        Err(invalid_password())
    }
}

pub async fn status(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<TotpStatus>, ApiError> {
    let enabled = db::totp::is_enabled(&state.db, user.id).await?;
    let backup_codes_left = if enabled {
        db::totp::backup_codes_left(&state.db, user.id).await?
    } else {
        0
    };
    Ok(Json(TotpStatus {
        enabled,
        backup_codes_left,
    }))
}

/// Starts enrollment: generates a secret and returns it with a QR code.
/// Requires the current password, so a hijacked session cannot lock the
/// owner out by enabling 2FA with the attacker's device.
pub async fn setup(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<TotpSetupRequest>,
) -> Result<Json<TotpSetup>, ApiError> {
    let key = user.username.to_ascii_lowercase();
    throttle(&state, ip, &key)?;
    if db::totp::is_enabled(&state.db, user.id).await? {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "totp_already_enabled",
            "two-factor authentication is already enabled",
        ));
    }
    if let Err(e) = check_password(&state, &user, req.password).await {
        state.limiter.record_failure(&key);
        return Err(e);
    }
    let secret = totp::generate_secret()?;
    let secret_enc = state.secrets.encrypt(user.id, &secret)?;
    let enrollment = totp::enrollment(secret, &user.username)?;
    if !db::totp::start_enrollment(&state.db, user.id, &secret_enc, db::now()).await? {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "totp_already_enabled",
            "two-factor authentication is already enabled",
        ));
    }
    Ok(Json(TotpSetup {
        secret: enrollment.secret,
        otpauth_url: enrollment.otpauth_url,
        qr_svg: enrollment.qr_svg,
    }))
}

/// Confirms enrollment with a valid code, enables 2FA and returns the
/// backup codes (shown once).
pub async fn enable(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<TotpEnableRequest>,
) -> Result<Json<BackupCodes>, ApiError> {
    let key = user.username.to_ascii_lowercase();
    throttle(&state, ip, &key)?;
    let now = db::now();
    let mut tx = db::begin_write(&state.db).await?;
    let row = db::totp::get(&mut *tx, user.id)
        .await?
        .filter(|r| !r.enabled)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "totp_setup_missing",
                "start the two-factor setup first",
            )
        })?;
    let secret = state.secrets.decrypt(user.id, &row.secret_enc)?;
    let code = match totp::classify(&req.code) {
        totp::Code::Totp(code) => code,
        totp::Code::Backup(_) => return Err(invalid_code()),
    };
    let step = totp::check_code(secret, &user.username, &code, now);
    let ok = match step {
        Some(step) => db::totp::consume_step(&mut tx, user.id, step).await?,
        None => false,
    };
    if !ok {
        tx.rollback().await?;
        state.limiter.record_failure(&key);
        return Err(invalid_code());
    }
    if !db::totp::enable(&mut tx, user.id, now).await? {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "totp_setup_missing",
            "start the two-factor setup first",
        ));
    }
    let (codes, hashes) = totp::generate_backup_codes()?;
    db::totp::replace_backup_codes(&mut tx, user.id, &hashes).await?;
    audit::record(
        &mut *tx,
        NewEntry::new(Action::TotpEnable, ip).actor(&user),
        now,
    )
    .await?;
    tx.commit().await?;
    state.limiter.record_success(&key);
    tracing::info!(user = %user.username, "2FA enabled");
    Ok(Json(BackupCodes { codes }))
}

/// Checks password and a second-factor code for [`disable`] and
/// [`regenerate_backup_codes`], counting failures toward the lockout.
/// On success the open transaction (with the code marked as used) is
/// returned for the caller to finish and commit.
async fn reauthenticate(
    state: &SharedState,
    user: &User,
    ip: Option<std::net::IpAddr>,
    req: TotpConfirmRequest,
    now: i64,
) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>, ApiError> {
    let key = user.username.to_ascii_lowercase();
    throttle(state, ip, &key)?;
    if !db::totp::is_enabled(&state.db, user.id).await? {
        return Err(not_enabled());
    }
    if let Err(e) = check_password(state, user, req.password).await {
        state.limiter.record_failure(&key);
        return Err(e);
    }
    let mut tx = db::begin_write(&state.db).await?;
    let factor = if req.code.len() > 64 {
        None
    } else {
        totp::verify(&mut tx, &state.secrets, user, &req.code, now).await?
    };
    match factor {
        Some(factor) => {
            if factor == Factor::BackupCode {
                record_backup_code_use(&mut tx, user, ip, now).await?;
            }
            state.limiter.record_success(&key);
            Ok(tx)
        }
        None => {
            tx.rollback().await?;
            state.limiter.record_failure(&key);
            Err(invalid_code())
        }
    }
}

/// Disables 2FA. Requires the password and a current code or backup code.
pub async fn disable(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<TotpConfirmRequest>,
) -> Result<StatusCode, ApiError> {
    let now = db::now();
    let mut tx = reauthenticate(&state, &user, ip, req, now).await?;
    db::totp::disable(&mut tx, user.id).await?;
    audit::record(
        &mut *tx,
        NewEntry::new(Action::TotpDisable, ip).actor(&user),
        now,
    )
    .await?;
    tx.commit().await?;
    tracing::info!(user = %user.username, "2FA disabled");
    Ok(StatusCode::NO_CONTENT)
}

/// Replaces all backup codes with new ones. Requires the password and a
/// current code or backup code.
pub async fn regenerate_backup_codes(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<TotpConfirmRequest>,
) -> Result<Json<BackupCodes>, ApiError> {
    let now = db::now();
    let mut tx = reauthenticate(&state, &user, ip, req, now).await?;
    let (codes, hashes) = totp::generate_backup_codes()?;
    db::totp::replace_backup_codes(&mut tx, user.id, &hashes).await?;
    audit::record(
        &mut *tx,
        NewEntry::new(Action::BackupCodesRegenerate, ip).actor(&user),
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(BackupCodes { codes }))
}
