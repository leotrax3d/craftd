//! Login, logout and the current user.

use std::net::{IpAddr, Ipv4Addr};

use axum::{extract::State, http::StatusCode, Json};
use serde::Deserialize;
use ts_rs::TS;

use super::{ApiJson, ClientIp};
use crate::{
    auth::{
        self,
        backend::{AuthSession, Credentials},
        extract::CurrentUser,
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

pub async fn login(
    State(state): State<SharedState>,
    ClientIp(peer): ClientIp,
    auth_session: AuthSession,
    ApiJson(body): ApiJson<LoginRequest>,
) -> Result<Json<User>, ApiError> {
    // Without connection info (only in tests) all clients share one bucket.
    let ip = peer.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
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
    Ok(Json(user.user))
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
