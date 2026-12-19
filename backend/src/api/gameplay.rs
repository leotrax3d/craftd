use axum::{extract::State, http::StatusCode, Json};
use serde::Deserialize;
use std::collections::BTreeMap;
use uuid::Uuid;

use super::{players::rcon_exec, servers::find, ApiJson, ApiPath, ClientIp};
use crate::{
    auth::{
        extract::CurrentUser,
        permissions::{require_server_permission, Permission},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
    },
    docker::{Managed, ServerStatus},
    error::ApiError,
    state::SharedState,
};

const RULES: &[(&str, &str, &str)] = &[
    ("inventory", "keepInventory", "keep_inventory"),
    ("mobGriefing", "mobGriefing", "mob_griefing"),
    ("daylight", "doDaylightCycle", "advance_time"),
    ("weather", "doWeatherCycle", "advance_weather"),
    ("fire", "fireDamage", "fire_damage"),
];

pub(super) async fn running(
    state: &SharedState,
    id: Uuid,
    record: &db::servers::ServerRecord,
) -> Result<Managed, ApiError> {
    match crate::live::resolve_status(state, id, record).await {
        (ServerStatus::Running, Some(managed)) => Ok(managed),
        _ => Err(ApiError::new(
            StatusCode::CONFLICT,
            "server_not_running",
            "server must be running",
        )),
    }
}

fn value(output: &str) -> Option<bool> {
    let (_, value) = output.rsplit_once(" is currently set to: ")?;
    match value.trim_end_matches('.') {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

async fn read_rule(
    state: &SharedState,
    id: Uuid,
    managed: &Managed,
    legacy: &str,
    modern: &str,
) -> Result<Option<(String, bool)>, ApiError> {
    for name in [format!("minecraft:{modern}"), legacy.to_owned()] {
        let reply = rcon_exec(state, id, managed, &format!("gamerule {name}")).await?;
        if let Some(value) = value(&reply) {
            return Ok(Some((name, value)));
        }
    }
    Ok(None)
}

pub async fn read(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<BTreeMap<&'static str, bool>>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let managed = running(&state, id, &find(&state, id).await?).await?;
    let mut result = BTreeMap::new();
    for &(key, legacy, modern) in RULES {
        if let Some((_, value)) = read_rule(&state, id, &managed, legacy, modern).await? {
            result.insert(key, value);
        }
    }
    Ok(Json(result))
}

#[derive(Deserialize)]
pub struct RuleChange {
    rule: String,
    enabled: bool,
}

fn unavailable() -> ApiError {
    ApiError::bad_request(
        "gamerule_unavailable",
        "rule is unavailable or its value could not be verified",
    )
}

pub async fn write(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(change): ApiJson<RuleChange>,
) -> Result<Json<bool>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let &(_, legacy, modern) = RULES
        .iter()
        .find(|rule| rule.0 == change.rule)
        .ok_or_else(unavailable)?;
    let _operation = state.operation(id).await;
    let record = find(&state, id).await?;
    let managed = running(&state, id, &record).await?;
    let (name, before) = read_rule(&state, id, &managed, legacy, modern)
        .await?
        .ok_or_else(unavailable)?;
    if before != change.enabled {
        let command = format!("gamerule {name} {}", change.enabled);
        let entry = NewEntry::new(Action::ServerPropertiesUpdate, ip)
            .actor(&user)
            .target_server(id, &record.name)
            .details(command.clone());
        audit::record(&state.db, entry, db::now()).await?;
        rcon_exec(&state, id, &managed, &command).await?;
        let reply = rcon_exec(&state, id, &managed, &format!("gamerule {name}")).await?;
        if value(&reply) != Some(change.enabled) {
            return Err(unavailable());
        }
    }
    Ok(Json(change.enabled))
}

pub async fn spark(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<String>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Console).await?;
    let managed = running(&state, id, &find(&state, id).await?).await?;
    Ok(Json(rcon_exec(&state, id, &managed, "spark tps").await?))
}

#[test]
fn parses_vanilla_rule_response() {
    assert_eq!(
        value("Gamerule keepInventory is currently set to: true"),
        Some(true)
    );
    assert_eq!(
        value("Gamerule minecraft:keep_inventory is currently set to: false"),
        Some(false)
    );
    assert_eq!(value("Unknown game rule"), None);
}
