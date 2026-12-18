//! The server icon (`server-icon.png`): show, replace, remove.
//!
//! Viewing needs `View`; replacing and removing need `Settings`. An upload
//! is never stored as it is, see [`crate::icon`]. Minecraft reads the file
//! when the server starts.

use axum::{
    body::Bytes,
    extract::State,
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use uuid::Uuid;

use super::{initial::normalize_icon, servers::find, ApiPath, ClientIp};
use crate::{
    auth::{
        extract::CurrentUser,
        permissions::{require_server_permission, Permission},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
    },
    error::ApiError,
    icon,
    safefile::SafeFileError,
    state::SharedState,
};

fn file_error(e: SafeFileError) -> ApiError {
    match e {
        SafeFileError::Io(e) => ApiError::Internal(e.into()),
        e => {
            tracing::warn!("server icon refused: {e}");
            ApiError::new(
                StatusCode::CONFLICT,
                "icon_file_invalid",
                "the icon file of the server cannot be used",
            )
        }
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, SafeFileError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .map_err(file_error)
}

/// `GET /api/v1/servers/{id}/icon`
pub async fn get(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Response, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::View).await?;
    find(&state, id).await?;
    let dir = state.paths.server_dir(id);
    let png = blocking(move || icon::read(&dir))
        .await?
        .ok_or_else(|| ApiError::not_found("icon_not_found", "the server has no icon"))?;
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("image/png")),
            // The URL carries the change time, so the browser may keep it.
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=300"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        png,
    )
        .into_response())
}

async fn record(
    state: &SharedState,
    action: Action,
    user: &db::users::User,
    ip: Option<std::net::IpAddr>,
    id: Uuid,
    name: &str,
) -> Result<(), ApiError> {
    let entry = NewEntry::new(action, ip)
        .actor(user)
        .target_server(id, name);
    audit::record(&state.db, entry, db::now()).await?;
    Ok(())
}

/// `PUT /api/v1/servers/{id}/icon`: the body is the image (PNG, JPEG or
/// WebP, up to 1 MiB). The stored icon is a fresh 64x64 PNG.
pub async fn put(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let rec = find(&state, id).await?;
    let png = normalize_icon(body.to_vec()).await?;
    record(&state, Action::ServerIconUpdate, &user, ip, id, &rec.name).await?;
    let dir = state.paths.server_dir(id);
    blocking(move || icon::write(&dir, &png)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/servers/{id}/icon`
pub async fn remove(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let rec = find(&state, id).await?;
    record(&state, Action::ServerIconRemove, &user, ip, id, &rec.name).await?;
    let dir = state.paths.server_dir(id);
    blocking(move || icon::remove(&dir)).await?;
    Ok(StatusCode::NO_CONTENT)
}
