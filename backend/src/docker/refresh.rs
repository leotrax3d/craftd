//! Brings containers created by older craftd versions up to date.
//!
//! A container's settings (restart policy, capabilities, security options)
//! are fixed when it is created. When craftd changes them
//! ([`super::CONFIG_REVISION`]), existing containers would keep the old ones
//! forever; for example autopause never worked on containers created with
//! `no-new-privileges` (see [`super::ContainerSpec::no_new_privileges`]).
//!
//! Before a server is started or restarted, [`recreate_if_outdated`] checks
//! the container and, if it is outdated, replaces it with a new one built
//! from the stored server settings:
//!
//! 1. the container must carry the craftd labels ([`super::Managed`]), as
//!    for every other operation;
//! 2. it is stopped if it was running (restarts only);
//! 3. it is renamed out of the way, the new container is created under the
//!    original name, the database points to it, then the old one is removed.
//!    If creating fails, the old name is restored.
//!
//! The server's files are a bind mount and are never touched. Failures are
//! logged and the old container is used as it is: an outdated container is
//! better than a server that does not start.

use uuid::Uuid;

use super::{container_spec, guard, DockerError, Managed, ModpackSettings, ServerSettings, IMAGE};
use crate::{
    db::{self, servers::ServerRecord},
    state::AppState,
};

/// Replaces `managed` if it was created with outdated settings. Returns the
/// new container, or `None` if nothing changed (up to date, running and not
/// allowed to stop, or the refresh failed).
///
/// `stop_running` lets a running container be stopped first (restarts); a
/// start never touches a running one. The caller holds the server's
/// operation lock.
pub async fn recreate_if_outdated(
    state: &AppState,
    id: Uuid,
    rec: &ServerRecord,
    managed: &Managed,
    stop_running: bool,
) -> Option<Managed> {
    if !managed.config_outdated() || (managed.is_running() && !stop_running) {
        return None;
    }
    match recreate(state, id, rec, managed).await {
        Ok(new) => {
            tracing::info!(server = %id, "recreated the container with current settings");
            Some(new)
        }
        Err(e) => {
            tracing::warn!(server = %id, "cannot update the container, using the old one: {e}");
            None
        }
    }
}

fn other(e: impl std::fmt::Display) -> DockerError {
    DockerError::Other(e.to_string())
}

pub(crate) async fn recreate(
    state: &AppState,
    id: Uuid,
    rec: &ServerRecord,
    old: &Managed,
) -> Result<Managed, DockerError> {
    let password = db::servers::rcon_password(&state.db, id)
        .await
        .map_err(other)?
        .ok_or_else(|| other("server without rcon password"))?;
    let modpack = db::mods::find_modpack(&state.db, id).await.map_err(other)?;
    let spec = container_spec(&ServerSettings {
        server_id: id,
        server_type: rec.server_type,
        version: &rec.version,
        port: u16::try_from(rec.port).map_err(other)?,
        memory_mb: u32::try_from(rec.memory_mb).map_err(other)?,
        autopause: rec.autopause,
        // Servers cannot be created without accepting the EULA.
        eula_accepted: true,
        rcon_password: &password,
        bind_source: state.paths.host_server_dir(id),
        modpack: modpack.as_ref().map(|p| ModpackSettings {
            project_id: &p.project_id,
            version_id: &p.version_id,
        }),
    });
    // Everything that may fail without side effects comes first.
    state.docker.ensure_image(IMAGE).await?;
    if old.is_running() {
        state.crash.expect_stop(id, db::now());
        state.docker.stop(old).await?;
    }
    let old_name = format!("{}-old", spec.container_name());
    state.docker.rename(old, &old_name).await?;
    let created = match state.docker.create(&spec).await {
        Ok(created) => created,
        Err(e) => {
            if let Err(e) = state.docker.rename(old, &spec.container_name()).await {
                tracing::error!(server = %id, "cannot restore the container name: {e}");
            }
            return Err(e);
        }
    };
    let new = guard(&*state.docker, &created, id).await?;
    // Commit the replacement and its resources together. A concurrent port
    // reservation or deletion must leave the previous container usable.
    let saved = sqlx::query("UPDATE servers SET container_id=?, server_type=?, version=?, port=?, memory_mb=?, autopause=?, updated_at=? WHERE id=? AND container_id=?")
        .bind(new.id()).bind(rec.server_type.as_str()).bind(&rec.version).bind(rec.port).bind(rec.memory_mb).bind(rec.autopause)
        .bind(db::now()).bind(id.to_string()).bind(old.id()).execute(&state.db).await;
    if !matches!(&saved, Ok(r) if r.rows_affected()==1) {
        state.docker.remove(&new).await?;
        state.docker.rename(old, &spec.container_name()).await?;
        return Err(saved.err().map(other).unwrap_or(DockerError::NotFound));
    }
    if let Err(e) = state.docker.remove(old).await {
        tracing::warn!(server = %id, "cannot remove the old container: {e}");
    }
    Ok(new)
}
