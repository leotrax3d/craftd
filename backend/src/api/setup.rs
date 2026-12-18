//! First-run setup: creating the initial admin account.

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{ApiJson, ClientIp};
use crate::{
    auth::{
        self,
        backend::{AuthSession, SessionUser},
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
pub struct SetupStatus {
    /// `true` until the first admin has been created.
    pub needs_setup: bool,
}

// No `Debug`: contains a plaintext password that must never be logged.
#[derive(Deserialize, TS)]
#[ts(export)]
pub struct SetupRequest {
    pub username: String,
    pub password: String,
}

pub async fn status(State(state): State<SharedState>) -> Result<Json<SetupStatus>, ApiError> {
    let needs_setup = !db::users::any_exist(&state.db).await?;
    Ok(Json(SetupStatus { needs_setup }))
}

fn already_done() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "setup_completed",
        "setup has already been completed",
    )
}

/// Creates the first admin and logs them in. Refused once any user exists.
pub async fn create_admin(
    State(state): State<SharedState>,
    ClientIp(ip): ClientIp,
    auth_session: AuthSession,
    ApiJson(req): ApiJson<SetupRequest>,
) -> Result<Json<User>, ApiError> {
    // Cheap early exit; the insert below re-checks atomically.
    if db::users::any_exist(&state.db).await? {
        return Err(already_done());
    }
    let username = req.username.trim();
    auth::validate_username(username)?;
    auth::validate_password(&req.password)?;

    let hash = state.passwords.hash(req.password).await?;
    let user = db::users::create_first_admin(&state.db, username, &hash, db::now())
        .await?
        .ok_or_else(already_done)?;
    tracing::info!(user = %user.username, "initial admin created");
    audit::record(
        &state.db,
        NewEntry::new(Action::Setup, ip)
            .actor(&user)
            .target_user(user.id, &user.username),
        db::now(),
    )
    .await?;

    auth_session
        .login(&SessionUser::new(user.clone(), &hash))
        .await?;
    Ok(Json(user))
}
