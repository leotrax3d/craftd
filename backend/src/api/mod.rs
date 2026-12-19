//! REST API routes under `/api/v1`.

mod account;
mod audit;
mod auth;
mod backups;
mod chunky;
mod console;
pub(crate) mod discord;
mod files;
mod gameplay;
mod icon;
mod initial;
mod minecraft;
pub(crate) mod mods;
mod operations;
mod passkeys;
mod players;
mod properties;
mod public_status;
mod roles;
mod schedules;
mod server_import;
mod server_permissions;
mod servers;
mod setup;
mod stats;
#[cfg(test)]
mod tests;
mod update;
mod users;
mod worlds;

use std::{
    convert::Infallible,
    net::{IpAddr, SocketAddr},
};

use axum::{
    extract::{ConnectInfo, DefaultBodyLimit, FromRequest, FromRequestParts},
    http::request::Parts,
    middleware::{from_fn, from_fn_with_state},
    routing::{delete, get, post, put},
    Json, Router,
};
use axum_login::AuthManagerLayerBuilder;
use serde_json::{json, Value};

use crate::{
    auth::{
        backend::Backend,
        middleware::{check_origin, require_auth},
        store::{session_layer, HashedStore},
    },
    error::ApiError,
    state::SharedState,
};

/// JSON extractor whose rejections use the API error format.
#[derive(FromRequest)]
#[from_request(via(axum::Json), rejection(ApiError))]
pub struct ApiJson<T>(pub T);

/// Path extractor whose rejections use the API error format.
#[derive(FromRequestParts)]
#[from_request(via(axum::extract::Path), rejection(ApiError))]
pub struct ApiPath<T>(pub T);

/// Query extractor whose rejections use the API error format.
#[derive(FromRequestParts)]
#[from_request(via(axum::extract::Query), rejection(ApiError))]
pub struct ApiQuery<T>(pub T);

/// The client's IP address, used for rate limiting and the audit log. This
/// is the TCP peer, unless the peer is a trusted proxy (`CRAFTD_TRUSTED_PROXY`),
/// in which case it comes from `X-Forwarded-For`.
pub struct ClientIp(pub Option<IpAddr>);

impl FromRequestParts<SharedState> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Infallible> {
        let ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip())
            .map(|peer| {
                let xff = parts
                    .headers
                    .get_all("x-forwarded-for")
                    .iter()
                    .map(|v| v.to_str().unwrap_or_default());
                state.trusted_proxies.resolve(peer, xff)
            });
        Ok(Self(ip))
    }
}

pub fn router(state: SharedState, store: HashedStore) -> Router {
    // Multipart overhead on top of the file itself.
    let upload_limit =
        usize::try_from(state.max_upload_bytes.saturating_add(1024 * 1024)).unwrap_or(usize::MAX);
    // Everything except health, setup and the login steps requires a session.
    let protected = Router::new()
        .route(
            "/api/v1/servers/{id}/mods/{project_id}/rollback",
            post(mods::rollback),
        )
        .route("/api/v1/alerts", get(operations::alerts))
        .route("/api/v1/account/sessions", get(operations::sessions))
        .route("/api/v1/account/sessions/{id}", delete(operations::revoke))
        .route("/api/v1/account/passkeys", get(passkeys::list))
        .route("/api/v1/account/passkeys/{id}", delete(passkeys::remove))
        .route("/api/v1/account/passkeys/start", post(passkeys::register))
        .route("/api/v1/account/passkeys/finish", post(passkeys::save))
        .route("/api/v1/auth/me", get(auth::me))
        .route("/api/v1/auth/logout", post(auth::logout))
        .route("/api/v1/account/totp", get(account::status))
        .route("/api/v1/account/totp/setup", post(account::setup))
        .route("/api/v1/account/totp/enable", post(account::enable))
        .route("/api/v1/account/totp/disable", post(account::disable))
        .route(
            "/api/v1/account/totp/backup-codes",
            post(account::regenerate_backup_codes),
        )
        // Admin only (enforced by the `AdminUser` extractor in each handler).
        .route("/api/v1/servers/import", post(server_import::import))
        .route("/api/v1/roles", get(roles::list).post(roles::create))
        .route(
            "/api/v1/roles/{id}",
            put(roles::update).delete(roles::remove),
        )
        .route("/api/v1/users", get(users::list).post(users::create))
        .route("/api/v1/users/{id}", delete(users::remove))
        .route("/api/v1/users/{id}/role", put(users::set_role))
        .route("/api/v1/users/{id}/password", put(users::reset_password))
        .route("/api/v1/users/{id}/totp", delete(users::reset_totp))
        .route("/api/v1/discord", get(discord::status).post(discord::save))
        .route("/api/v1/servers/{id}/history", get(servers::history))
        .route(
            "/api/v1/servers/{id}/backup-exclusions",
            get(backups::get_exclusions).put(backups::put_exclusions),
        )
        .route(
            "/api/v1/servers/{id}/gamerules",
            get(gameplay::read).put(gameplay::write),
        )
        .route(
            "/api/v1/servers/{id}/chunky",
            get(chunky::progress).post(chunky::control),
        )
        .route("/api/v1/servers/{id}/chunky/trim", post(chunky::trim))
        .route("/api/v1/servers/{id}/spark", get(gameplay::spark))
        .route(
            "/api/v1/servers/{id}/world",
            get(worlds::overview).post(worlds::import),
        )
        .route("/api/v1/servers/{id}/world/export", get(worlds::export))
        .route("/api/v1/servers/{id}/map", get(worlds::map))
        .route("/api/v1/servers/{id}/terrain", get(worlds::terrain))
        .route("/api/v1/servers/{id}/profile/{name}", get(worlds::profile))
        .route(
            "/api/v1/servers/{id}/ender/{name}",
            get(players::inventory::ender),
        )
        .route("/api/v1/audit", get(audit::list))
        .route(
            "/api/v1/system/update",
            get(update::get).post(update::request),
        )
        // Servers: every handler checks per-server permissions itself.
        .route("/api/v1/servers", get(servers::list).post(servers::create))
        .route("/api/v1/servers/status", get(servers::status_all))
        .route(
            "/api/v1/servers/{id}/visibility",
            get(public_status::visibility).put(public_status::update),
        )
        .route(
            "/api/v1/servers/{id}",
            get(servers::get).delete(servers::remove),
        )
        .route("/api/v1/servers/{id}/status", get(servers::status_one))
        .route(
            "/api/v1/servers/{id}/permissions",
            get(server_permissions::list),
        )
        .route(
            "/api/v1/servers/{id}/permissions/{user_id}",
            put(server_permissions::set).delete(server_permissions::revoke),
        )
        .route(
            "/api/v1/servers/{id}/icon",
            get(icon::get)
                .put(icon::put)
                .delete(icon::remove)
                .layer(DefaultBodyLimit::max(crate::icon::MAX_INPUT_BYTES + 1024)),
        )
        .route("/api/v1/servers/{id}/stats", get(stats::get))
        .route("/api/v1/servers/{id}/stats/players", get(stats::players))
        .route("/api/v1/servers/{id}/players", get(players::list))
        .route("/api/v1/servers/{id}/resources", post(servers::resources))
        .route(
            "/api/v1/servers/{id}/inventory/{name}",
            get(players::inventory::read).post(players::inventory::write),
        )
        .route(
            "/api/v1/servers/{id}/offline-inventory/{name}",
            get(players::offline_inventory::read).post(players::offline_inventory::write),
        )
        .route(
            "/api/v1/servers/{id}/players/discipline",
            post(players::discipline::apply),
        )
        .route("/api/v1/servers/{id}/players/kick", post(players::kick))
        .route("/api/v1/servers/{id}/players/{list}", post(players::add))
        .route(
            "/api/v1/servers/{id}/players/{list}/{name}",
            delete(players::remove),
        )
        .route(
            "/api/v1/servers/{id}/properties",
            get(properties::get).put(properties::put),
        )
        .route(
            "/api/v1/servers/{id}/files",
            get(files::list).delete(files::remove),
        )
        .route(
            "/api/v1/servers/{id}/files/content",
            get(files::read)
                .put(files::write)
                .layer(DefaultBodyLimit::max(files::WRITE_BODY_LIMIT)),
        )
        .route("/api/v1/servers/{id}/files/download", get(files::download))
        .route(
            "/api/v1/servers/{id}/files/upload",
            post(files::upload).layer(DefaultBodyLimit::max(upload_limit)),
        )
        .route("/api/v1/servers/{id}/files/rename", post(files::rename))
        .route("/api/v1/servers/{id}/files/mkdir", post(files::mkdir))
        .route("/api/v1/servers/{id}/files/unzip", post(files::unzip))
        // Backups: every handler checks the Backups permission itself.
        .route("/api/v1/backups", get(backups::list_all))
        .route(
            "/api/v1/backups/settings",
            get(backups::get_settings).put(backups::put_settings),
        )
        .route(
            "/api/v1/servers/{id}/backups",
            get(backups::list_server).post(backups::create),
        )
        .route(
            "/api/v1/servers/{id}/backups/{backup_id}",
            delete(backups::remove),
        )
        .route(
            "/api/v1/servers/{id}/backups/{backup_id}/download",
            get(backups::download),
        )
        .route(
            "/api/v1/servers/{id}/backups/{backup_id}/restore",
            post(backups::restore),
        )
        // Schedules: the permission depends on the kind (Backups or Settings).
        .route(
            "/api/v1/servers/{id}/schedules",
            get(schedules::list).post(schedules::create),
        )
        .route(
            "/api/v1/servers/{id}/schedules/{schedule_id}",
            put(schedules::update).delete(schedules::remove),
        )
        .route(
            "/api/v1/servers/{id}/crash-policy",
            put(schedules::put_crash_policy),
        )
        .route(
            "/api/v1/servers/{id}/autostart",
            put(schedules::put_autostart),
        )
        .route(
            "/api/v1/servers/{id}/mods",
            get(mods::list).post(mods::install),
        )
        .route("/api/v1/servers/{id}/mods/search", get(mods::search))
        .route("/api/v1/servers/{id}/mods/updates", get(mods::updates))
        .route(
            "/api/v1/servers/{id}/mods/check-dependencies",
            post(mods::deps::check),
        )
        .route(
            "/api/v1/servers/{id}/mods/remove-orphans",
            post(mods::deps::remove_orphans),
        )
        .route("/api/v1/servers/{id}/mods/automatic", put(mods::automatic))
        .route(
            "/api/v1/servers/{id}/mods/{project_id}",
            delete(mods::remove),
        )
        .route(
            "/api/v1/servers/{id}/mods/{project_id}/update",
            post(mods::update),
        )
        .route("/api/v1/servers/{id}/start", post(servers::start))
        .route("/api/v1/servers/{id}/stop", post(servers::stop))
        .route("/api/v1/servers/{id}/restart", post(servers::restart))
        .route("/api/v1/servers/{id}/kill", post(servers::kill))
        // WebSocket: the handler checks Origin, then View/Console permissions.
        .route("/api/v1/ws/servers/{id}/console", get(console::connect))
        .route("/api/v1/minecraft/versions", get(minecraft::versions))
        .route("/api/v1/minecraft/players/{name}", get(minecraft::player))
        .route(
            "/api/v1/modrinth/optimization",
            get(mods::optimization::options),
        )
        .route("/api/v1/modrinth/modpacks", get(mods::modpack_search))
        .route(
            "/api/v1/modrinth/modpacks/{project_id}/versions",
            get(mods::modpack_versions),
        )
        .route_layer(from_fn(require_auth));

    let public = Router::new()
        .route("/api/v1/auth/passkey/start", post(passkeys::start))
        .route("/api/v1/auth/passkey/finish", post(passkeys::finish))
        .route("/api/v1/health", get(health))
        .route("/api/v1/public/status", get(public_status::list))
        .route(
            "/api/v1/setup",
            get(setup::status).post(setup::create_admin),
        )
        .route("/api/v1/auth/login", post(auth::login))
        .route("/api/v1/auth/login/totp", post(auth::login_totp));

    let backend = Backend::new(state.db.clone(), state.passwords.clone());
    let auth_layer =
        AuthManagerLayerBuilder::new(backend, session_layer(store, state.secure_cookies)).build();

    public
        .merge(protected)
        .layer(auth_layer)
        // Outermost: reject cross-origin writes before touching the session.
        .layer(from_fn_with_state(state.clone(), check_origin))
        .with_state(state)
}

async fn health() -> Json<Value> {
    let version = option_env!("CRAFTD_BUILD_VERSION")
        .map(|value| value.trim_start_matches('v'))
        .filter(|value| crate::update::parse_version(value).is_some())
        .unwrap_or(env!("CARGO_PKG_VERSION"));
    Json(json!({ "status": "ok", "version": version }))
}
