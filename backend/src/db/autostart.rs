//! Which servers craftd starts again after a restart.

use sqlx::SqlitePool;
use uuid::Uuid;

/// Whether the server is started again after craftd or the host restarted.
pub async fn autostart(db: &SqlitePool, id: Uuid) -> sqlx::Result<bool> {
    let id = id.to_string();
    let value = sqlx::query_scalar!(
        r#"SELECT autostart AS "autostart: bool" FROM servers WHERE id = ?1"#,
        id
    )
    .fetch_optional(db)
    .await?;
    Ok(value.unwrap_or(true))
}

pub async fn set_autostart(
    db: &SqlitePool,
    id: Uuid,
    enabled: bool,
    now: i64,
) -> sqlx::Result<bool> {
    let id = id.to_string();
    let res = sqlx::query!(
        "UPDATE servers SET autostart = ?2, updated_at = ?3 WHERE id = ?1",
        id,
        enabled,
        now
    )
    .execute(db)
    .await?;
    Ok(res.rows_affected() > 0)
}

/// Records whether the server is supposed to be running.
pub async fn set_desired_running(db: &SqlitePool, id: Uuid, running: bool) -> sqlx::Result<()> {
    let id = id.to_string();
    sqlx::query!(
        "UPDATE servers SET desired_running = ?2 WHERE id = ?1",
        id,
        running
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Whether the server is to be started at boot: autostart on and running
/// when craftd last looked.
pub async fn is_due(db: &SqlitePool, id: Uuid) -> sqlx::Result<bool> {
    let id = id.to_string();
    let due = sqlx::query_scalar!(
        r#"SELECT 1 AS "due: i64" FROM servers
           WHERE id = ?1 AND autostart = 1 AND desired_running = 1 AND container_id IS NOT NULL"#,
        id
    )
    .fetch_optional(db)
    .await?;
    Ok(due.is_some())
}
