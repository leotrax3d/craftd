//! Whitelist, ops and bans of a server.
//!
//! Every handler first calls [`require_server_permission`] with
//! [`Permission::Players`]. The change itself is applied through RCON if
//! the server is running and by editing the JSON files otherwise, see
//! [`crate::players`] for the rules. Every change is written to the audit
//! log before it is applied.

use std::net::{IpAddr, SocketAddr};

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
use uuid::Uuid;

use super::{servers::find, ApiJson, ApiPath, ClientIp};
use crate::{
    auth::{
        extract::CurrentUser,
        permissions::{require_server_permission, Permission},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        servers::ServerRecord,
        users::User,
    },
    docker::{Managed, ServerStatus},
    error::ApiError,
    live,
    minecraft::ping,
    players::{
        choose_method,
        files::{self, Change, FileError, ListFile},
        mojang::ProfileError,
        summarize_online, validate_name, validate_reason, Method, OnlineSource, PlayerList,
    },
    rcon::{self, RconError},
    state::SharedState,
};

/// How many recently seen names the player view lists.
const RECENT_PLAYERS: i64 = 30;

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct PlayerEntry {
    pub uuid: Option<String>,
    pub name: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct OpEntry {
    pub uuid: Option<String>,
    pub name: String,
    pub level: Option<u32>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct BanEntry {
    pub uuid: Option<String>,
    pub name: String,
    pub reason: Option<String>,
    pub created: Option<String>,
    pub source: Option<String>,
    pub expires: Option<String>,
}

/// IP bans are read-only.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct IpBanEntry {
    pub ip: String,
    pub reason: Option<String>,
    pub created: Option<String>,
    pub expires: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct PlayersView {
    pub status: ServerStatus,
    /// How changes would be applied right now; `None` while the server is
    /// starting, stopping or paused (changes are refused).
    pub method: Option<Method>,
    /// Names of the players online; `None` if the server is not up or RCON
    /// did not answer (see `online_source`).
    pub online: Option<Vec<String>>,
    /// Number of players online, from RCON or, if RCON failed, the server
    /// list ping (then without names).
    pub online_count: Option<u32>,
    /// Where `online` and `online_count` came from, or why they are empty.
    pub online_source: OnlineSource,
    /// Players seen on this server recently (from the statistics), newest
    /// first. For name suggestions.
    pub recent: Vec<String>,
    pub whitelist: Vec<PlayerEntry>,
    pub ops: Vec<OpEntry>,
    pub bans: Vec<BanEntry>,
    pub ip_bans: Vec<IpBanEntry>,
}

#[derive(Debug, Deserialize)]
pub struct AddRequest {
    name: String,
    /// Ban reason (ignored for the other lists).
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct KickRequest {
    name: String,
    reason: Option<String>,
}

/// What a change did.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ChangeResult {
    pub method: Method,
    /// The server's reply when applied through RCON.
    pub output: Option<String>,
}

fn invalid_name() -> ApiError {
    ApiError::bad_request(
        "invalid_player_name",
        "player names have 3 to 16 characters: letters, digits and underscore",
    )
}

fn invalid_reason() -> ApiError {
    ApiError::bad_request(
        "invalid_reason",
        "the reason is too long or contains control characters",
    )
}

fn busy() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "server_busy",
        "the server is changing state; try again in a moment",
    )
}

fn files_error(e: FileError) -> ApiError {
    match e {
        FileError::Io(e) => ApiError::Internal(e.into()),
        e => {
            tracing::warn!("player list file refused: {e}");
            ApiError::new(
                StatusCode::CONFLICT,
                "player_files_invalid",
                "a player list file of the server cannot be used",
            )
        }
    }
}

pub(super) fn profile_error(e: ProfileError) -> ApiError {
    match e {
        ProfileError::InvalidName => invalid_name(),
        ProfileError::Unavailable(msg) => {
            tracing::warn!("Mojang profile lookup failed: {msg}");
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "profile_unavailable",
                "the player could not be looked up at Mojang right now",
            )
        }
    }
}

fn rcon_error(e: &RconError) -> ApiError {
    let (status, code) = match e {
        RconError::Timeout => (StatusCode::GATEWAY_TIMEOUT, "rcon_timeout"),
        RconError::AuthFailed => (StatusCode::BAD_GATEWAY, "rcon_auth_failed"),
        _ => (StatusCode::BAD_GATEWAY, "rcon_unavailable"),
    };
    ApiError::new(status, code, "the server's RCON did not accept the command")
}

/// Runs one command over the server's shared RCON connection.
pub(super) async fn rcon_exec(
    state: &SharedState,
    id: Uuid,
    managed: &Managed,
    command: &str,
) -> Result<String, ApiError> {
    let command = rcon::validate_command(command).map_err(|_| invalid_name())?;
    let password = db::servers::rcon_password(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("server without rcon password")))?;
    let ip = managed
        .ip()
        .ok_or_else(|| rcon_error(&RconError::Io(std::io::ErrorKind::NotConnected.into())))?;
    let out = state
        .rcon
        .exec(id, SocketAddr::new(ip, rcon::PORT), &password, command)
        .await
        .map_err(|e| rcon_error(&e))?;
    Ok(rcon::strip_formatting(&out.text).trim().to_string())
}

/// Permission check plus everything needed to act on the server.
pub(super) async fn context(
    state: &SharedState,
    user: &User,
    id: Uuid,
) -> Result<(ServerRecord, ServerStatus, Option<Managed>), ApiError> {
    require_server_permission(&state.db, user, id, Permission::Players).await?;
    let rec = find(state, id).await?;
    let (status, managed) = live::resolve_status(state, id, &rec).await;
    Ok((rec, status, managed))
}

#[allow(clippy::too_many_arguments)]
async fn audit_change(
    state: &SharedState,
    action: Action,
    user: &User,
    ip: Option<IpAddr>,
    id: Uuid,
    server_name: &str,
    details: String,
) -> Result<(), ApiError> {
    let entry = NewEntry::new(action, ip)
        .actor(user)
        .target_server(id, server_name)
        .details(details);
    audit::record(&state.db, entry, db::now()).await?;
    Ok(())
}

fn method_label(m: Method) -> &'static str {
    match m {
        Method::Rcon => "rcon",
        Method::Files => "files",
    }
}

async fn read_file(state: &SharedState, id: Uuid, file: ListFile) -> Result<Vec<Value>, ApiError> {
    let dir = state.paths.server_dir(id);
    tokio::task::spawn_blocking(move || files::read(&dir, file))
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .map_err(files_error)
}

/// `GET /api/v1/servers/{id}/players`
pub async fn list(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<PlayersView>, ApiError> {
    let (rec, status, managed) = context(&state, &user, id).await?;
    let whitelist = read_file(&state, id, ListFile::Whitelist).await?;
    let ops = read_file(&state, id, ListFile::Ops).await?;
    let bans = read_file(&state, id, ListFile::Bans).await?;
    let ip_bans = read_file(&state, id, ListFile::BannedIps).await?;

    // Never wakes a sleeping server: only an awake one is asked. A server
    // that is still starting (health check not yet green) already has
    // players, so it is asked too.
    let awake = matches!(status, ServerStatus::Running | ServerStatus::Starting);
    let (mut reply, mut ping) = (None, None);
    if let (true, Some(m)) = (awake, &managed) {
        reply = rcon_exec(&state, id, m, "list").await.ok();
        if reply.is_none() {
            ping = ping::ping_any(&live::ping_addrs(m, rec.port))
                .await
                .map(|p| p.online);
        }
    }
    let online = summarize_online(awake && managed.is_some(), reply.as_deref(), ping);
    let s = |v: &Value, k: &str| files::str_field(v, k);
    Ok(Json(PlayersView {
        status,
        method: choose_method(status),
        online: online.names,
        online_count: online.count,
        online_source: online.source,
        recent: db::stats::recent_names(&state.db, id, RECENT_PLAYERS).await?,
        whitelist: whitelist
            .iter()
            .filter_map(|v| {
                Some(PlayerEntry {
                    uuid: s(v, "uuid"),
                    name: s(v, "name")?,
                })
            })
            .collect(),
        ops: ops
            .iter()
            .filter_map(|v| {
                Some(OpEntry {
                    uuid: s(v, "uuid"),
                    name: s(v, "name")?,
                    level: v
                        .get("level")
                        .and_then(Value::as_u64)
                        .and_then(|l| u32::try_from(l).ok()),
                })
            })
            .collect(),
        bans: bans
            .iter()
            .filter_map(|v| {
                Some(BanEntry {
                    uuid: s(v, "uuid"),
                    name: s(v, "name")?,
                    reason: s(v, "reason"),
                    created: s(v, "created"),
                    source: s(v, "source"),
                    expires: s(v, "expires"),
                })
            })
            .collect(),
        ip_bans: ip_bans
            .iter()
            .filter_map(|v| {
                Some(IpBanEntry {
                    ip: s(v, "ip")?,
                    reason: s(v, "reason"),
                    created: s(v, "created"),
                    expires: s(v, "expires"),
                })
            })
            .collect(),
    }))
}

/// `POST /api/v1/servers/{id}/players/{list}`
pub async fn add(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, list)): ApiPath<(Uuid, PlayerList)>,
    ApiJson(req): ApiJson<AddRequest>,
) -> Result<Json<ChangeResult>, ApiError> {
    let (rec, status, managed) = context(&state, &user, id).await?;
    if !validate_name(&req.name) {
        return Err(invalid_name());
    }
    let reason = match (&req.reason, list) {
        (Some(r), PlayerList::Bans) => Some(validate_reason(r).ok_or_else(invalid_reason)?),
        _ => None,
    };
    let method = choose_method(status).ok_or_else(busy)?;
    let mut details = format!(
        "{}: {} via {}",
        list.audit_name(),
        req.name,
        method_label(method)
    );
    if let Some(r) = reason.filter(|r| !r.is_empty()) {
        details.push_str(&format!(" (reason: {r})"));
    }

    match method {
        Method::Rcon => {
            let managed = managed.ok_or_else(busy)?;
            audit_change(
                &state,
                Action::ServerPlayerAdd,
                &user,
                ip,
                id,
                &rec.name,
                details,
            )
            .await?;
            let command = list.rcon_add(&req.name, reason);
            let output = rcon_exec(&state, id, &managed, &command).await?;
            Ok(Json(ChangeResult {
                method,
                output: Some(output),
            }))
        }
        Method::Files => {
            let profile = state
                .profiles
                .resolve(&req.name)
                .await
                .map_err(profile_error)?
                .ok_or_else(|| {
                    ApiError::not_found("player_not_found", "no such Minecraft account")
                })?;
            audit_change(
                &state,
                Action::ServerPlayerAdd,
                &user,
                ip,
                id,
                &rec.name,
                details,
            )
            .await?;
            let dir = state.paths.server_dir(id);
            let reason = reason.map(str::to_string);
            let now = db::now();
            tokio::task::spawn_blocking(move || {
                files::add(
                    &dir,
                    list,
                    &files::NewEntry {
                        uuid: profile.uuid,
                        name: &profile.name,
                        reason: reason.as_deref(),
                        now,
                    },
                )
            })
            .await
            .map_err(|e| ApiError::Internal(e.into()))?
            .map_err(files_error)?;
            Ok(Json(ChangeResult {
                method,
                output: None,
            }))
        }
    }
}

/// `DELETE /api/v1/servers/{id}/players/{list}/{name}`
pub async fn remove(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, list, name)): ApiPath<(Uuid, PlayerList, String)>,
) -> Result<Json<ChangeResult>, ApiError> {
    let (rec, status, managed) = context(&state, &user, id).await?;
    if !validate_name(&name) {
        return Err(invalid_name());
    }
    let method = choose_method(status).ok_or_else(busy)?;
    let details = format!(
        "{}: {} via {}",
        list.audit_name(),
        name,
        method_label(method)
    );
    audit_change(
        &state,
        Action::ServerPlayerRemove,
        &user,
        ip,
        id,
        &rec.name,
        details,
    )
    .await?;
    match method {
        Method::Rcon => {
            let managed = managed.ok_or_else(busy)?;
            let output = rcon_exec(&state, id, &managed, &list.rcon_remove(&name)).await?;
            Ok(Json(ChangeResult {
                method,
                output: Some(output),
            }))
        }
        Method::Files => {
            let dir = state.paths.server_dir(id);
            let change = tokio::task::spawn_blocking(move || files::remove(&dir, list, &name))
                .await
                .map_err(|e| ApiError::Internal(e.into()))?
                .map_err(files_error)?;
            if change == Change::NotFound {
                return Err(ApiError::not_found(
                    "player_not_listed",
                    "the player is not on this list",
                ));
            }
            Ok(Json(ChangeResult {
                method,
                output: None,
            }))
        }
    }
}

/// `POST /api/v1/servers/{id}/players/kick` (running servers only).
pub async fn kick(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<KickRequest>,
) -> Result<Json<ChangeResult>, ApiError> {
    let (rec, status, managed) = context(&state, &user, id).await?;
    if !validate_name(&req.name) {
        return Err(invalid_name());
    }
    let reason = req
        .reason
        .as_deref()
        .map(|r| validate_reason(r).ok_or_else(invalid_reason))
        .transpose()?
        .filter(|r| !r.is_empty());
    let (ServerStatus::Running, Some(managed)) = (status, managed) else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "server_not_running",
            "players can only be kicked while the server is running",
        ));
    };
    let details = format!("kick: {}", req.name);
    audit_change(
        &state,
        Action::ServerPlayerKick,
        &user,
        ip,
        id,
        &rec.name,
        details,
    )
    .await?;
    let command = match reason {
        Some(r) => format!("kick {} {r}", req.name),
        None => format!("kick {}", req.name),
    };
    let output = rcon_exec(&state, id, &managed, &command).await?;
    Ok(Json(ChangeResult {
        method: Method::Rcon,
        output: Some(output),
    }))
}
pub mod inventory;

pub mod discipline;
pub mod offline_inventory;
