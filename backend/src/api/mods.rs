//! Mods and plugins from Modrinth under `/api/v1/servers/{id}/mods`, and
//! modpack lookups for the create-server dialog.
//!
//! Permissions: listing what is installed needs [`Permission::View`];
//! searching, installing, updating and removing need [`Permission::Settings`]
//! (the permission that guards `server.properties`: both change what the
//! server runs, and the file manager's `Files` permission is not required).
//! Modpack lookups are admin only, like server creation. Every handler
//! checks permissions before it talks to Modrinth or touches a file.

pub(crate) mod deps;
pub(super) mod optimization;

use std::sync::Arc;

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use super::{servers::find, ApiJson, ApiPath, ApiQuery, ClientIp};
use crate::{
    auth::{
        extract::{AdminUser, CurrentUser},
        permissions::{require_server_permission, Permission},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        mods::{InstalledMod, Modpack},
        servers::{ServerRecord, ServerType},
        users::User,
    },
    error::ApiError,
    modrinth::{
        client::{pick_version, Project, SearchResult, Version, VersionInfo, MAX_PAGE},
        facets::{self, Loader},
        install::{self, InstallError},
        validate_project_ref, validate_version_id, ModrinthError,
    },
    state::SharedState,
};
use deps::{Planner, RemoveResult, UnresolvedDependency};

/// Installed projects checked per update check (Modrinth rate limit).
const MAX_UPDATE_CHECKS: usize = 50;
/// Dependencies whose names are looked up for one install.
const MAX_DEPENDENCY_LOOKUPS: usize = 10;

impl From<ModrinthError> for ApiError {
    fn from(e: ModrinthError) -> Self {
        use StatusCode as S;
        let msg = e.to_string();
        match e {
            ModrinthError::RateLimited(_) => {
                ApiError::new(S::TOO_MANY_REQUESTS, "modrinth_rate_limited", msg)
            }
            ModrinthError::NotFound => ApiError::not_found("modrinth_not_found", msg),
            ModrinthError::Http(_) | ModrinthError::Network(_) | ModrinthError::BadResponse(_) => {
                tracing::warn!("Modrinth request failed: {msg}");
                ApiError::new(S::BAD_GATEWAY, "modrinth_unavailable", msg)
            }
            ModrinthError::TooLarge => ApiError::bad_request("mod_too_large", msg),
            ModrinthError::HashMismatch => {
                tracing::warn!("rejected a Modrinth download: {msg}");
                ApiError::new(S::BAD_GATEWAY, "mod_hash_mismatch", msg)
            }
            ModrinthError::UrlNotAllowed => {
                tracing::warn!("rejected a Modrinth download: {msg}");
                ApiError::new(S::BAD_GATEWAY, "mod_url_not_allowed", msg)
            }
            ModrinthError::UnsafeFilename(_) => ApiError::bad_request("unsafe_filename", msg),
            ModrinthError::Io(_) => ApiError::Internal(anyhow::anyhow!(msg)),
            ModrinthError::Invalid(_) => ApiError::bad_request("invalid_modrinth_input", msg),
        }
    }
}

impl From<InstallError> for ApiError {
    fn from(e: InstallError) -> Self {
        use crate::files::FileError;
        match e {
            InstallError::Modrinth(e) => e.into(),
            InstallError::File(FileError::Exists) => ApiError::new(
                StatusCode::CONFLICT,
                "mod_file_exists",
                "a file with this name already exists in the folder",
            ),
            InstallError::File(FileError::Symlink | FileError::NotADirectory) => ApiError::new(
                StatusCode::CONFLICT,
                "symlink_refused",
                "the mods folder is a symlink or not a folder",
            ),
            InstallError::File(e) => ApiError::Internal(e.into()),
        }
    }
}

// --- Types ----------------------------------------------------------------

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ModsOverview {
    /// `false` for Vanilla servers: they cannot load mods or plugins.
    pub supported: bool,
    pub automatic: bool,
    pub rollback: Vec<String>,
    /// `fabric`, `forge`, `neoforge` or `paper`.
    #[ts(optional)]
    pub loader: Option<String>,
    /// `mods` or `plugins`.
    #[ts(optional)]
    pub folder: Option<String>,
    /// The server's Minecraft version as configured (`LATEST` stays as is).
    pub game_version: String,
    /// Set if the server runs a Modrinth modpack.
    #[ts(optional)]
    pub modpack: Option<Modpack>,
    pub mods: Vec<InstalledMod>,
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    query: String,
    #[serde(default)]
    offset: u32,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct InstallRequest {
    /// Modrinth project ID or slug.
    pub project_id: String,
    /// A specific version; the newest compatible one if omitted.
    #[serde(default)]
    #[ts(optional)]
    pub version_id: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct DependencyInfo {
    pub project_id: String,
    pub title: String,
    /// Already installed on this server.
    pub installed: bool,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct InstallResult {
    pub installed: InstalledMod,
    /// Required dependencies of the installed version, and whether they are
    /// installed now.
    pub dependencies: Vec<DependencyInfo>,
    /// Required dependencies (also theirs) that craftd installed along with
    /// the project.
    pub auto_installed: Vec<InstalledMod>,
    /// Required dependencies that could not be installed.
    pub unresolved: Vec<UnresolvedDependency>,
    /// Optional dependencies; only listed.
    pub optional_dependencies: Vec<DependencyInfo>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct UpdateAvailable {
    pub project_id: String,
    pub latest: VersionInfo,
}

#[derive(Debug, Deserialize)]
pub struct ModpackSearchQuery {
    #[serde(default)]
    query: String,
    #[serde(default)]
    offset: u32,
    #[serde(default)]
    limit: Option<u32>,
    /// Only packs for this Minecraft version.
    #[serde(default)]
    game_version: Option<String>,
}

/// The modpack chosen in the create-server dialog.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct ModpackSelection {
    /// Modrinth project ID or slug of a modpack.
    pub project_id: String,
    /// Modrinth version ID of the pack.
    pub version_id: String,
}

/// A modpack checked against Modrinth: loader and Minecraft version come
/// from the pack, not from the client.
pub struct ResolvedModpack {
    pub pack: Modpack,
    pub server_type: ServerType,
    pub game_version: String,
}

// --- Helpers --------------------------------------------------------------

struct Ctx {
    id: Uuid,
    rec: ServerRecord,
    loader: Loader,
    game_version: String,
}

/// Minecraft version of the server; `LATEST` and `SNAPSHOT` are resolved
/// with Mojang's manifest.
async fn resolve_game_version(state: &SharedState, rec: &ServerRecord) -> Result<String, ApiError> {
    let unavailable = |e: crate::minecraft::versions::VersionsError| {
        tracing::warn!("cannot resolve the Minecraft version: {e}");
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "minecraft_versions_unavailable",
            "cannot determine the server's Minecraft version",
        )
    };
    match rec.version.as_str() {
        "LATEST" => Ok(state
            .versions
            .get()
            .await
            .map_err(unavailable)?
            .latest_release
            .clone()),
        "SNAPSHOT" => Ok(state
            .versions
            .get()
            .await
            .map_err(unavailable)?
            .latest_snapshot
            .clone()),
        v => Ok(v.to_string()),
    }
}

/// Permission check, then everything needed to talk to Modrinth about this
/// server. Fails with `no_mod_support` for Vanilla.
async fn context(state: &SharedState, user: &User, id: Uuid) -> Result<Ctx, ApiError> {
    require_server_permission(&state.db, user, id, Permission::Settings).await?;
    let rec = find(state, id).await?;
    let loader = Loader::for_server(rec.server_type).ok_or_else(|| {
        ApiError::bad_request(
            "no_mod_support",
            "Vanilla servers cannot load mods or plugins; use Paper, Fabric, Forge or NeoForge",
        )
    })?;
    let game_version = resolve_game_version(state, &rec).await?;
    Ok(Ctx {
        id,
        rec,
        loader,
        game_version,
    })
}

fn loader_name(l: Loader) -> &'static str {
    match l {
        Loader::Fabric => "fabric",
        Loader::Forge => "forge",
        Loader::NeoForge => "neoforge",
        Loader::Paper => "paper",
    }
}

fn is_compatible(v: &Version, ctx: &Ctx) -> bool {
    v.loaders
        .iter()
        .any(|l| ctx.loader.loaders().contains(&l.as_str()))
        && v.game_versions.contains(&ctx.game_version)
}

async fn mod_project(state: &SharedState, project: &str) -> Result<Arc<Project>, ApiError> {
    validate_project_ref(project)?;
    let p = state.modrinth.project(project).await?;
    if matches!(p.project_type.as_str(), "mod" | "plugin") {
        Ok(p)
    } else {
        Err(ApiError::bad_request(
            "not_a_mod",
            "this Modrinth project is not a mod or plugin",
        ))
    }
}

/// The version to install: the requested one if it fits the server, else
/// the newest compatible release (or beta/alpha if there is no release).
async fn compatible_version(
    state: &SharedState,
    ctx: &Ctx,
    project_id: &str,
    version_id: Option<&str>,
    fresh: bool,
) -> Result<Version, ApiError> {
    if let Some(vid) = version_id {
        validate_version_id(vid)?;
        let v = state.modrinth.version(vid).await?;
        if v.project_id != project_id || !is_compatible(&v, ctx) {
            return Err(ApiError::bad_request(
                "incompatible_version",
                "this version does not fit the server's loader and Minecraft version",
            ));
        }
        return Ok((*v).clone());
    }
    let versions = state
        .modrinth
        .project_versions(
            project_id,
            ctx.loader.loaders(),
            Some(&ctx.game_version),
            fresh,
        )
        .await?;
    // The API filters already; re-check so a surprising answer cannot
    // install something that does not fit.
    let fitting: Vec<Version> = versions
        .iter()
        .filter(|v| is_compatible(v, ctx))
        .cloned()
        .collect();
    pick_version(&fitting).cloned().ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "no_compatible_version",
            "no version of this project fits the server's loader and Minecraft version",
        )
    })
}

async fn record(
    state: &SharedState,
    action: Action,
    actor: &User,
    ip: Option<std::net::IpAddr>,
    ctx: &Ctx,
    details: String,
) -> Result<(), ApiError> {
    let entry = NewEntry::new(action, ip)
        .actor(actor)
        .target_server(ctx.id, &ctx.rec.name)
        .details(details);
    audit::record(&state.db, entry, db::now()).await?;
    Ok(())
}

async fn describe_projects(
    state: &SharedState,
    server_id: Uuid,
    project_ids: Vec<String>,
) -> Result<Vec<DependencyInfo>, ApiError> {
    let installed = db::mods::list(&state.db, server_id).await?;
    let mut out = Vec::new();
    for project_id in project_ids.into_iter().take(MAX_DEPENDENCY_LOOKUPS) {
        out.push(DependencyInfo {
            installed: installed.iter().any(|m| m.project_id == project_id),
            title: deps::title_of(state, &project_id).await,
            project_id,
        });
    }
    Ok(out)
}

/// The result sent after installing or updating `row`.
async fn install_result(
    state: &SharedState,
    id: Uuid,
    row: InstalledMod,
    version: &Version,
    auto_installed: Vec<InstalledMod>,
    planner: &Planner,
) -> Result<InstallResult, ApiError> {
    Ok(InstallResult {
        installed: row,
        dependencies: describe_projects(state, id, version.required_projects()).await?,
        auto_installed,
        unresolved: planner.unresolved(state).await,
        optional_dependencies: describe_projects(state, id, version.optional_projects()).await?,
    })
}

/// Runs the blocking download in the background pool.
async fn install_blocking(
    state: &SharedState,
    id: Uuid,
    folder: &'static str,
    version: &Version,
    overwrite: bool,
) -> Result<String, ApiError> {
    let file = version
        .primary_file()
        .cloned()
        .ok_or_else(|| ApiError::bad_request("no_jar_file", "this version has no file"))?;
    let dir = state.paths.server_dir(id);
    let st = state.clone();
    tokio::task::spawn_blocking(move || {
        install::install_file(&st.modrinth, &dir, folder, &file, overwrite)
    })
    .await
    .map_err(|e| ApiError::Internal(e.into()))?
    .map_err(ApiError::from)
}

fn installed_row(
    project: &Project,
    version: &Version,
    folder: &str,
    sha512: String,
) -> InstalledMod {
    InstalledMod {
        project_id: project.id.clone(),
        slug: project.slug.clone(),
        title: project.title.clone(),
        version_id: version.id.clone(),
        version_number: version.version_number.clone(),
        folder: folder.to_string(),
        filename: version
            .primary_file()
            .map(|f| f.filename.clone())
            .unwrap_or_default(),
        sha512,
        installed_at: db::now(),
        auto_installed: false,
    }
}

fn page_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(MAX_PAGE).clamp(1, MAX_PAGE)
}

// --- Handlers: server mods ------------------------------------------------

/// What is installed on the server and whether it supports mods at all.
pub async fn list(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ModsOverview>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::View).await?;
    let rec = find(&state, id).await?;
    let loader = Loader::for_server(rec.server_type);
    Ok(Json(ModsOverview {
        supported: loader.is_some(),
        rollback: sqlx::query_scalar("SELECT project_id FROM mod_snapshots WHERE server_id=?")
            .bind(id.to_string())
            .fetch_all(&state.db)
            .await?,
        automatic: sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM automatic_mod_updates WHERE server_id=?)",
        )
        .bind(id.to_string())
        .fetch_one(&state.db)
        .await?,
        loader: loader.map(|l| loader_name(l).to_string()),
        folder: loader.map(|l| l.folder().to_string()),
        game_version: rec.version.clone(),
        modpack: db::mods::find_modpack(&state.db, id).await?,
        mods: db::mods::list(&state.db, id).await?,
    }))
}

/// Searches Modrinth for mods or plugins that fit the server.
pub async fn search(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<SearchQuery>,
) -> Result<Json<SearchResult>, ApiError> {
    let ctx = context(&state, &user, id).await?;
    let facets = facets::mod_facets(ctx.loader, &ctx.game_version);
    let found = state
        .modrinth
        .search(&q.query, &facets, q.offset, page_limit(q.limit))
        .await?;
    let installed = db::mods::list(&state.db, id).await?;
    let mut result = (*found).clone();
    for hit in &mut result.hits {
        hit.installed = installed.iter().any(|m| m.project_id == hit.project_id);
    }
    Ok(Json(result))
}

pub async fn install(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<InstallRequest>,
) -> Result<(StatusCode, Json<InstallResult>), ApiError> {
    let _operation = state.operation(id).await;
    let ctx = context(&state, &user, id).await?;
    let project = mod_project(&state, &req.project_id).await?;
    if db::mods::find(&state.db, id, &project.id).await?.is_some() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "mod_already_installed",
            "this project is already installed; update it instead",
        ));
    }
    let version =
        compatible_version(&state, &ctx, &project.id, req.version_id.as_deref(), false).await?;
    let folder = ctx.loader.folder();
    // Required dependencies first: a mod without them crashes the server.
    let mut planner = Planner::new(&db::mods::list(&state.db, id).await?);
    planner.add(&state, &ctx, &project.id, &version).await?;
    let auto_installed = planner.install_missing(&state, &ctx).await?;
    let sha512 = match install_blocking(&state, id, folder, &version, false).await {
        Ok(sha512) => sha512,
        Err(e) => {
            deps::rollback(&state, &ctx, &auto_installed).await;
            return Err(e);
        }
    };
    let row = installed_row(&project, &version, folder, sha512);
    if !db::mods::insert(&state.db, id, &row).await? {
        // Installed concurrently; do not leave a second copy behind.
        let _ = install::remove_file(&state.paths.server_dir(id), folder, &row.filename);
        deps::rollback(&state, &ctx, &auto_installed).await;
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "mod_already_installed",
            "this project is already installed; update it instead",
        ));
    }
    planner.write_edges(&state, id).await?;
    record(
        &state,
        Action::ServerModInstall,
        &user,
        ip,
        &ctx,
        format!("{} {} ({})", row.title, row.version_number, row.filename),
    )
    .await?;
    deps::record_installs(&state, &user, ip, &ctx, &auto_installed).await?;
    let result = install_result(&state, id, row, &version, auto_installed, &planner).await?;
    Ok((StatusCode::CREATED, Json(result)))
}

/// Versions newer than the installed ones, for every installed project.
pub async fn updates(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<Vec<UpdateAvailable>>, ApiError> {
    let ctx = context(&state, &user, id).await?;
    let installed = db::mods::list(&state.db, id).await?;
    let mut out = Vec::new();
    for m in installed.iter().take(MAX_UPDATE_CHECKS) {
        let latest = match compatible_version(&state, &ctx, &m.project_id, None, false).await {
            Ok(v) => v,
            // Nothing fits any more (e.g. after a Minecraft upgrade).
            Err(ApiError::Client {
                code: "no_compatible_version",
                ..
            }) => continue,
            Err(e) => return Err(e),
        };
        if latest.id != m.version_id {
            out.push(UpdateAvailable {
                project_id: m.project_id.clone(),
                latest: latest.info(),
            });
        }
    }
    Ok(Json(out))
}

pub async fn update(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, project_id)): ApiPath<(Uuid, String)>,
) -> Result<Json<InstallResult>, ApiError> {
    apply_update(state, user, ip, id, project_id, false).await
}

async fn apply_update(
    state: SharedState,
    user: User,
    ip: Option<std::net::IpAddr>,
    id: Uuid,
    project_id: String,
    automatic: bool,
) -> Result<Json<InstallResult>, ApiError> {
    let _operation = state.operation(id).await;
    let ctx = context(&state, &user, id).await?;
    validate_project_ref(&project_id)?;
    let old = db::mods::find(&state.db, id, &project_id)
        .await?
        .ok_or_else(|| ApiError::not_found("mod_not_installed", "this project is not installed"))?;
    let project = mod_project(&state, &project_id).await?;
    let version = compatible_version(&state, &ctx, &project.id, None, true).await?;
    if version.id == old.version_id {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "mod_up_to_date",
            "the newest compatible version is already installed",
        ));
    }
    if automatic {
        let current = state.modrinth.version(&old.version_id).await?;
        let installed = db::mods::list(&state.db, id).await?;
        let published = version.date_published.parse::<jiff::Timestamp>();
        let previous = current.date_published.parse::<jiff::Timestamp>();
        let newer = matches!((published, previous), (Ok(a), Ok(b)) if a > b);
        if !newer
            || version.version_type != "release"
            || version.project_id != project_id
            || version
                .required_projects()
                .iter()
                .any(|dep| !installed.iter().any(|m| &m.project_id == dep))
            || state.backups.job(id).is_some()
            || crate::live::resolve_status(&state, id, &ctx.rec).await.0
                != crate::docker::ServerStatus::Stopped
            || !enabled(&state, id, user.id).await?
        {
            return Err(ApiError::bad_request(
                "automatic_skipped",
                "automatic update conditions no longer met",
            ));
        }
    }
    let folder = ctx.loader.folder();
    let new_name = version
        .primary_file()
        .map(|f| f.filename.as_str())
        .unwrap_or_default();
    let same_name = new_name == old.filename;
    // The new version may need dependencies the old one did not.
    let mut planner = Planner::new(&db::mods::list(&state.db, id).await?);
    planner.add(&state, &ctx, &project.id, &version).await?;
    let auto_installed = planner.install_missing(&state, &ctx).await?;
    snapshot(&state, id, &old).await?;
    let sha512 = match install_blocking(&state, id, folder, &version, same_name).await {
        Ok(sha512) => sha512,
        Err(e) => {
            deps::rollback(&state, &ctx, &auto_installed).await;
            return Err(e);
        }
    };
    let mut row = installed_row(&project, &version, folder, sha512);
    row.auto_installed = old.auto_installed;
    db::mods::set_version(&state.db, id, &row).await?;
    planner.write_edges(&state, id).await?;
    if !same_name {
        if let Err(e) =
            install::remove_file(&state.paths.server_dir(id), &old.folder, &old.filename)
        {
            tracing::warn!(server = %id, "could not remove the old file {}: {e}", old.filename);
        }
    }
    record(
        &state,
        Action::ServerModUpdate,
        &user,
        ip,
        &ctx,
        format!(
            "{} {} -> {}",
            row.title, old.version_number, row.version_number
        ),
    )
    .await?;
    deps::record_installs(&state, &user, ip, &ctx, &auto_installed).await?;
    Ok(Json(
        install_result(&state, id, row, &version, auto_installed, &planner).await?,
    ))
}

pub async fn remove(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, project_id)): ApiPath<(Uuid, String)>,
) -> Result<Json<RemoveResult>, ApiError> {
    let _operation = state.operation(id).await;
    // No Modrinth call and no game version needed here, so Vanilla servers
    // (e.g. after a type change in the future) can still clean up.
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    validate_project_ref(&project_id)?;
    let rec = find(&state, id).await?;
    let m = db::mods::find(&state.db, id, &project_id)
        .await?
        .ok_or_else(|| ApiError::not_found("mod_not_installed", "this project is not installed"))?;
    let dir = state.paths.server_dir(id);
    let (folder, filename) = (m.folder.clone(), m.filename.clone());
    tokio::task::spawn_blocking(move || install::remove_file(&dir, &folder, &filename))
        .await
        .map_err(|e| ApiError::Internal(e.into()))??;
    db::mods::delete(&state.db, id, &project_id).await?;
    let entry = NewEntry::new(Action::ServerModRemove, ip)
        .actor(&user)
        .target_server(id, &rec.name)
        .details(format!("{} ({})", m.title, m.filename));
    audit::record(&state.db, entry, db::now()).await?;
    // Dependencies nobody needs now are offered for removal, not removed.
    let orphans = db::mods::orphans(&state.db, id).await?;
    Ok(Json(RemoveResult {
        orphans: deps::mod_refs(&orphans),
    }))
}

// --- Handlers: modpacks ---------------------------------------------------

pub async fn modpack_search(
    State(state): State<SharedState>,
    AdminUser(_admin): AdminUser,
    ApiQuery(q): ApiQuery<ModpackSearchQuery>,
) -> Result<Json<SearchResult>, ApiError> {
    if let Some(v) = &q.game_version {
        super::servers::validate_version(v)?;
    }
    let facets = facets::modpack_facets(q.game_version.as_deref());
    let found = state
        .modrinth
        .search(&q.query, &facets, q.offset, page_limit(q.limit))
        .await?;
    Ok(Json((*found).clone()))
}

/// Newest versions of a modpack with their loaders and Minecraft versions.
pub async fn modpack_versions(
    State(state): State<SharedState>,
    AdminUser(_admin): AdminUser,
    ApiPath(project_id): ApiPath<String>,
) -> Result<Json<Vec<VersionInfo>>, ApiError> {
    validate_project_ref(&project_id)?;
    let versions = state
        .modrinth
        .project_versions(&project_id, &[], None, false)
        .await?;
    Ok(Json(
        versions
            .iter()
            .filter(|v| modpack_loader(v).is_some())
            .take(30)
            .map(Version::info)
            .collect(),
    ))
}

/// The server type matching the loader of a modpack version.
fn modpack_loader(v: &Version) -> Option<ServerType> {
    let has = |l: &str| v.loaders.iter().any(|x| x == l);
    if has("fabric") {
        Some(ServerType::Fabric)
    } else if has("neoforge") {
        Some(ServerType::Neoforge)
    } else if has("forge") {
        Some(ServerType::Forge)
    } else {
        None
    }
}

/// Checks a modpack selection against Modrinth. Used by server creation.
pub async fn resolve_modpack(
    state: &SharedState,
    sel: &ModpackSelection,
) -> Result<ResolvedModpack, ApiError> {
    validate_project_ref(&sel.project_id)?;
    validate_version_id(&sel.version_id)?;
    let project = state.modrinth.project(&sel.project_id).await?;
    if project.project_type != "modpack" {
        return Err(ApiError::bad_request(
            "not_a_modpack",
            "this Modrinth project is not a modpack",
        ));
    }
    let version = state.modrinth.version(&sel.version_id).await?;
    if version.project_id != project.id {
        return Err(ApiError::bad_request(
            "invalid_modpack_version",
            "this version does not belong to the modpack",
        ));
    }
    let server_type = modpack_loader(&version).ok_or_else(|| {
        ApiError::bad_request(
            "unsupported_modpack_loader",
            "only Fabric, Forge and NeoForge modpacks are supported",
        )
    })?;
    let game_version = version
        .game_versions
        .iter()
        .find_map(|v| super::servers::validate_version(v).ok())
        .ok_or_else(|| {
            ApiError::bad_request(
                "unsupported_modpack_version",
                "the modpack does not name a usable Minecraft version",
            )
        })?;
    Ok(ResolvedModpack {
        pack: Modpack {
            project_id: project.id.clone(),
            version_id: version.id.clone(),
            title: project.title.clone(),
        },
        server_type,
        game_version,
    })
}

#[derive(Deserialize)]
pub struct Automatic {
    enabled: bool,
}

pub async fn automatic(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<Automatic>,
) -> Result<StatusCode, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let rec = find(&state, id).await?;
    if req.enabled {
        if Loader::for_server(rec.server_type).is_none() {
            return Err(ApiError::bad_request(
                "no_mod_support",
                "unsupported server",
            ));
        }
        sqlx::query("INSERT INTO automatic_mod_updates(server_id,user_id,next_check) VALUES(?,?,0) ON CONFLICT(server_id) DO UPDATE SET user_id=excluded.user_id")
            .bind(id.to_string()).bind(user.id).execute(&state.db).await?;
    } else {
        sqlx::query("DELETE FROM automatic_mod_updates WHERE server_id=?")
            .bind(id.to_string())
            .execute(&state.db)
            .await?;
    }
    let entry = NewEntry::new(Action::ServerModAutomatic, ip)
        .actor(&user)
        .target_server(id, &rec.name)
        .details(format!("enabled={}", req.enabled));
    audit::record(&state.db, entry, db::now()).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn enabled(state: &SharedState, id: Uuid, uid: i64) -> Result<bool, ApiError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM automatic_mod_updates WHERE server_id=? AND user_id=?)",
    )
    .bind(id.to_string())
    .bind(uid)
    .fetch_one(&state.db)
    .await?)
}

pub(super) async fn run_due(state: &SharedState, id: Uuid, uid: i64) -> Result<(), ApiError> {
    let rec = find(state, id).await?;
    if state.backups.job(id).is_some()
        || crate::live::resolve_status(state, id, &rec).await.0
            != crate::docker::ServerStatus::Stopped
    {
        return Ok(());
    }
    let Some(actor) = db::users::find_by_id(&state.db, uid).await? else {
        return Ok(());
    };
    let now = db::now();
    let claimed = sqlx::query(
        "UPDATE automatic_mod_updates SET next_check=? WHERE server_id=? AND user_id=? AND next_check<=?"
    )
    .bind(now + 86400)
    .bind(id.to_string())
    .bind(uid)
    .bind(now)
    .execute(&state.db).await?;
    if claimed.rows_affected() == 0 {
        return Ok(());
    }
    let Json(candidates) =
        updates(State(state.clone()), CurrentUser(actor.user), ApiPath(id)).await?;
    for candidate in candidates {
        if candidate.latest.version_type != "release" {
            continue;
        }
        let Some(actor) = db::users::find_by_id(&state.db, uid).await? else {
            break;
        };
        if let Err(e) = apply_update(
            state.clone(),
            actor.user,
            None,
            id,
            candidate.project_id.clone(),
            true,
        )
        .await
        {
            tracing::warn!(server=%id,project=%candidate.project_id,error=?e,"automatic mod update skipped");
        }
    }
    Ok(())
}

pub async fn worker(state: SharedState) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(300)).await;
        match sqlx::query_as::<_, (String, i64)>(
            "SELECT server_id,user_id FROM automatic_mod_updates WHERE next_check<=?",
        )
        .bind(db::now())
        .fetch_all(&state.db)
        .await
        {
            Ok(rows) => {
                for (key, uid) in rows {
                    if let Ok(id) = Uuid::parse_str(&key) {
                        if let Err(e) = run_due(&state, id, uid).await {
                            tracing::warn!(server=%id,error=?e,"automatic mod check failed");
                        }
                    }
                }
            }
            Err(e) => tracing::warn!(error=?e,"cannot load automatic updates"),
        }
    }
}

// Keep the previous verified JAR outside the game container's writable mount.
fn verified_copy(
    mut input: std::fs::File,
    mut output: std::fs::File,
    expected: &str,
) -> anyhow::Result<()> {
    use sha2::{Digest, Sha512};
    use std::io::{Read, Write};
    let mut hash = Sha512::new();
    let mut buf = [0u8; 32768];
    let mut size = 0;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        anyhow::ensure!(size <= crate::modrinth::MAX_JAR_BYTES, "oversized mod");
        hash.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    anyhow::ensure!(
        crate::modrinth::hex(&hash.finalize()) == expected,
        "mod checksum mismatch"
    );
    output.sync_all()?;
    Ok(())
}

async fn snapshot(state: &SharedState, id: Uuid, old: &InstalledMod) -> Result<(), ApiError> {
    use crate::files::{fs, RelPath, Root};
    let dir = state.paths.server_dir(id);
    let vault = state
        .paths
        .data_dir
        .join("mod-history")
        .join(id.to_string());
    let saved = old.clone();
    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        std::fs::create_dir_all(&vault)?;
        let root = Root::open(&dir)?;
        let path = RelPath::parse(&format!("{}/{}", saved.folder, saved.filename))?;
        let (input, _) = fs::open_file(&root, &path)?;
        let partial = vault.join("pending");
        let out = std::fs::File::create(&partial)?;
        verified_copy(input, out, &saved.sha512)?;
        std::fs::rename(partial, vault.join(saved.sha512))?;
        Ok(())
    })
    .await
    .map_err(anyhow::Error::from)??;
    sqlx::query("INSERT INTO mod_snapshots VALUES(?,?,?) ON CONFLICT(server_id,project_id) DO UPDATE SET payload=excluded.payload")
      .bind(id.to_string()).bind(&old.project_id).bind(serde_json::json!(old).to_string()).execute(&state.db).await?;
    Ok(())
}

pub async fn rollback(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, project)): ApiPath<(Uuid, String)>,
) -> Result<StatusCode, ApiError> {
    use crate::files::{fs, RelPath, Root};
    let _operation = state.operation(id).await;
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let rec = find(&state, id).await?;
    if state.backups.job(id).is_some()
        || crate::live::resolve_status(&state, id, &rec).await.0
            != crate::docker::ServerStatus::Stopped
    {
        return Err(ApiError::bad_request(
            "server_not_stopped",
            "stop the server first",
        ));
    }
    let payload = sqlx::query_scalar::<_, String>(
        "SELECT payload FROM mod_snapshots WHERE server_id=? AND project_id=?",
    )
    .bind(id.to_string())
    .bind(&project)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| ApiError::not_found("missing_snapshot", "no previous version"))?;
    let old: InstalledMod = serde_json::from_str(&payload).map_err(anyhow::Error::from)?;
    let current = db::mods::find(&state.db, id, &project)
        .await?
        .ok_or_else(|| ApiError::not_found("mod_not_installed", "no installed mod"))?;
    if old.sha512.len() != 128
        || !old.sha512.bytes().all(|c| c.is_ascii_hexdigit())
        || old.project_id != project
        || old.folder != current.folder
    {
        return Err(ApiError::bad_request(
            "invalid_snapshot",
            "invalid snapshot",
        ));
    }
    let path = state
        .paths
        .data_dir
        .join("mod-history")
        .join(id.to_string())
        .join(&old.sha512);
    let dir = state.paths.server_dir(id);
    let saved = old.clone();
    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        let same = current.filename == saved.filename;
        let root = Root::open(&dir)?;
        let (tmp, out) = fs::prepare_upload(
            &root,
            &RelPath::parse(&saved.folder)?,
            &saved.filename,
            same,
        )?;
        verified_copy(std::fs::File::open(path)?, out, &saved.sha512)?;
        tmp.commit(same)?;
        if !same {
            install::remove_file(&dir, &current.folder, &current.filename)?;
        }
        Ok(())
    })
    .await
    .map_err(anyhow::Error::from)??;
    db::mods::set_version(&state.db, id, &old).await?;
    sqlx::query("DELETE FROM automatic_mod_updates WHERE server_id=?")
        .bind(id.to_string())
        .execute(&state.db)
        .await?;
    sqlx::query("DELETE FROM mod_snapshots WHERE server_id=? AND project_id=?")
        .bind(id.to_string())
        .bind(&project)
        .execute(&state.db)
        .await?;
    audit::record(
        &state.db,
        NewEntry::new(Action::ServerModUpdate, ip)
            .actor(&user)
            .target_server(id, &rec.name)
            .details(format!("rollback {project} {}", old.version_number)),
        db::now(),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
