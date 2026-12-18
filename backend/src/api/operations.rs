use super::ApiPath;
use crate::{
    auth::{
        extract::{AdminUser, CurrentUser},
        store::hashed,
    },
    db,
    error::ApiError,
    state::SharedState,
};
use axum::{extract::State, http::StatusCode, Json};
use serde_json::{json, Value};
use tower_sessions::Session;

pub async fn sessions(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    session: Session,
) -> Result<Json<Value>, ApiError> {
    let current = hashed(&session.id().ok_or_else(ApiError::unauthorized)?).to_string();
    let rows=sqlx::query_as::<_,(i64,i64,i64,bool)>("SELECT handle,seen,expires,session_key=? FROM session_index WHERE user_id=? AND expires>? ORDER BY seen DESC")
        .bind(current).bind(user.id).bind(db::now()).fetch_all(&state.db).await?;
    Ok(Json(Value::Array(rows.into_iter().map(|(id,seen,expires,current)|json!({ "id":id,"seen":seen,"expires":expires,"current":current })).collect())))
}

pub async fn revoke(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(handle): ApiPath<i64>,
) -> Result<StatusCode, ApiError> {
    let result=sqlx::query("DELETE FROM sessions WHERE id=(SELECT session_key FROM session_index WHERE handle=? AND user_id=?)")
        .bind(handle).bind(user.id).execute(&state.db).await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::not_found("missing_session", "session not found"));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn alerts(
    State(state): State<SharedState>,
    AdminUser(_): AdminUser,
) -> Result<Json<Value>, ApiError> {
    let rows=sqlx::query_as::<_,(i64,i64,String,Option<String>)>("SELECT id,created_at,action,target_name FROM audit_log WHERE created_at>=? AND action IN ('server.crashed','server.crash_restart','server.backup_failed') ORDER BY id DESC LIMIT 20")
        .bind(db::now()-86400).fetch_all(&state.db).await?;
    let events: Vec<_> = rows
        .into_iter()
        .map(|(id, at, action, name)| json!({"id":id,"at":at,"action":action,"name":name}))
        .collect();
    let path = state.paths.data_dir.clone();
    let disk = tokio::task::spawn_blocking(move || rustix::fs::statvfs(path))
        .await
        .map_err(anyhow::Error::from)?
        .map_err(anyhow::Error::from)?;
    let free = disk.f_bavail.saturating_mul(disk.f_frsize);
    let used = 100 - disk.f_bavail.saturating_mul(100) / disk.f_blocks.max(1);
    Ok(Json(json!({"events":events,"used":used,"free":free})))
}
