//! User management (admin only).

use axum::{extract::State, http::StatusCode, Json};
use serde::Deserialize;
use ts_rs::TS;

use super::{ApiJson, ApiPath, ClientIp};
use crate::{
    auth::{
        self,
        backend::{AuthSession, SessionUser},
        extract::AdminUser,
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        users::{ChangeError, Role, UserSummary},
    },
    error::ApiError,
    state::SharedState,
};

// No `Debug`: contains a plaintext password that must never be logged.
#[derive(Deserialize, TS)]
#[ts(export)]
pub struct CreateUserRequest {
    pub username: String,
    pub password: String,
    pub role: Role,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct UpdateRoleRequest {
    pub role: Role,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub custom_role_id: Option<i64>,
}

// No `Debug`: contains a plaintext password that must never be logged.
#[derive(Deserialize, TS)]
#[ts(export)]
pub struct ResetPasswordRequest {
    pub password: String,
}

impl From<ChangeError> for ApiError {
    fn from(e: ChangeError) -> Self {
        match e {
            ChangeError::NotFound => ApiError::not_found("user_not_found", "user not found"),
            ChangeError::LastAdmin => ApiError::new(
                StatusCode::CONFLICT,
                "last_admin",
                "the last admin cannot be removed or demoted",
            ),
            ChangeError::UsernameTaken => ApiError::new(
                StatusCode::CONFLICT,
                "username_taken",
                "username already taken",
            ),
            ChangeError::Db(e) => e.into(),
        }
    }
}

pub async fn list(
    State(state): State<SharedState>,
    AdminUser(_): AdminUser,
) -> Result<Json<Vec<UserSummary>>, ApiError> {
    Ok(Json(db::users::list(&state.db).await?))
}

pub async fn create(
    State(state): State<SharedState>,
    AdminUser(actor): AdminUser,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<CreateUserRequest>,
) -> Result<(StatusCode, Json<UserSummary>), ApiError> {
    let username = req.username.trim();
    auth::validate_username(username)?;
    auth::validate_password(&req.password)?;
    let hash = state.passwords.hash(req.password).await?;

    let now = db::now();
    let mut tx = db::begin_write(&state.db).await?;
    let user = db::users::create(&mut tx, username, &hash, req.role, now).await?;
    let entry = NewEntry::new(Action::UserCreate, ip)
        .actor(&actor)
        .target_user(user.id, &user.username)
        .details(user.role.as_str());
    audit::record(&mut *tx, entry, now).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.username, user = %user.username, "user created");
    Ok((StatusCode::CREATED, Json(user)))
}

pub async fn set_role(
    State(state): State<SharedState>,
    AdminUser(actor): AdminUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<i64>,
    ApiJson(req): ApiJson<UpdateRoleRequest>,
) -> Result<Json<UserSummary>, ApiError> {
    if id == actor.id {
        return Err(ApiError::bad_request(
            "cannot_change_own_role",
            "you cannot change your own role",
        ));
    }
    let now = db::now();
    let mut tx = db::begin_write(&state.db).await?;
    let before = db::users::find_by_id(&mut *tx, id)
        .await?
        .ok_or(ChangeError::NotFound)?;
    let role = if req.custom_role_id.is_some() {
        Role::Viewer
    } else {
        req.role
    };
    let mut user = db::users::set_role(&mut tx, id, role, now).await?;
    let custom_name = if let Some(role_id) = req.custom_role_id {
        let name: String = sqlx::query_scalar("SELECT name FROM custom_roles WHERE id=?")
            .bind(role_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(super::roles::missing)?;
        sqlx::query("UPDATE users SET custom_role_id=? WHERE id=?")
            .bind(role_id)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        user.custom_role_id = Some(role_id);
        Some(name)
    } else {
        None
    };
    let entry = NewEntry::new(Action::UserRoleChange, ip)
        .actor(&actor)
        .target_user(before.user.id, &before.user.username)
        .details(format!(
            "{} -> {}",
            before.user.role.as_str(),
            custom_name.as_deref().unwrap_or(user.role.as_str())
        ));
    audit::record(&mut *tx, entry, now).await?;
    tx.commit().await?;
    Ok(Json(user))
}

/// Sets a new password. All existing sessions of the user stop working; when
/// admins reset their own password, their current session is kept.
pub async fn reset_password(
    State(state): State<SharedState>,
    AdminUser(actor): AdminUser,
    ClientIp(ip): ClientIp,
    auth_session: AuthSession,
    ApiPath(id): ApiPath<i64>,
    ApiJson(req): ApiJson<ResetPasswordRequest>,
) -> Result<StatusCode, ApiError> {
    auth::validate_password(&req.password)?;
    let hash = state.passwords.hash(req.password).await?;

    let now = db::now();
    let mut tx = db::begin_write(&state.db).await?;
    let user = db::users::set_password(&mut tx, id, &hash, now).await?;
    let entry = NewEntry::new(Action::UserPasswordReset, ip)
        .actor(&actor)
        .target_user(user.id, &user.username);
    audit::record(&mut *tx, entry, now).await?;
    tx.commit().await?;

    if id == actor.id {
        auth_session
            .login(&SessionUser::new(user.to_user(), &hash))
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Removes a user's 2FA (enabled or pending) and backup codes, e.g. after
/// they lost their device. Admins disable their own 2FA in their account
/// settings, which requires the password and a code.
pub async fn reset_totp(
    State(state): State<SharedState>,
    AdminUser(actor): AdminUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<i64>,
) -> Result<StatusCode, ApiError> {
    if id == actor.id {
        return Err(ApiError::bad_request(
            "cannot_reset_own_totp",
            "disable your own two-factor authentication in your account settings",
        ));
    }
    let mut tx = db::begin_write(&state.db).await?;
    let user = db::users::find_by_id(&mut *tx, id)
        .await?
        .ok_or(ChangeError::NotFound)?
        .user;
    if !db::totp::disable(&mut tx, id).await? {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "totp_not_enabled",
            "two-factor authentication is not enabled",
        ));
    }
    let entry = NewEntry::new(Action::TotpReset, ip)
        .actor(&actor)
        .target_user(user.id, &user.username);
    audit::record(&mut *tx, entry, db::now()).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.username, user = %user.username, "2FA reset");
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove(
    State(state): State<SharedState>,
    AdminUser(actor): AdminUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<i64>,
) -> Result<StatusCode, ApiError> {
    if id == actor.id {
        return Err(ApiError::bad_request(
            "cannot_delete_self",
            "you cannot delete your own account",
        ));
    }
    let mut tx = db::begin_write(&state.db).await?;
    let user = db::users::delete(&mut tx, id).await?;
    let entry = NewEntry::new(Action::UserDelete, ip)
        .actor(&actor)
        .target_user(user.id, &user.username);
    audit::record(&mut *tx, entry, db::now()).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.username, user = %user.username, "user deleted");
    Ok(StatusCode::NO_CONTENT)
}
