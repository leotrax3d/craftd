//! Required dependencies of Modrinth mods.
//!
//! Modrinth lists what a version needs (`dependency_type == "required"`).
//! A mod installed without them crashes the server at startup ("Incompatible
//! mods found"), so craftd installs them too:
//!
//! - The [`Planner`] walks the required dependencies recursively, skipping
//!   what is installed already. Each one gets the newest version that fits
//!   the server's loader and Minecraft version, like any other install.
//!   Optional dependencies are only listed, never installed.
//! - [`Planner::install_missing`] downloads them with the same checks as a
//!   mod the user picked (host, file name, SHA-512, size). If one fails, the
//!   ones installed before it are removed again.
//! - Dependencies are stored with `auto_installed = true` and who needs them
//!   (`server_mod_deps`). When the last project that needs one is removed,
//!   it is offered for removal ([`remove`] returns it, [`remove_orphans`]
//!   removes it).
//! - [`check`] does the same for mods that are installed already (for
//!   example before this existed).
//!
//! A dependency that cannot be installed (not on Modrinth for this loader
//! and version, or a file of that name exists) does not stop the install of
//! the mod itself; it is reported as unresolved.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};

use axum::{extract::State, Json};
use serde::Serialize;
use ts_rs::TS;
use uuid::Uuid;

use super::{
    compatible_version, context, install_blocking, installed_row, mod_project, record, Ctx,
    MAX_UPDATE_CHECKS,
};
use crate::{
    api::{servers::find, ApiPath, ClientIp},
    auth::{
        extract::CurrentUser,
        permissions::{require_server_permission, Permission},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        mods::InstalledMod,
        users::User,
    },
    error::ApiError,
    modrinth::{client::Project, client::Version, install, ModrinthError},
    state::SharedState,
};

/// Most dependencies installed by one request.
pub(super) const MAX_DEPENDENCY_INSTALLS: usize = 25;

/// Why a required dependency was not installed.
const UNRESOLVABLE: [&str; 4] = [
    "not_a_mod",
    "modrinth_not_found",
    "no_compatible_version",
    "invalid_modrinth_input",
];

/// A required dependency that is missing.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct UnresolvedDependency {
    pub project_id: String,
    pub title: String,
    /// `no_compatible_version`, `modrinth_not_found`, `not_a_mod`,
    /// `file_exists` or `too_many_dependencies`.
    pub reason: String,
}

/// A project by ID and name.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ModRef {
    pub project_id: String,
    pub title: String,
}

/// Answer to removing a project.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct RemoveResult {
    /// Auto-installed dependencies nothing needs any more. They stay
    /// installed until the user agrees to remove them.
    pub orphans: Vec<ModRef>,
}

/// Answer to checking the installed projects.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct DependencyCheck {
    /// Missing required dependencies that were installed now.
    pub installed: Vec<InstalledMod>,
    /// Required dependencies that could not be installed.
    pub unresolved: Vec<UnresolvedDependency>,
    /// Projects whose dependencies were looked at.
    pub checked: u32,
}

/// Collects the required dependencies of one or more versions.
pub(super) struct Planner {
    /// Project IDs installed or planned.
    seen: HashSet<String>,
    installs: Vec<(Arc<Project>, Version)>,
    unresolved: Vec<(String, &'static str)>,
    /// Who needs whom, by project ID.
    edges: HashMap<String, Vec<String>>,
}

impl Planner {
    pub(super) fn new(installed: &[InstalledMod]) -> Self {
        Self {
            seen: installed.iter().map(|m| m.project_id.clone()).collect(),
            installs: Vec::new(),
            unresolved: Vec::new(),
            edges: HashMap::new(),
        }
    }

    /// Adds the required dependencies of `version` (a version of
    /// `project_id`), and theirs. Network failures are errors; a dependency
    /// that does not exist for this server is only noted.
    pub(super) async fn add(
        &mut self,
        state: &SharedState,
        ctx: &Ctx,
        project_id: &str,
        version: &Version,
    ) -> Result<(), ApiError> {
        self.seen.insert(project_id.to_string());
        // Present even without dependencies, so stale ones are cleared.
        self.edges.entry(project_id.to_string()).or_default();
        let mut queue: VecDeque<(String, String)> = version
            .required_projects()
            .into_iter()
            .map(|dep| (project_id.to_string(), dep))
            .collect();
        while let Some((parent, dep)) = queue.pop_front() {
            let deps = self.edges.entry(parent).or_default();
            if !deps.contains(&dep) {
                deps.push(dep.clone());
            }
            if !self.seen.insert(dep.clone()) {
                continue;
            }
            if self.installs.len() >= MAX_DEPENDENCY_INSTALLS {
                self.unresolved.push((dep, "too_many_dependencies"));
                continue;
            }
            match resolve(state, ctx, &dep).await {
                Ok((project, version)) => {
                    for next in version.required_projects() {
                        queue.push_back((project.id.clone(), next));
                    }
                    self.installs.push((project, version));
                }
                Err(ApiError::Client { code, .. }) if UNRESOLVABLE.contains(&code) => {
                    self.unresolved.push((dep, code));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Downloads and records the missing dependencies. On failure, the ones
    /// installed so far are removed again.
    pub(super) async fn install_missing(
        &mut self,
        state: &SharedState,
        ctx: &Ctx,
    ) -> Result<Vec<InstalledMod>, ApiError> {
        let folder = ctx.loader.folder();
        let mut done: Vec<InstalledMod> = Vec::new();
        // Deepest dependencies first.
        for (project, version) in self.installs.iter().rev() {
            let sha512 = match install_blocking(state, ctx.id, folder, version, false).await {
                Ok(sha512) => sha512,
                Err(ApiError::Client {
                    code: "mod_file_exists",
                    ..
                }) => {
                    // A jar of that name is there already (uploaded by hand).
                    self.unresolved.push((project.id.clone(), "file_exists"));
                    continue;
                }
                Err(e) => {
                    rollback(state, ctx, &done).await;
                    return Err(e);
                }
            };
            let mut row = installed_row(project, version, folder, sha512);
            row.auto_installed = true;
            match db::mods::insert(&state.db, ctx.id, &row).await {
                Ok(true) => done.push(row),
                Ok(false) => remove_file(state, ctx, &row).await,
                Err(e) => {
                    remove_file(state, ctx, &row).await;
                    rollback(state, ctx, &done).await;
                    return Err(e.into());
                }
            }
        }
        Ok(done)
    }

    /// Stores who needs whom, for the projects that are installed.
    pub(super) async fn write_edges(&self, state: &SharedState, id: Uuid) -> Result<(), ApiError> {
        for (project_id, deps) in &self.edges {
            if db::mods::find(&state.db, id, project_id).await?.is_some() {
                db::mods::set_dependencies(&state.db, id, project_id, deps).await?;
            }
        }
        Ok(())
    }

    /// The dependencies that are still missing, with their names.
    pub(super) async fn unresolved(&self, state: &SharedState) -> Vec<UnresolvedDependency> {
        let mut out = Vec::new();
        for (project_id, reason) in &self.unresolved {
            out.push(UnresolvedDependency {
                title: title_of(state, project_id).await,
                project_id: project_id.clone(),
                reason: (*reason).to_string(),
            });
        }
        out
    }
}

/// The project and its newest compatible version.
async fn resolve(
    state: &SharedState,
    ctx: &Ctx,
    dep: &str,
) -> Result<(Arc<Project>, Version), ApiError> {
    let project = mod_project(state, dep).await?;
    let version = compatible_version(state, ctx, &project.id, None, false).await?;
    Ok((project, version))
}

pub(super) async fn title_of(state: &SharedState, project_id: &str) -> String {
    match state.modrinth.project(project_id).await {
        Ok(p) => p.title.clone(),
        Err(_) => project_id.to_string(),
    }
}

async fn remove_file(state: &SharedState, ctx: &Ctx, row: &InstalledMod) {
    let dir = state.paths.server_dir(ctx.id);
    let (folder, filename) = (row.folder.clone(), row.filename.clone());
    let res =
        tokio::task::spawn_blocking(move || install::remove_file(&dir, &folder, &filename)).await;
    if !matches!(res, Ok(Ok(()))) {
        tracing::warn!(server = %ctx.id, "could not remove {}", row.filename);
    }
}

/// Undoes dependency installs after a later step failed.
pub(super) async fn rollback(state: &SharedState, ctx: &Ctx, rows: &[InstalledMod]) {
    for row in rows {
        remove_file(state, ctx, row).await;
        if let Err(e) = db::mods::delete(&state.db, ctx.id, &row.project_id).await {
            tracing::warn!(server = %ctx.id, "could not forget {}: {e}", row.project_id);
        }
    }
}

/// Audit entries for installed dependencies.
pub(super) async fn record_installs(
    state: &SharedState,
    user: &User,
    ip: Option<std::net::IpAddr>,
    ctx: &Ctx,
    rows: &[InstalledMod],
) -> Result<(), ApiError> {
    for row in rows {
        record(
            state,
            Action::ServerModInstall,
            user,
            ip,
            ctx,
            format!(
                "{} {} ({}), dependency",
                row.title, row.version_number, row.filename
            ),
        )
        .await?;
    }
    Ok(())
}

pub(super) fn mod_refs(rows: &[InstalledMod]) -> Vec<ModRef> {
    rows.iter()
        .map(|m| ModRef {
            project_id: m.project_id.clone(),
            title: m.title.clone(),
        })
        .collect()
}

// --- Handlers -------------------------------------------------------------

/// Installs the missing required dependencies of everything installed.
pub async fn check(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<DependencyCheck>, ApiError> {
    let _operation = state.operation(id).await;
    let ctx = context(&state, &user, id).await?;
    let installed = db::mods::list(&state.db, id).await?;
    let mut planner = Planner::new(&installed);
    let mut checked = 0;
    for m in installed.iter().take(MAX_UPDATE_CHECKS) {
        let version = match state.modrinth.version(&m.version_id).await {
            Ok(v) => v,
            // Removed from Modrinth: nothing to read.
            Err(ModrinthError::NotFound) => continue,
            Err(e) => return Err(e.into()),
        };
        planner.add(&state, &ctx, &m.project_id, &version).await?;
        checked += 1;
    }
    let added = planner.install_missing(&state, &ctx).await?;
    planner.write_edges(&state, id).await?;
    record_installs(&state, &user, ip, &ctx, &added).await?;
    Ok(Json(DependencyCheck {
        installed: added,
        unresolved: planner.unresolved(&state).await,
        checked,
    }))
}

/// Removes the auto-installed dependencies nothing needs any more, and
/// those that only they needed.
pub async fn remove_orphans(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<Vec<ModRef>>, ApiError> {
    let _operation = state.operation(id).await;
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let rec = find(&state, id).await?;
    let mut removed = Vec::new();
    // A removed dependency may have been the last user of another one.
    for _ in 0..MAX_DEPENDENCY_INSTALLS {
        let orphans = db::mods::orphans(&state.db, id).await?;
        if orphans.is_empty() {
            break;
        }
        for m in orphans {
            let dir = state.paths.server_dir(id);
            let (folder, filename) = (m.folder.clone(), m.filename.clone());
            tokio::task::spawn_blocking(move || install::remove_file(&dir, &folder, &filename))
                .await
                .map_err(|e| ApiError::Internal(e.into()))??;
            db::mods::delete(&state.db, id, &m.project_id).await?;
            let entry = NewEntry::new(Action::ServerModRemove, ip)
                .actor(&user)
                .target_server(id, &rec.name)
                .details(format!("{} ({}), unused dependency", m.title, m.filename));
            audit::record(&state.db, entry, db::now()).await?;
            removed.push(ModRef {
                project_id: m.project_id,
                title: m.title,
            });
        }
    }
    Ok(Json(removed))
}
