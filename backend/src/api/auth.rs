//! Login, logout and the current user.

use std::net::{IpAddr, Ipv4Addr};

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tower_sessions::Session;
use ts_rs::TS;

use super::{ApiJson, ClientIp};
use crate::{
    auth::{
        self,
        backend::{AuthSession, Credentials, SessionUser},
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

// No `Debug`: contains a plaintext password that must never be logged.
#[derive(Deserialize, TS)]
#[ts(export)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

fn invalid_credentials() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
        "invalid username or password",
    )
}

/// Result of the password step.
#[derive(Serialize, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
#[ts(export)]
pub enum LoginResponse {
    /// Signed in.
    Ok { user: User },
    /// The password was correct, but the account has 2FA enabled: the code
    /// must be sent to `/api/v1/auth/login/totp` within
    /// [`PENDING_LOGIN_SECS`]. The session is not authenticated yet.
    TotpRequired,
}

// No `Debug`: contains a one-time code.
#[derive(Deserialize, TS)]
#[ts(export)]
pub struct TotpLoginRequest {
    /// A 6-digit TOTP code or a backup code.
    pub code: String,
}

/// How long the second login step may take after the password step.
pub const PENDING_LOGIN_SECS: i64 = 5 * 60;
const PENDING_LOGIN_KEY: &str = "craftd.pending_2fa";

/// Session state between the password step and the 2FA step. It does not
/// authenticate the session; only `auth_session.login` does that.
#[derive(Serialize, Deserialize)]
struct PendingLogin {
    user_id: i64,
    /// SHA-256 of the password hash: a password change in between voids it.
    password_tag: String,
    expires_at: i64,
}

fn password_tag(password_hash: &str) -> String {
    auth::hex(&Sha256::digest(password_hash.as_bytes()))
}

fn login_expired() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "login_expired",
        "the sign-in has expired, enter your password again",
    )
}

fn invalid_code() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "invalid_totp_code",
        "invalid authentication code",
    )
}

fn client_ip(peer: Option<IpAddr>) -> IpAddr {
    // Without connection info (only in tests) all clients share one bucket.
    peer.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
}

pub async fn login(
    State(state): State<SharedState>,
    ClientIp(peer): ClientIp,
    auth_session: AuthSession,
    session: Session,
    ApiJson(body): ApiJson<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    let ip = client_ip(peer);
    state
        .limiter
        .hit_ip(ip)
        .map_err(|retry_after| ApiError::TooManyAttempts { retry_after })?;

    let username = body.username.trim().to_string();
    // Matches the ASCII-only case folding of `COLLATE NOCASE`.
    let key = username.to_ascii_lowercase();
    state
        .limiter
        .check_account(&key)
        .map_err(|retry_after| ApiError::TooManyAttempts { retry_after })?;

    // Oversized input is rejected before hashing; this reveals nothing
    // about whether the account exists.
    if username.len() > 2 * auth::USERNAME_MAX || body.password.len() > 4 * auth::PASSWORD_MAX {
        state.limiter.record_failure(&key);
        return Err(invalid_credentials());
    }

    let creds = Credentials {
        username: username.clone(),
        password: body.password,
    };
    let Some(user) = auth_session.authenticate(creds).await? else {
        state.limiter.record_failure(&key);
        tracing::info!(%ip, "failed login");
        // Only an existing account is named in the audit log: an unknown
        // "username" may well be a password typed into the wrong field.
        let target = db::users::find_public_by_username(&state.db, &username).await?;
        let mut entry = NewEntry::new(Action::LoginFailed, peer);
        if let Some(target) = &target {
            entry = entry.target_user(target.id, &target.username);
        }
        audit::record(&state.db, entry, db::now()).await?;
        return Err(invalid_credentials());
    };

    complete(state, peer, auth_session, session, user).await
}

pub(super) async fn complete(
    state: SharedState,
    peer: Option<IpAddr>,
    auth_session: AuthSession,
    session: Session,
    user: SessionUser,
) -> Result<Json<LoginResponse>, ApiError> {
    let key = user.user.username.to_ascii_lowercase();
    let ip = client_ip(peer);
    if db::totp::is_enabled(&state.db, user.user.id).await? {
        // The failure counter is deliberately not reset here: it only resets
        // after the second factor, so knowing the password does not buy
        // unlimited code guesses.
        let found = db::users::find_by_id(&state.db, user.user.id)
            .await?
            .ok_or_else(invalid_credentials)?;
        let pending = PendingLogin {
            user_id: user.user.id,
            password_tag: password_tag(&found.password_hash),
            expires_at: db::now() + PENDING_LOGIN_SECS,
        };
        session.cycle_id().await?;
        session.insert(PENDING_LOGIN_KEY, pending).await?;
        return Ok(Json(LoginResponse::TotpRequired));
    }

    state.limiter.record_success(&key);
    audit::record(
        &state.db,
        NewEntry::new(Action::Login, peer).actor(&user.user),
        db::now(),
    )
    .await?;
    // Issues a fresh session ID (session-fixation protection).
    auth_session.login(&user).await?;
    tracing::info!(user = %user.user.username, %ip, "login");
    Ok(Json(LoginResponse::Ok { user: user.user }))
}

/// Second login step for accounts with 2FA. Rate-limited per IP like the
/// password step; wrong codes count toward the account lockout.
pub async fn login_totp(
    State(state): State<SharedState>,
    ClientIp(peer): ClientIp,
    auth_session: AuthSession,
    session: Session,
    ApiJson(body): ApiJson<TotpLoginRequest>,
) -> Result<Json<User>, ApiError> {
    let ip = client_ip(peer);
    state
        .limiter
        .hit_ip(ip)
        .map_err(|retry_after| ApiError::TooManyAttempts { retry_after })?;

    let now = db::now();
    let pending: Option<PendingLogin> = session.get(PENDING_LOGIN_KEY).await?;
    let Some(pending) = pending.filter(|p| p.expires_at > now) else {
        session.remove_value(PENDING_LOGIN_KEY).await?;
        return Err(login_expired());
    };
    let found = db::users::find_by_id(&state.db, pending.user_id).await?;
    let Some(found) = found.filter(|u| password_tag(&u.password_hash) == pending.password_tag)
    else {
        session.remove_value(PENDING_LOGIN_KEY).await?;
        return Err(login_expired());
    };
    let user = found.user.clone();
    let key = user.username.to_ascii_lowercase();
    state
        .limiter
        .check_account(&key)
        .map_err(|retry_after| ApiError::TooManyAttempts { retry_after })?;

    let mut tx = db::begin_write(&state.db).await?;
    let factor = if body.code.len() > 64 {
        None
    } else {
        totp::verify(&mut tx, &state.secrets, &user, &body.code, now).await?
    };
    let Some(factor) = factor else {
        tx.rollback().await?;
        state.limiter.record_failure(&key);
        tracing::info!(%ip, user = %user.username, "failed 2FA code");
        let entry = NewEntry::new(Action::LoginFailed, peer)
            .target_user(user.id, &user.username)
            .details("2fa");
        audit::record(&state.db, entry, now).await?;
        return Err(invalid_code());
    };
    if factor == Factor::BackupCode {
        record_backup_code_use(&mut tx, &user, peer, now).await?;
    }
    let entry = NewEntry::new(Action::Login, peer)
        .actor(&user)
        .details("2fa");
    audit::record(&mut *tx, entry, now).await?;
    tx.commit().await?;

    state.limiter.record_success(&key);
    session.remove_value(PENDING_LOGIN_KEY).await?;
    // Issues a fresh session ID (session-fixation protection).
    auth_session
        .login(&SessionUser::new(user.clone(), &found.password_hash))
        .await?;
    tracing::info!(user = %user.username, %ip, "login with 2FA");
    Ok(Json(user))
}

/// Audit entry for a consumed backup code, with the number left.
pub async fn record_backup_code_use(
    conn: &mut sqlx::SqliteConnection,
    user: &User,
    ip: Option<IpAddr>,
    now: i64,
) -> Result<(), ApiError> {
    let left = db::totp::backup_codes_left(&mut *conn, user.id).await?;
    let entry = NewEntry::new(Action::BackupCodeUsed, ip)
        .actor(user)
        .details(format!("{left} left"));
    audit::record(&mut *conn, entry, now).await?;
    Ok(())
}

pub async fn logout(
    State(state): State<SharedState>,
    ClientIp(ip): ClientIp,
    auth_session: AuthSession,
) -> Result<StatusCode, ApiError> {
    // Deletes the session server-side and expires the cookie.
    if let Some(user) = auth_session.logout().await? {
        audit::record(
            &state.db,
            NewEntry::new(Action::Logout, ip).actor(&user.user),
            db::now(),
        )
        .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn me(CurrentUser(user): CurrentUser) -> Json<User> {
    Json(user)
}
