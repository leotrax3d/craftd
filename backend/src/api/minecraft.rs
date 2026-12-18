//! Minecraft versions for the "create server" form.

use axum::{extract::State, Json};
use serde::Deserialize;

use super::{servers::validate_version, ApiPath, ApiQuery};
use crate::{
    auth::extract::{AdminUser, CurrentUser},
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

/// A Minecraft account found at Mojang.
#[derive(Debug, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct PlayerProfile {
    /// Name with Mojang's capitalization.
    pub name: String,
    pub uuid: String,
}

/// `GET /api/v1/minecraft/players/{name}`: checks that an account exists
/// (for the first ops and whitelist entries of a new server). Admins only,
/// like server creation; answers come from a cache.
pub async fn player(
    State(state): State<SharedState>,
    AdminUser(_): AdminUser,
    ApiPath(name): ApiPath<String>,
) -> Result<Json<PlayerProfile>, ApiError> {
    let profile = state
        .profiles
        .resolve(&name)
        .await
        .map_err(super::players::profile_error)?
        .ok_or_else(|| ApiError::not_found("player_not_found", "no such Minecraft account"))?;
    Ok(Json(PlayerProfile {
        name: profile.name,
        uuid: profile.uuid.hyphenated().to_string(),
    }))
}
