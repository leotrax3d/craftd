//! Minecraft servers: list, live status, create, lifecycle actions and delete.
//!
//! Every handler that touches an existing server calls
//! [`require_server_permission`] first, and every Docker operation goes
//! through [`docker::guard`].

use axum::{extract::State, http::StatusCode, Json};
use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use super::{
    initial::{AccessSettings, GameplaySettings, Initial, WorldSettings},
    mods::{resolve_modpack, ModpackSelection},
    ApiJson, ApiPath, ClientIp,
};
use crate::{
    auth::{
        self,
        extract::{AdminUser, CurrentUser},
        permissions::{effective_with_cap, require_server_permission, Permission, Permissions},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        servers::{InsertError, NewServer, ServerRecord, ServerType},
        users::{Role, User},
    },
    docker::{self, DockerError, ServerStatus},
    error::ApiError,
    live::{self, Provision, ServerLive},
    state::SharedState,
};

pub const NAME_MAX_LEN: usize = 32;
pub const PORT_MIN: u16 = 1024;
pub const MEMORY_MIN_MB: u32 = 512;
pub const MEMORY_MAX_MB: u32 = 32_768;
/// Servers queried at the same time when collecting live status.
const LIVE_CONCURRENCY: usize = 8;

/// A server as exposed by the API. Never contains the RCON password.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct Server {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub server_type: ServerType,
    pub version: String,
    /// Host port players connect to.
    pub port: u16,
    /// Java heap in MiB.
    pub memory_mb: u32,
    pub autopause: bool,
    pub owner_user_id: Option<i64>,
    /// Unix seconds.
    pub created_at: i64,
    /// Unix seconds the icon was last changed (also a cache key for
    /// `/servers/{id}/icon`); `None` without an icon.
    pub icon: Option<i64>,
    pub status: ServerStatus,
    /// What the current user may do with this server. The UI uses it to hide
    /// actions; the backend enforces the same rules on every request.
    pub permissions: Vec<Permission>,
    /// Whether the current user may delete the server (admins and the owner).
    pub can_delete: bool,
    /// For a `crashed` server: the last relevant log lines of the crash
    /// (e.g. "Incompatible mods found!"), if they could be read.
    pub crash_reason: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CreateServerRequest {
    /// 1–32 characters: letters, digits, space, `-`, `_`, `.`.
    pub name: String,
    #[serde(rename = "type")]
    pub server_type: ServerType,
    /// `LATEST`, `SNAPSHOT` or a Minecraft version such as `1.21.4`.
    pub version: String,
    /// 1024–65535, unique among servers.
    pub port: u16,
    /// Java heap in MiB, 512–32768.
    pub memory_mb: u32,
    /// Pause the server while no player is online. Defaults to `true`.
    #[serde(default)]
    #[ts(optional)]
    pub autopause: Option<bool>,
    /// The Minecraft EULA (https://aka.ms/MinecraftEULA) must be accepted.
    pub accept_eula: bool,
    /// Run a Modrinth modpack. `type` and `version` are then taken from the
    /// pack (the values sent are ignored).
    #[serde(default)]
    #[ts(optional)]
    pub modpack: Option<ModpackSelection>,
    /// MOTD shown in the server list; `&a` style color codes are allowed.
    #[serde(default)]
    #[ts(optional)]
    pub description: Option<String>,
    /// Base64 of a PNG, JPEG or WebP image up to 1 MiB. It is converted to
    /// a 64x64 PNG.
    #[serde(default)]
    #[ts(optional)]
    pub icon: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub world: Option<WorldSettings>,
    #[serde(default)]
    #[ts(optional)]
    pub gameplay: Option<GameplaySettings>,
    #[serde(default)]
    #[ts(optional)]
    pub access: Option<AccessSettings>,
    /// Start the server as soon as its container exists.
    #[serde(default)]
    #[ts(optional)]
    pub start_after_create: Option<bool>,
    /// Start the server again after craftd or the host restarted. Default on.
    #[serde(default)]
    #[ts(optional)]
    pub autostart: Option<bool>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct DeleteServerRequest {
    /// Must be `true`; guards against accidental deletion.
    pub confirm: bool,
    /// Keep the server's world and files on disk.
    pub keep_data: bool,
}

impl From<DockerError> for ApiError {
    fn from(e: DockerError) -> Self {
        match e {
            DockerError::NotFound => ApiError::new(
                StatusCode::CONFLICT,
                "container_missing",
                "the server's container does not exist",
            ),
            DockerError::NotManaged => ApiError::new(
                StatusCode::CONFLICT,
                "container_not_managed",
                "the container is not managed by craftd for this server",
            ),
            DockerError::Conflict(msg) => {
                tracing::info!("docker refused operation: {msg}");
                ApiError::new(
                    StatusCode::CONFLICT,
                    "invalid_container_state",
                    "the container's current state does not allow this action",
                )
            }
            DockerError::Other(msg) => {
                tracing::error!("docker error: {msg}");
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "docker_unavailable",
                    "Docker is not reachable or returned an error",
                )
            }
        }
    }
}

// --- Validation -----------------------------------------------------------

/// Trims and checks a server name.
pub fn validate_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    let valid = !name.is_empty()
        && name.chars().count() <= NAME_MAX_LEN
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'));
    if valid {
        Ok(name)
    } else {
        Err(ApiError::bad_request(
            "invalid_server_name",
            "name must be 1-32 characters: letters, digits, space, '-', '_', '.'",
        ))
    }
}

fn is_number(s: &str, max_len: usize) -> bool {
    !s.is_empty() && s.len() <= max_len && s.bytes().all(|b| b.is_ascii_digit())
}

/// `1.21`, `1.21.4`, `26.1`, optionally with `-pre1`, `-rc1`, `-snapshot-1`.
fn is_release(v: &str) -> bool {
    let (base, suffix) = match v.split_once('-') {
        Some((base, suffix)) => (base, Some(suffix)),
        None => (v, None),
    };
    let parts: Vec<&str> = base.split('.').collect();
    let base_ok = (2..=3).contains(&parts.len()) && parts.iter().all(|p| is_number(p, 3));
    let suffix_ok = match suffix {
        None => true,
        Some(s) => ["pre", "rc", "snapshot-"]
            .iter()
            .any(|kind| s.strip_prefix(kind).is_some_and(|n| is_number(n, 2))),
    };
    base_ok && suffix_ok
}

/// Weekly snapshots such as `24w14a`.
fn is_weekly_snapshot(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 6
        && b[..2].iter().all(u8::is_ascii_digit)
        && b[2] == b'w'
        && b[3..5].iter().all(u8::is_ascii_digit)
        && b[5].is_ascii_lowercase()
}

/// Checks a Minecraft version and returns it normalized.
pub fn validate_version(version: &str) -> Result<String, ApiError> {
    let v = version.trim();
    if v.eq_ignore_ascii_case("latest") || v.eq_ignore_ascii_case("snapshot") {
        return Ok(v.to_ascii_uppercase());
    }
    if v.len() <= 32 && (is_release(v) || is_weekly_snapshot(v)) {
        Ok(v.to_string())
    } else {
        Err(ApiError::bad_request(
            "invalid_version",
            "version must be LATEST, SNAPSHOT or a Minecraft version such as 1.21.4",
        ))
    }
}

pub fn validate_port(port: u16) -> Result<u16, ApiError> {
    if port >= PORT_MIN {
        Ok(port)
    } else {
        Err(ApiError::bad_request(
            "invalid_port",
            "port must be between 1024 and 65535",
        ))
    }
}

pub fn validate_memory(memory_mb: u32) -> Result<u32, ApiError> {
    if (MEMORY_MIN_MB..=MEMORY_MAX_MB).contains(&memory_mb) {
        Ok(memory_mb)
    } else {
        Err(ApiError::bad_request(
            "invalid_memory",
            "memory must be between 512 and 32768 MiB",
        ))
    }
}

// --- Helpers --------------------------------------------------------------

fn server_not_found() -> ApiError {
    ApiError::not_found("server_not_found", "server not found")
}

pub(super) async fn find(state: &SharedState, id: Uuid) -> Result<ServerRecord, ApiError> {
    db::servers::find(&state.db, id)
        .await?
        .ok_or_else(server_not_found)
}

/// Status from the container state; never fails.
async fn status(state: &SharedState, id: Uuid, rec: &ServerRecord) -> ServerStatus {
    live::resolve_status(state, id, rec).await.0
}

/// Admins and the owner may delete a server, if they also have `Settings`.
fn can_delete(user: &User, rec: &ServerRecord, perms: Permissions) -> bool {
    perms.contains(Permission::Settings)
        && (user.role == Role::Admin || rec.owner_user_id == Some(user.id))
}

/// Change time of the server's icon file, if it has one.
fn icon_version(state: &SharedState, id: Uuid) -> Option<i64> {
    crate::icon::modified(&state.paths.server_dir(id))
}

fn to_api(
    rec: ServerRecord,
    status: ServerStatus,
    perms: Permissions,
    can_delete: bool,
    icon: Option<i64>,
) -> Server {
    Server {
        id: rec.id,
        name: rec.name,
        server_type: rec.server_type,
        version: rec.version,
        port: u16::try_from(rec.port).unwrap_or_default(),
        memory_mb: u32::try_from(rec.memory_mb).unwrap_or_default(),
        autopause: rec.autopause,
        owner_user_id: rec.owner_user_id,
        created_at: rec.created_at,
        icon,
        status,
        permissions: perms.list(),
        can_delete,
        crash_reason: rec.crash_reason.filter(|_| status == ServerStatus::Crashed),
    }
}

/// A server the current user may see, with their effective permissions.
pub(super) struct Visible {
    pub id: Uuid,
    pub rec: ServerRecord,
    pub perms: Permissions,
}

pub(super) async fn visible_servers(
    state: &SharedState,
    user: &User,
) -> Result<Vec<Visible>, ApiError> {
    let rows = db::servers::list_candidates(&state.db, user.id, user.role == Role::Admin).await?;
    let cap = db::users::role_cap(&state.db, user.id).await?;
    let mut servers = Vec::with_capacity(rows.len());
    for row in rows {
        let is_owner = row.server.owner_user_id == Some(user.id);
        let perms = effective_with_cap(
            user.role,
            is_owner,
            Permissions::from_bits(row.granted.unwrap_or(0)),
            cap,
        );
        if !perms.contains(Permission::View) {
            continue;
        }
        let Ok(id) = Uuid::parse_str(&row.server.id) else {
            continue;
        };
        servers.push(Visible {
            id,
            rec: row.server,
            perms,
        });
    }
    Ok(servers)
}

fn new_server_id() -> Result<Uuid, ApiError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| ApiError::Internal(anyhow::anyhow!("OS random generator failed: {e}")))?;
    Ok(uuid::Builder::from_random_bytes(bytes).into_uuid())
}

async fn record(
    state: &SharedState,
    action: Action,
    actor: &User,
    ip: Option<std::net::IpAddr>,
    id: Uuid,
    name: &str,
    details: Option<String>,
) -> Result<(), ApiError> {
    let mut entry = NewEntry::new(action, ip)
        .actor(actor)
        .target_server(id, name);
    if let Some(d) = details {
        entry = entry.details(d);
    }
    audit::record(&state.db, entry, db::now()).await?;
    Ok(())
}

// --- Handlers -------------------------------------------------------------

/// Servers the user can see.
pub async fn list(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<Server>>, ApiError> {
    let visible = visible_servers(&state, &user).await?;
    let mut servers = Vec::with_capacity(visible.len());
    for v in visible {
        let status = status(&state, v.id, &v.rec).await;
        let deletable = can_delete(&user, &v.rec, v.perms);
        let icon = icon_version(&state, v.id);
        servers.push(to_api(v.rec, status, v.perms, deletable, icon));
    }
    Ok(Json(servers))
}

/// Live status (state, players, CPU, memory) of all servers the user can
/// see, in one request. Meant to be polled by the server list.
pub async fn status_all(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<ServerLive>>, ApiError> {
    let visible = visible_servers(&state, &user).await?;
    let state = &state;
    let live = stream::iter(visible)
        .map(|v| async move { live::collect(state, v.id, &v.rec).await })
        .buffered(LIVE_CONCURRENCY)
        .collect()
        .await;
    Ok(Json(live))
}

/// Live status of one server.
pub async fn status_one(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ServerLive>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::View).await?;
    let rec = find(&state, id).await?;
    Ok(Json(live::collect(&state, id, &rec).await))
}

pub async fn get(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<Server>, ApiError> {
    let perms = require_server_permission(&state.db, &user, id, Permission::View).await?;
    let rec = find(&state, id).await?;
    let status = status(&state, id, &rec).await;
    let deletable = can_delete(&user, &rec, perms);
    let icon = icon_version(&state, id);
    Ok(Json(to_api(rec, status, perms, deletable, icon)))
}

/// Creates the server record and starts setting up its (stopped) container
/// in the background; the image pull can take minutes. The response has
/// status `creating` until the container exists. Admin only for now; the
/// creator becomes the owner.
pub async fn create(
    State(state): State<SharedState>,
    AdminUser(actor): AdminUser,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<CreateServerRequest>,
) -> Result<(StatusCode, Json<Server>), ApiError> {
    create_server(state, actor, ip, req, None).await
}

pub(super) async fn create_server(
    state: SharedState,
    actor: User,
    ip: Option<std::net::IpAddr>,
    mut req: CreateServerRequest,
    imported_data: Option<std::path::PathBuf>,
) -> Result<(StatusCode, Json<Server>), ApiError> {
    let name = validate_name(&req.name)?;
    let mut version = validate_version(&req.version)?;
    let mut server_type = req.server_type;
    let port = validate_port(req.port)?;
    let memory_mb = validate_memory(req.memory_mb)?;
    let autopause = req.autopause.unwrap_or(true);
    if !req.accept_eula {
        return Err(ApiError::bad_request(
            "eula_not_accepted",
            "the Minecraft EULA must be accepted",
        ));
    }

    let start_after_create = req.start_after_create.unwrap_or(false);
    // Everything that needs checking or a lookup happens before the record
    // exists, so a bad request leaves nothing behind.
    let prepared = Initial {
        description: req.description.take(),
        icon: req.icon.take(),
        world: req.world.take(),
        gameplay: req.gameplay.take(),
        access: req.access.take(),
    }
    .prepare(&state)
    .await?;

    let modpack = match &req.modpack {
        Some(sel) => {
            let resolved = resolve_modpack(&state, sel).await?;
            server_type = resolved.server_type;
            version = resolved.game_version.clone();
            Some(resolved.pack)
        }
        None => None,
    };

    let id = new_server_id()?;
    let rcon_password = auth::random_hex(24)?;
    let now = db::now();
    let new = NewServer {
        id,
        name,
        owner_user_id: actor.id,
        server_type,
        version: &version,
        port,
        memory_mb,
        autopause,
        rcon_password: &rcon_password,
        now,
    };
    let mut conn = state.db.acquire().await?;
    db::servers::insert(&mut conn, &new)
        .await
        .map_err(|e| match e {
            InsertError::PortTaken => ApiError::new(
                StatusCode::CONFLICT,
                "port_taken",
                "port already used by another server",
            ),
            InsertError::Db(e) => e.into(),
        })?;
    if let Some(pack) = &modpack {
        if let Err(e) = db::mods::insert_modpack(&mut conn, id, pack).await {
            db::servers::delete(&mut conn, id).await?;
            return Err(e.into());
        }
    }
    drop(conn);

    let dir = state.paths.server_dir(id);
    let imported = imported_data.is_some();
    let written = if let Some(source) = imported_data {
        let dir = dir.clone();
        let password = rcon_password.clone();
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            crate::properties::edit(&source, |doc| {
                doc.set("server-ip", "");
                doc.set("server-port", "25565");
                doc.set("enable-rcon", "true");
                doc.set("rcon.port", &crate::rcon::PORT.to_string());
                doc.set("rcon.password", &password);
                doc.set("management-server-enabled", "false");
                ((), true)
            })?;
            std::fs::rename(source, dir)?;
            Ok(())
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|r| r)
    } else {
        match tokio::fs::create_dir_all(&dir).await {
            Ok(()) => {
                let (dir, prepared) = (dir.clone(), prepared.clone());
                tokio::task::spawn_blocking(move || prepared.write(&dir, now))
                    .await
                    .map_err(|e| anyhow::anyhow!(e))
                    .and_then(|r| r)
            }
            Err(e) => Err(anyhow::anyhow!("failed to create {}: {e}", dir.display())),
        }
    };
    if let Err(e) = written {
        // Roll back so the name and port can be used again.
        let mut conn = state.db.acquire().await?;
        db::servers::delete(&mut conn, id).await?;
        let _ = tokio::fs::remove_dir_all(&dir).await;
        return Err(ApiError::Internal(e));
    }
    let spec = docker::container_spec(&docker::ServerSettings {
        server_id: id,
        server_type,
        version: &version,
        port,
        memory_mb,
        autopause,
        eula_accepted: req.accept_eula,
        rcon_password: &rcon_password,
        bind_source: state.paths.host_server_dir(id),
        modpack: modpack.as_ref().map(|p| docker::ModpackSettings {
            project_id: &p.project_id,
            version_id: &p.version_id,
        }),
    });
    if req.autostart == Some(false) {
        db::autostart::set_autostart(&state.db, id, false, now).await?;
    }
    state.provisioning.set(id, Provision::Pending);
    tokio::spawn(provision(state.clone(), id, spec, start_after_create));

    let mut details = format!(
        "{} {} port {} {} MiB",
        server_type.as_str(),
        version,
        port,
        memory_mb
    );
    if let Some(pack) = &modpack {
        details.push_str(&format!(" modpack {} ({})", pack.title, pack.version_id));
    }
    if imported {
        details.push_str(", imported server archive");
    }
    let summary = prepared.summary();
    if !summary.is_empty() {
        details.push_str(&format!("; {summary}"));
    }
    if start_after_create {
        details.push_str("; start after create");
    }
    record(
        &state,
        Action::ServerCreate,
        &actor,
        ip,
        id,
        name,
        Some(details),
    )
    .await?;
    tracing::info!(actor = %actor.username, server = %id, "server created");

    let rec = find(&state, id).await?;
    let status = status(&state, id, &rec).await;
    let icon = icon_version(&state, id);
    let server = to_api(rec, status, Permissions::ALL, true, icon);
    Ok((StatusCode::CREATED, Json(server)))
}

/// Background task of [`create`]: pulls the image if needed and creates the
/// container. On failure the server stays in the list as `failed`, so the
/// user sees what happened and can delete it.
async fn provision(state: SharedState, id: Uuid, spec: docker::ContainerSpec, start: bool) {
    match create_container(&state, id, &spec).await {
        Ok(()) => {
            state.provisioning.clear(id);
            if start {
                if let Err(e) = start_new(&state, id).await {
                    tracing::warn!(server = %id, "automatic first start failed: {e:#}");
                }
            }
        }
        Err(e) => {
            tracing::error!(server = %id, "failed to create the server container: {e:#}");
            state.provisioning.set(id, Provision::Failed);
        }
    }
}

/// The first start requested at creation.
async fn start_new(state: &SharedState, id: Uuid) -> anyhow::Result<()> {
    let _operation = state.operation(id).await;
    let Some(rec) = db::servers::find(&state.db, id).await? else {
        return Ok(());
    };
    let Some(container) = rec.container_id.as_deref() else {
        return Ok(());
    };
    let managed = docker::guard(&*state.docker, container, id).await?;
    state.docker.start(&managed).await?;
    db::autostart::set_desired_running(&state.db, id, true).await?;
    let entry = NewEntry::new(Action::ServerStart, None)
        .target_server(id, &rec.name)
        .details("after create");
    audit::record(&state.db, entry, db::now()).await?;
    Ok(())
}

async fn create_container(
    state: &SharedState,
    id: Uuid,
    spec: &docker::ContainerSpec,
) -> anyhow::Result<()> {
    state.docker.ensure_image(spec.image).await?;
    let created = state.docker.create(spec).await?;
    let managed = docker::guard(&*state.docker, &created, id).await?;
    if !db::servers::set_container_id(&state.db, id, managed.id(), db::now()).await? {
        // The server was deleted while its container was being created.
        state.docker.remove(&managed).await?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum Lifecycle {
    Start,
    Stop,
    Restart,
    Kill,
}

#[derive(Deserialize)]
pub struct Resources {
    software: Option<ServerType>,
    version: Option<String>,
    confirmed: Option<bool>,
    memory_mb: u32,
    port: u16,
    autopause: bool,
}

pub async fn resources(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<Resources>,
) -> Result<Json<bool>, ApiError> {
    for permission in [Permission::Settings, Permission::Control] {
        require_server_permission(&state.db, &user, id, permission).await?;
    }
    let _operation = state.operation(id).await;
    let mut rec = find(&state, id).await?;
    let container = rec.container_id.as_deref().ok_or(DockerError::NotFound)?;
    let managed = docker::guard(&*state.docker, container, id).await?;
    if managed.status() != ServerStatus::Stopped || state.backups.is_restoring(id) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "stop_for_resources",
            "stop the server before editing resources",
        ));
    }
    let software = req.software.unwrap_or(rec.server_type);
    let version = match req.version {
        Some(v) => validate_version(&v)?,
        None => rec.version.clone(),
    };
    if software != rec.server_type || version != rec.version {
        if user.role != Role::Admin
            || req.confirmed != Some(true)
            || db::mods::find_modpack(&state.db, id).await?.is_some()
        {
            return Err(ApiError::bad_request(
                "software_locked",
                "admin confirmation required, modpacks are locked",
            ));
        }
        let backups = db::backups::list_for_server(&state.db, id).await?;
        if !backups.iter().any(|b| {
            b.status == db::backups::BackupStatus::Complete
                && b.kind == db::backups::BackupKind::Manual
                && b.created_at >= db::now() - 3600
                && std::path::Path::new(&b.path).is_file()
        }) {
            return Err(ApiError::bad_request(
                "recent_backup",
                "create a backup first",
            ));
        }
        rec.version = version;
        rec.server_type = software;
    }
    rec.port = validate_port(req.port)?.into();
    rec.memory_mb = validate_memory(req.memory_mb)?.into();
    rec.autopause = req.autopause;
    if sqlx::query("SELECT id FROM servers WHERE port=? AND id<>?")
        .bind(rec.port)
        .bind(&rec.id)
        .fetch_optional(&state.db)
        .await?
        .is_some()
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "port_taken",
            "port is already reserved",
        ));
    }
    let entry = NewEntry::new(Action::ServerResources, ip)
        .actor(&user)
        .target_server(id, &rec.name)
        .details(format!(
            "{} {} · {} MiB, port {}, autopause {}",
            rec.server_type.as_str(),
            rec.version,
            rec.memory_mb,
            rec.port,
            rec.autopause
        ));
    audit::record(&state.db, entry, db::now()).await?;
    docker::refresh::recreate(&state, id, &rec, &managed).await?;
    Ok(Json(true))
}

pub async fn history(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let rows=sqlx::query_as::<_,(i64,i64,String,String,i64,i64,bool)>("SELECT id,at,software,version,port,memory_mb,autopause FROM server_revisions WHERE server_id=? ORDER BY id DESC LIMIT 50")
        .bind(id.to_string()).fetch_all(&state.db).await?;
    Ok(Json(serde_json::Value::Array(rows.into_iter().map(|(key,at,software,version,port,memory_mb,autopause)|serde_json::json!({ "key":key,"at":at,"software":software,"version":version,"port":port,"memory_mb":memory_mb,"autopause":autopause})).collect())))
}

async fn lifecycle(
    state: SharedState,
    user: User,
    ip: Option<std::net::IpAddr>,
    id: Uuid,
    op: Lifecycle,
) -> Result<Json<Server>, ApiError> {
    let perms = require_server_permission(&state.db, &user, id, Permission::Control).await?;
    let _operation = state.operation(id).await;
    let rec = find(&state, id).await?;
    // The files are being replaced: the server must stay stopped.
    if matches!(op, Lifecycle::Start | Lifecycle::Restart) && state.backups.is_restoring(id) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "server_restoring",
            "the server is being restored from a backup",
        ));
    }
    let container = rec.container_id.as_deref().ok_or(DockerError::NotFound)?;
    let managed = docker::guard(&*state.docker, container, id).await?;
    // Containers created by older craftd versions are replaced before they
    // are started (restart policy, autopause capabilities).
    let (managed, recreated) = match op {
        Lifecycle::Start | Lifecycle::Restart => {
            let stop_running = matches!(op, Lifecycle::Restart);
            match docker::refresh::recreate_if_outdated(&state, id, &rec, &managed, stop_running)
                .await
            {
                Some(new) => (new, true),
                None => (managed, false),
            }
        }
        Lifecycle::Stop | Lifecycle::Kill => (managed, false),
    };
    // The record points to the new container now.
    let rec = if recreated {
        find(&state, id).await?
    } else {
        rec
    };
    // The exit that follows a stop is not a crash.
    if !matches!(op, Lifecycle::Start) {
        state.crash.expect_stop(id, db::now());
    }
    let action = match op {
        Lifecycle::Start => {
            state.docker.start(&managed).await?;
            // Starting a crashed server again clears the mark.
            db::servers::set_crashed(&state.db, id, None).await?;
            db::autostart::set_desired_running(&state.db, id, true).await?;
            Action::ServerStart
        }
        Lifecycle::Stop => {
            state.docker.stop(&managed).await?;
            db::autostart::set_desired_running(&state.db, id, false).await?;
            Action::ServerStop
        }
        Lifecycle::Restart => {
            if recreated {
                state.docker.start(&managed).await?;
            } else {
                state.docker.restart(&managed).await?;
            }
            db::servers::set_crashed(&state.db, id, None).await?;
            db::autostart::set_desired_running(&state.db, id, true).await?;
            Action::ServerRestart
        }
        Lifecycle::Kill => {
            state.docker.kill(&managed).await?;
            db::autostart::set_desired_running(&state.db, id, false).await?;
            Action::ServerKill
        }
    };
    record(&state, action, &user, ip, id, &rec.name, None).await?;
    let status = status(&state, id, &rec).await;
    let deletable = can_delete(&user, &rec, perms);
    let icon = icon_version(&state, id);
    Ok(Json(to_api(rec, status, perms, deletable, icon)))
}

pub async fn start(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<Server>, ApiError> {
    lifecycle(state, user, ip, id, Lifecycle::Start).await
}

pub async fn stop(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<Server>, ApiError> {
    lifecycle(state, user, ip, id, Lifecycle::Stop).await
}

pub async fn restart(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<Server>, ApiError> {
    lifecycle(state, user, ip, id, Lifecycle::Restart).await
}

pub async fn kill(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<Server>, ApiError> {
    lifecycle(state, user, ip, id, Lifecycle::Kill).await
}

/// Deletes a server: stops and removes its container, optionally deletes
/// its data, then removes the record. Only admins and the owner may delete.
pub async fn remove(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<DeleteServerRequest>,
) -> Result<StatusCode, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let _operation = state.operation(id).await;
    // Checked before reading the record: once the container exists, its id
    // is stored first, so the record below is up to date.
    if state.provisioning.get(id) == Some(Provision::Pending) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "server_creating",
            "the server is still being created",
        ));
    }
    let rec = find(&state, id).await?;
    if user.role != Role::Admin && rec.owner_user_id != Some(user.id) {
        return Err(ApiError::forbidden());
    }
    if state.backups.job(id).is_some() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "backup_busy",
            "a backup or restore of this server is running",
        ));
    }
    if !req.confirm {
        return Err(ApiError::bad_request(
            "confirmation_required",
            "deleting a server must be confirmed",
        ));
    }

    if let Some(container) = rec.container_id.as_deref() {
        match docker::guard(&*state.docker, container, id).await {
            Ok(managed) => {
                state.crash.expect_stop(id, db::now());
                // Stop gracefully first so the world is saved.
                if managed.is_running() {
                    state.docker.stop(&managed).await?;
                }
                state.docker.remove(&managed).await?;
            }
            // Already gone: nothing to remove.
            Err(DockerError::NotFound) => {}
            Err(e) => return Err(e.into()),
        }
    }
    if !req.keep_data {
        // Its backups go with it; with `keep_data` they stay on disk.
        crate::backups::job::purge_server(&state, id).await;
        // The path is built from the UUID only. remove_dir_all does not
        // follow symlinks.
        let dir = state.paths.server_dir(id);
        match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(ApiError::Internal(anyhow::anyhow!(
                    "failed to delete {}: {e}",
                    dir.display()
                )))
            }
        }
    }

    let mut tx = db::begin_write(&state.db).await?;
    if !db::servers::delete(&mut tx, id).await? {
        return Err(server_not_found());
    }
    let entry = NewEntry::new(Action::ServerDelete, ip)
        .actor(&user)
        .target_server(id, &rec.name)
        .details(if req.keep_data {
            "data kept"
        } else {
            "data deleted"
        });
    audit::record(&mut *tx, entry, db::now()).await?;
    tx.commit().await?;
    state.provisioning.clear(id);
    state.cpu.forget(id);
    state.crash.forget(id);
    tracing::info!(actor = %user.username, server = %id, "server deleted");
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for ok in ["Survival", "my-server_2", "SMP 1.21", "a"] {
            assert!(validate_name(ok).is_ok(), "{ok}");
        }
        assert_eq!(validate_name("  padded  ").ok(), Some("padded"));
        for bad in [
            "",
            "   ",
            "-dash",
            "a/b",
            "../x",
            "semi;colon",
            "tab\tname",
            "ümlaut",
            &"x".repeat(33),
        ] {
            assert!(validate_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn versions() {
        for (input, expected) in [
            ("latest", "LATEST"),
            ("SNAPSHOT", "SNAPSHOT"),
            ("1.21", "1.21"),
            ("1.21.4", "1.21.4"),
            ("1.8.9", "1.8.9"),
            ("1.21-pre1", "1.21-pre1"),
            ("1.20.5-rc2", "1.20.5-rc2"),
            ("26.1", "26.1"),
            ("26.1-snapshot-3", "26.1-snapshot-3"),
            ("24w14a", "24w14a"),
        ] {
            assert_eq!(validate_version(input).ok().as_deref(), Some(expected));
        }
        for bad in [
            "",
            "1",
            "1.21.4.1",
            "1..2",
            "1.21-beta1",
            "1.21-pre",
            "24w14",
            "24W14a",
            "1.21;rm",
            "${jndi:x}",
            "abcd.ef",
        ] {
            assert!(validate_version(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ports_and_memory() {
        assert!(validate_port(1023).is_err());
        assert!(validate_port(0).is_err());
        assert!(validate_port(1024).is_ok());
        assert!(validate_port(65535).is_ok());
        assert!(validate_memory(511).is_err());
        assert!(validate_memory(512).is_ok());
        assert!(validate_memory(32_768).is_ok());
        assert!(validate_memory(32_769).is_err());
    }

    #[test]
    fn server_type_allowlist() {
        let parse = |t: &str| serde_json::from_value::<ServerType>(serde_json::json!(t));
        for t in ["VANILLA", "PAPER", "FABRIC", "FORGE", "NEOFORGE"] {
            assert_eq!(parse(t).expect(t).as_str(), t);
        }
        for t in ["paper", "SPIGOT", "BUKKIT", ""] {
            assert!(parse(t).is_err(), "{t}");
        }
    }
}
