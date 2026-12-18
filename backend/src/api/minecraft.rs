//! Minecraft versions for the "create server" form.

use axum::{extract::State, Json};
use serde::Deserialize;

use super::{servers::validate_version, ApiQuery};
use crate::{
    auth::extract::CurrentUser,
    error::ApiError,
    minecraft::versions::{MinecraftVersions, VersionKind},
    state::SharedState,
};

#[derive(Debug, Deserialize)]
pub struct VersionsQuery {
    /// Include snapshots, pre-releases and release candidates.
    #[serde(default)]
    snapshots: bool,
}

/// Versions from Mojang's manifest (cached for an hour), newest first.
/// Releases only unless `?snapshots=true`. Only versions that a server can
/// be created with are listed.
pub async fn versions(
    State(state): State<SharedState>,
    CurrentUser(_): CurrentUser,
    ApiQuery(query): ApiQuery<VersionsQuery>,
) -> Result<Json<MinecraftVersions>, ApiError> {
    let all = state.versions.get().await.map_err(|e| {
        tracing::warn!("Minecraft versions unavailable: {e}");
        ApiError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            "versions_unavailable",
            "the Minecraft version list is currently unavailable",
        )
    })?;
    let mut out = (*all).clone();
    out.versions.retain(|v| {
        (query.snapshots || v.kind == VersionKind::Release) && validate_version(&v.id).is_ok()
    });
    Ok(Json(out))
}
