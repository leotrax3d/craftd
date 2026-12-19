//! Backup records. The archives themselves are handled by `crate::backups`.

use serde::{Deserialize, Serialize};
use sqlx::{SqliteExecutor, SqlitePool};
use ts_rs::TS;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, TS)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
#[ts(export)]
pub enum BackupKind {
    Manual,
    Scheduled,
}

impl BackupKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Scheduled => "scheduled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, TS)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
#[ts(export)]
pub enum BackupStatus {
    Running,
    Complete,
    Failed,
}

/// A backup row. `path` is internal and never sent to clients.
#[derive(Debug, Clone)]
pub struct BackupRow {
    pub id: String,
    pub server_id: String,
    pub kind: BackupKind,
    pub schedule_id: Option<i64>,
    pub status: BackupStatus,
    pub path: String,
    pub size_bytes: i64,
    /// Size before compression.
    pub raw_bytes: i64,
    pub error: Option<String>,
    pub created_by: Option<String>,
    pub created_at: i64,
    pub finished_at: Option<i64>,
}

/// A new backup, inserted as `running`.
pub struct NewBackup<'a> {
    pub id: Uuid,
    pub server_id: Uuid,
    pub kind: BackupKind,
    pub schedule_id: Option<i64>,
    pub path: &'a str,
    pub created_by: Option<&'a str>,
    pub now: i64,
}

pub async fn insert(db: impl SqliteExecutor<'_>, b: &NewBackup<'_>) -> sqlx::Result<()> {
    let id = b.id.to_string();
    let server_id = b.server_id.to_string();
    let kind = b.kind.as_str();
    sqlx::query!(
        r#"INSERT INTO backups (id, server_id, kind, status, path, created_by, created_at, schedule_id)
           VALUES (?1, ?2, ?3, 'running', ?4, ?5, ?6, ?7)"#,
        id,
        server_id,
        kind,
        b.path,
        b.created_by,
        b.now,
        b.schedule_id,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn find(db: &SqlitePool, id: Uuid) -> sqlx::Result<Option<BackupRow>> {
    let id = id.to_string();
    sqlx::query_as!(
        BackupRow,
        r#"SELECT id, server_id, kind AS "kind: BackupKind", status AS "status: BackupStatus",
                  path, size_bytes, raw_bytes, error, created_by, created_at, finished_at, schedule_id
           FROM backups WHERE id = ?1"#,
        id,
    )
    .fetch_optional(db)
    .await
}

/// Newest first.
pub async fn list_for_server(db: &SqlitePool, server_id: Uuid) -> sqlx::Result<Vec<BackupRow>> {
    let server_id = server_id.to_string();
    sqlx::query_as!(
        BackupRow,
        r#"SELECT id, server_id, kind AS "kind: BackupKind", status AS "status: BackupStatus",
                  path, size_bytes, raw_bytes, error, created_by, created_at, finished_at, schedule_id
           FROM backups WHERE server_id = ?1
           ORDER BY created_at DESC, id DESC"#,
        server_id,
    )
    .fetch_all(db)
    .await
}

/// Newest first, at most `limit` rows, across all servers. The caller
/// filters by permission.
pub async fn list_all(db: &SqlitePool, limit: i64) -> sqlx::Result<Vec<BackupRow>> {
    sqlx::query_as!(
        BackupRow,
        r#"SELECT id, server_id, kind AS "kind: BackupKind", status AS "status: BackupStatus",
                  path, size_bytes, raw_bytes, error, created_by, created_at, finished_at, schedule_id
           FROM backups ORDER BY created_at DESC, id DESC LIMIT ?1"#,
        limit,
    )
    .fetch_all(db)
    .await
}

pub async fn mark_complete(
    db: impl SqliteExecutor<'_>,
    id: Uuid,
    size_bytes: i64,
    raw_bytes: i64,
    warning: Option<&str>,
    now: i64,
) -> sqlx::Result<()> {
    let id = id.to_string();
    sqlx::query!(
        "UPDATE backups SET status = 'complete', size_bytes = ?2, raw_bytes = ?3, error = ?4,
             finished_at = ?5
         WHERE id = ?1",
        id,
        size_bytes,
        raw_bytes,
        warning,
        now,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn mark_failed(
    db: impl SqliteExecutor<'_>,
    id: Uuid,
    code: &str,
    now: i64,
) -> sqlx::Result<()> {
    let id = id.to_string();
    sqlx::query!(
        "UPDATE backups SET status = 'failed', size_bytes = 0, error = ?2, finished_at = ?3
         WHERE id = ?1",
        id,
        code,
        now,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Returns `false` if the row did not exist.
pub async fn delete(db: impl SqliteExecutor<'_>, id: Uuid) -> sqlx::Result<bool> {
    let id = id.to_string();
    let res = sqlx::query!("DELETE FROM backups WHERE id = ?1", id)
        .execute(db)
        .await?;
    Ok(res.rows_affected() > 0)
}

/// Marks backups left `running` by a crash or restart as failed and returns
/// their archive paths (partial files to clean up).
pub async fn fail_interrupted(db: &SqlitePool, now: i64) -> sqlx::Result<Vec<String>> {
    let mut tx = db.begin().await?;
    let paths = sqlx::query_scalar!("SELECT path FROM backups WHERE status = 'running'")
        .fetch_all(&mut *tx)
        .await?;
    sqlx::query!(
        "UPDATE backups SET status = 'failed', error = 'interrupted', finished_at = ?1
         WHERE status = 'running'",
        now,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(paths)
}

/// Archive paths of all backups of a server.
pub async fn paths_for_server(db: &SqlitePool, server_id: Uuid) -> sqlx::Result<Vec<String>> {
    let server_id = server_id.to_string();
    sqlx::query_scalar!("SELECT path FROM backups WHERE server_id = ?1", server_id)
        .fetch_all(db)
        .await
}

pub async fn exclusions(db: &SqlitePool, server: Uuid) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar("SELECT path FROM server_backup_exclusions WHERE server_id=? ORDER BY path")
        .bind(server.to_string())
        .fetch_all(db)
        .await
}
