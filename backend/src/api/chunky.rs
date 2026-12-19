use axum::{extract::State, http::StatusCode, Json};
use serde::Deserialize;
use ts_rs::TS;
use uuid::Uuid;

use super::{gameplay::running, players::rcon_exec, servers::find, ApiJson, ApiPath, ClientIp};
use crate::{
    auth::{
        extract::{AdminUser, CurrentUser},
        permissions::{require_server_permission, Permission},
    },
    backups::job::{self, Requester},
    db::{
        self,
        audit::{self, Action, NewEntry},
    },
    error::ApiError,
    scheduler::runner::Outcome,
    state::SharedState,
};

#[derive(Deserialize, TS)]
#[ts(export)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ChunkyRequest {
    Start {
        world: String,
        x: i32,
        z: i32,
        radius: u32,
    },
    Pause {
        world: String,
    },
    Resume {
        world: String,
    },
    Cancel {
        world: String,
    },
}

fn invalid() -> ApiError {
    ApiError::bad_request("chunky_invalid", "invalid Chunky world, center, or radius")
}

fn world_name(name: &str) -> Result<&str, ApiError> {
    if name.is_empty()
        || name.len() > 80
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-/".contains(&b))
    {
        return Err(invalid());
    }
    Ok(name)
}

fn area(world: &str, x: i32, z: i32, radius: u32) -> Result<String, ApiError> {
    if !(16..=30_000_000).contains(&radius)
        || [x, z]
            .iter()
            .any(|v| v.unsigned_abs().saturating_add(radius) > 30_000_000)
    {
        return Err(invalid());
    }
    Ok(format!("{} square {x} {z} {radius}", world_name(world)?))
}

fn unavailable() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "chunky_unavailable",
        "Chunky did not answer over RCON",
    )
}

fn plugin_reply(reply: String) -> Result<String, ApiError> {
    if reply.starts_with("[Chunky] ") {
        Ok(reply)
    } else {
        Err(unavailable())
    }
}

pub async fn progress(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<String>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Console).await?;
    let managed = running(&state, id, &find(&state, id).await?).await?;
    Ok(Json(plugin_reply(
        rcon_exec(&state, id, &managed, "chunky progress").await?,
    )?))
}

pub async fn control(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<ChunkyRequest>,
) -> Result<Json<String>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Console).await?;
    let (command, cancel) = match request {
        ChunkyRequest::Start {
            world,
            x,
            z,
            radius,
        } => (
            format!("chunky start {}", area(&world, x, z, radius)?),
            false,
        ),
        ChunkyRequest::Pause { world } => (format!("chunky pause {}", world_name(&world)?), false),
        ChunkyRequest::Resume { world } => {
            (format!("chunky continue {}", world_name(&world)?), false)
        }
        ChunkyRequest::Cancel { world } => (format!("chunky cancel {}", world_name(&world)?), true),
    };
    let _operation = state.operation(id).await;
    let rec = find(&state, id).await?;
    let managed = running(&state, id, &rec).await?;
    if state.backups.job(id).is_some() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "server_busy",
            "backup or restore is running",
        ));
    }
    let entry = NewEntry::new(Action::ServerChunky, ip)
        .actor(&user)
        .target_server(id, &rec.name)
        .details(command.clone());
    audit::record(&state.db, entry, db::now()).await?;
    let reply = plugin_reply(rcon_exec(&state, id, &managed, &command).await?)?;
    if cancel && reply.contains("/chunky confirm") {
        return Ok(Json(plugin_reply(
            rcon_exec(&state, id, &managed, "chunky confirm").await?,
        )?));
    }
    Ok(Json(reply))
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct ChunkyTrimRequest {
    world: String,
    x: i32,
    z: i32,
    radius: u32,
    confirmed: bool,
}

pub async fn trim(
    State(state): State<SharedState>,
    AdminUser(user): AdminUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<ChunkyTrimRequest>,
) -> Result<Json<String>, ApiError> {
    if !request.confirmed {
        return Err(invalid());
    }
    let area = area(&request.world, request.x, request.z, request.radius)?;
    let rec = find(&state, id).await?;
    let managed = running(&state, id, &rec).await?;
    async fn idle(
        state: &SharedState,
        id: Uuid,
        managed: &crate::docker::Managed,
    ) -> Result<(), ApiError> {
        if rcon_exec(state, id, managed, "chunky progress").await? == "[Chunky] No tasks running." {
            Ok(())
        } else {
            Err(ApiError::bad_request(
                "chunky_trim_unavailable",
                "requires English Chunky and no active generation",
            ))
        }
    }
    idle(&state, id, &managed).await?;
    let (_, backup) = job::start_backup(
        &state,
        id,
        &rec,
        None,
        Requester {
            user: Some(user.clone()),
            ip,
        },
    )
    .await
    .map_err(|e| {
        ApiError::new(
            StatusCode::CONFLICT,
            e.code(),
            "could not start safety backup",
        )
    })?;
    if backup.await.ok() != Some(Outcome::Success("backup_saved")) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "chunky_trim_backup_failed",
            "safety backup failed or completed with a warning",
        ));
    }
    let _operation = state.operation(id).await;
    let rec = find(&state, id).await?;
    let managed = running(&state, id, &rec).await?;
    idle(&state, id, &managed).await?;
    if state.backups.job(id).is_some() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "server_busy",
            "backup or restore is running",
        ));
    }
    let command = format!("chunky trim {area} {} outside inhabited=0", request.radius);
    let entry = NewEntry::new(Action::ServerChunky, ip)
        .actor(&user)
        .target_server(id, &rec.name)
        .details(command.clone());
    audit::record(&state.db, entry, db::now()).await?;
    let reply = rcon_exec(&state, id, &managed, &command).await?;
    if !trim_ready(&reply) {
        return Err(ApiError::bad_request(
            "chunky_trim_unavailable",
            "Chunky did not confirm the inhabited-time filter",
        ));
    }
    rcon_exec(&state, id, &managed, "chunky confirm")
        .await
        .map(Json)
}

fn trim_ready(reply: &str) -> bool {
    reply.contains("outside of the")
        && reply.contains("type '/chunky confirm'")
        && reply.contains("Filtering chunks by a maximum inhabited time of 0 ticks.")
}

#[test]
fn validates_arguments_and_requires_filtered_trim() {
    assert!(area("world; stop", 0, 0, 500).is_err());
    assert!(area("world", i32::MIN, 0, 500).is_err());
    assert!(area("minecraft:overworld", 0, -50, 500).is_ok());
    let confirmation = "[Chunky] Chunks outside of the square will be deleted. To proceed, type '/chunky confirm'.";
    assert!(!trim_ready(confirmation));
    assert!(trim_ready(&format!(
        "{confirmation}\n[Chunky] Filtering chunks by a maximum inhabited time of 0 ticks."
    )));
    assert!(plugin_reply("Unknown command".into()).is_err());
}
