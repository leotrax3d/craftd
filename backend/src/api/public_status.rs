use axum::{extract::State, http::header, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{ApiJson, ApiPath};
use crate::{auth::extract::AdminUser, db, error::ApiError, state::SharedState};

pub async fn list(
    State(state): State<SharedState>,
) -> Result<([(header::HeaderName, &'static str); 1], Json<Vec<Value>>), ApiError> {
    let rows = sqlx::query_as::<
        _,
        (
            String,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<f64>,
        ),
    >(
        "SELECT s.name, m.n_run, m.n_sleep, m.n_stop, m.n_crash, m.players_avg
         FROM servers s LEFT JOIN server_stats m ON m.server_id=s.id AND m.res=0 AND m.ts=(
             SELECT max(ts) FROM server_stats WHERE server_id=s.id AND res=0 AND ts>=?
         ) WHERE s.public_status=1 ORDER BY s.name COLLATE NOCASE, s.id",
    )
    .bind(db::now() - 90)
    .fetch_all(&state.db)
    .await?;
    let servers = rows
        .into_iter()
        .map(|(name, running, sleeping, stopped, crashed, players)| {
            let status = match (running, sleeping, stopped, crashed) {
                (Some(1), _, _, _) => "running",
                (_, Some(1), _, _) => "sleeping",
                (_, _, Some(1), _) => "stopped",
                (_, _, _, Some(1)) => "crashed",
                _ => "unknown",
            };
            json!({"name":name,"status":status,"players":players})
        })
        .collect();
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(servers)))
}

#[derive(Deserialize)]
pub struct Visibility {
    enabled: bool,
}

pub async fn visibility(
    State(state): State<SharedState>,
    AdminUser(_): AdminUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<bool>, ApiError> {
    let enabled = sqlx::query_scalar("SELECT public_status FROM servers WHERE id=?")
        .bind(id.to_string())
        .fetch_optional(&state.db)
        .await?;
    enabled.map(Json).ok_or_else(missing)
}

pub async fn update(
    State(state): State<SharedState>,
    AdminUser(_): AdminUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(body): ApiJson<Visibility>,
) -> Result<Json<bool>, ApiError> {
    let result = sqlx::query("UPDATE servers SET public_status=? WHERE id=?")
        .bind(body.enabled)
        .bind(id.to_string())
        .execute(&state.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(missing());
    }
    Ok(Json(body.enabled))
}

fn missing() -> ApiError {
    ApiError::not_found("server_not_found", "server not found")
}
