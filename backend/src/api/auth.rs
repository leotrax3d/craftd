//! Login, logout and the current user.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::{
    extract::{ConnectInfo, State},
    http::StatusCode,
    Extension, Json,
};
use serde::Deserialize;
use ts_rs::TS;

use super::ApiJson;
use crate::{
    auth::{
        self,
        backend::{AuthSession, Credentials},
    },
    db::users::User,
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

/// Peer address of the TCP connection, used for rate limiting. Behind a
/// reverse proxy this is the proxy's address; forwarded headers are not
/// trusted.
type PeerAddr = Option<Extension<ConnectInfo<SocketAddr>>>;

pub async fn login(
    State(state): State<SharedState>,
    peer: PeerAddr,
    auth_session: AuthSession,
    ApiJson(body): ApiJson<LoginRequest>,
) -> Result<Json<User>, ApiError> {
    let ip = peer.map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |Extension(c)| c.0.ip());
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
        username,
        password: body.password,
    };
    let Some(user) = auth_session.authenticate(creds).await? else {
        state.limiter.record_failure(&key);
        tracing::info!(%ip, "failed login");
        return Err(invalid_credentials());
    };

    state.limiter.record_success(&key);
    // Issues a fresh session ID (session-fixation protection).
    auth_session.login(&user).await?;
    tracing::info!(user = %user.user.username, %ip, "login");
    Ok(Json(user.user))
}

pub async fn logout(auth_session: AuthSession) -> Result<StatusCode, ApiError> {
    // Deletes the session server-side and expires the cookie.
    auth_session.logout().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn me(auth_session: AuthSession) -> Result<Json<User>, ApiError> {
    let user = auth_session
        .user()
        .await
        .ok_or_else(ApiError::unauthorized)?;
    Ok(Json(user.user))
}
