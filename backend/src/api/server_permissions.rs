//! Per-server permission grants (admin only).
//!
//! Admins implicitly have every permission and owners have all permissions on
//! their servers, so grants only matter for other users. See
//! [`crate::auth::permissions`] for the model.

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use super::{ApiJson, ApiPath, ClientIp};
use crate::{
    auth::{
        extract::AdminUser,
        permissions::{require_server_permission, Permission, Permissions},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        servers::Grant,
        users::Role,
    },
    error::ApiError,
    state::SharedState,
};

/// The permissions a user was granted on a server.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ServerGrant {
    pub user_id: i64,
    pub username: String,
    pub role: Role,
    pub permissions: Vec<Permission>,
}

impl From<Grant> for ServerGrant {
    fn from(g: Grant) -> Self {
        Self {
            user_id: g.user_id,
            username: g.username,
            role: g.role,
            permissions: Permissions::from_bits(g.permissions).list(),
        }
    }
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct SetGrantRequest {
    /// The complete set of permissions; `view` is added automatically. Must
    /// not be empty: use `DELETE` to revoke all access.
    pub permissions: Vec<Permission>,
}

async fn find_server(state: &SharedState, id: Uuid) -> Result<db::servers::ServerRecord, ApiError> {
    db::servers::find(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("server_not_found", "server not found"))
}

fn grants_details(username: &str, perms: Permissions) -> String {
    let names: Vec<String> = perms
        .list()
        .into_iter()
        .map(|p| format!("{p:?}").to_lowercase())
        .collect();
    format!("{username}: {}", names.join(","))
}

/// Grants of all users on the server.
pub async fn list(
    State(state): State<SharedState>,
    AdminUser(actor): AdminUser,
    ApiPath(server_id): ApiPath<Uuid>,
) -> Result<Json<Vec<ServerGrant>>, ApiError> {
    require_server_permission(&state.db, &actor, server_id, Permission::View).await?;
    let grants = db::servers::list_grants(&state.db, server_id).await?;
    Ok(Json(grants.into_iter().map(ServerGrant::from).collect()))
}

/// Sets the permissions of a user on a server, replacing earlier ones.
pub async fn set(
    State(state): State<SharedState>,
    AdminUser(actor): AdminUser,
    ClientIp(ip): ClientIp,
    ApiPath((server_id, user_id)): ApiPath<(Uuid, i64)>,
    ApiJson(req): ApiJson<SetGrantRequest>,
) -> Result<Json<ServerGrant>, ApiError> {
    require_server_permission(&state.db, &actor, server_id, Permission::Settings).await?;
    let perms = Permissions::from_list(&req.permissions);
    if perms.is_empty() {
        return Err(ApiError::bad_request(
            "permissions_empty",
            "select at least one permission, or revoke the access",
        ));
    }

    let server = find_server(&state, server_id).await?;
    let now = db::now();
    let mut tx = db::begin_write(&state.db).await?;
    let user = db::users::find_by_id(&mut *tx, user_id)
        .await?
        .ok_or_else(|| ApiError::not_found("user_not_found", "user not found"))?
        .user;
    if user.role == Role::Admin {
        return Err(ApiError::bad_request(
            "admin_has_all_permissions",
            "admins already have every permission",
        ));
    }
    db::servers::set_grant(&mut *tx, server_id, user_id, perms.bits()).await?;
    let entry = NewEntry::new(Action::ServerPermissionSet, ip)
        .actor(&actor)
        .target_server(server_id, &server.name)
        .details(grants_details(&user.username, perms));
    audit::record(&mut *tx, entry, now).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.username, server = %server_id, user = %user.username, "server permissions set");
    Ok(Json(ServerGrant {
        user_id,
        username: user.username,
        role: user.role,
        permissions: perms.list(),
    }))
}

/// Revokes all of a user's permissions on a server.
pub async fn revoke(
    State(state): State<SharedState>,
    AdminUser(actor): AdminUser,
    ClientIp(ip): ClientIp,
    ApiPath((server_id, user_id)): ApiPath<(Uuid, i64)>,
) -> Result<StatusCode, ApiError> {
    require_server_permission(&state.db, &actor, server_id, Permission::Settings).await?;
    let server = find_server(&state, server_id).await?;
    let mut tx = db::begin_write(&state.db).await?;
    let user = db::users::find_by_id(&mut *tx, user_id)
        .await?
        .ok_or_else(|| ApiError::not_found("user_not_found", "user not found"))?
        .user;
    if !db::servers::delete_grant(&mut *tx, server_id, user_id).await? {
        return Err(ApiError::not_found(
            "grant_not_found",
            "user has no permissions on this server",
        ));
    }
    let entry = NewEntry::new(Action::ServerPermissionRevoke, ip)
        .actor(&actor)
        .target_server(server_id, &server.name)
        .details(user.username.clone());
    audit::record(&mut *tx, entry, db::now()).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.username, server = %server_id, user = %user.username, "server permissions revoked");
    Ok(StatusCode::NO_CONTENT)
}
