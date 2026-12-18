//! Server records. The container itself is managed by `crate::docker`.

use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};
use ts_rs::TS;
use uuid::Uuid;

use super::users::Role;

/// Server software, passed to the itzg image as `TYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, TS)]
#[serde(rename_all = "UPPERCASE")]
#[sqlx(type_name = "TEXT", rename_all = "UPPERCASE")]
#[ts(export)]
pub enum ServerType {
    Vanilla,
    Paper,
    Fabric,
    Forge,
    Neoforge,
}

impl ServerType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vanilla => "VANILLA",
            Self::Paper => "PAPER",
            Self::Fabric => "FABRIC",
            Self::Forge => "FORGE",
            Self::Neoforge => "NEOFORGE",
        }
    }
}

/// A server row without its secrets.
#[derive(Debug, Clone)]
pub struct ServerRecord {
    pub id: String,
    pub name: String,
    pub owner_user_id: Option<i64>,
    pub server_type: ServerType,
    pub version: String,
    pub port: i64,
    pub memory_mb: i64,
    pub autopause: bool,
    pub container_id: Option<String>,
    pub created_at: i64,
    /// Restart the server when it crashes.
    pub crash_restart: bool,
    /// Restarts allowed within `crash_window_min` minutes before craftd
    /// gives up and marks the server as crashed.
    pub crash_max_attempts: i64,
    pub crash_window_min: i64,
    /// Set when craftd gave up restarting a crashed server (unix seconds);
    /// cleared when the server is started again.
    pub crashed_at: Option<i64>,
    /// Last relevant log lines of the crash that made craftd give up.
    pub crash_reason: Option<String>,
}

/// A server row plus the permissions granted to one user.
pub struct ServerWithGrant {
    pub server: ServerRecord,
    pub granted: Option<i64>,
}

/// A new server. No `Debug`: contains the RCON password.
pub struct NewServer<'a> {
    pub id: Uuid,
    pub name: &'a str,
    pub owner_user_id: i64,
    pub server_type: ServerType,
    pub version: &'a str,
    pub port: u16,
    pub memory_mb: u32,
    pub autopause: bool,
    pub rcon_password: &'a str,
    pub now: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum InsertError {
    #[error("port already used by another server")]
    PortTaken,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// What the permission check needs to know about a user and a server.
pub struct Access {
    pub owner_user_id: Option<i64>,
    /// Raw `server_permissions.permissions` bits, if any were granted.
    pub granted: Option<i64>,
}

/// `None` if the server does not exist.
pub async fn access(
    db: &SqlitePool,
    server_id: Uuid,
    user_id: i64,
) -> sqlx::Result<Option<Access>> {
    let server_id = server_id.to_string();
    sqlx::query_as!(
        Access,
        r#"SELECT s.owner_user_id, p.permissions AS granted
           FROM servers s
           LEFT JOIN server_permissions p ON p.server_id = s.id AND p.user_id = ?2
           WHERE s.id = ?1"#,
        server_id,
        user_id,
    )
    .fetch_optional(db)
    .await
}

/// Inserts a server. The EULA counts as accepted now: servers are only
/// created after the user accepted it.
pub async fn insert(conn: &mut SqliteConnection, s: &NewServer<'_>) -> Result<(), InsertError> {
    let id = s.id.to_string();
    let server_type = s.server_type.as_str();
    let port = i64::from(s.port);
    let memory_mb = i64::from(s.memory_mb);
    let res = sqlx::query!(
        r#"INSERT INTO servers (id, name, owner_user_id, server_type, version, port, memory_mb,
                                autopause, eula_accepted_at, rcon_password, created_at, updated_at)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?9, ?9)"#,
        id,
        s.name,
        s.owner_user_id,
        server_type,
        s.version,
        port,
        memory_mb,
        s.autopause,
        s.now,
        s.rcon_password,
    )
    .execute(conn)
    .await;
    match res {
        Ok(_) => Ok(()),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(InsertError::PortTaken),
        Err(e) => Err(e.into()),
    }
}

/// Returns `false` if the server no longer exists (deleted while its
/// container was being created).
pub async fn set_container_id(
    db: &SqlitePool,
    id: Uuid,
    container_id: &str,
    now: i64,
) -> sqlx::Result<bool> {
    let id = id.to_string();
    let res = sqlx::query!(
        "UPDATE servers SET container_id = ?2, updated_at = ?3 WHERE id = ?1",
        id,
        container_id,
        now,
    )
    .execute(db)
    .await?;
    Ok(res.rows_affected() > 0)
}

/// A permission grant of one user on one server.
pub struct Grant {
    pub user_id: i64,
    pub username: String,
    pub role: Role,
    /// Raw permission bits.
    pub permissions: i64,
}

/// All grants on a server, ordered by username.
pub async fn list_grants(db: &SqlitePool, server_id: Uuid) -> sqlx::Result<Vec<Grant>> {
    let server_id = server_id.to_string();
    sqlx::query_as!(
        Grant,
        r#"SELECT p.user_id, u.username, u.role AS "role: Role", p.permissions
           FROM server_permissions p
           JOIN users u ON u.id = p.user_id
           WHERE p.server_id = ?1
           ORDER BY u.username COLLATE NOCASE, u.id"#,
        server_id,
    )
    .fetch_all(db)
    .await
}

/// Creates or replaces the grant of `user_id` on the server.
pub async fn set_grant(
    db: impl SqliteExecutor<'_>,
    server_id: Uuid,
    user_id: i64,
    permissions: i64,
) -> sqlx::Result<()> {
    let server_id = server_id.to_string();
    sqlx::query!(
        r#"INSERT INTO server_permissions (user_id, server_id, permissions)
           VALUES (?1, ?2, ?3)
           ON CONFLICT (user_id, server_id) DO UPDATE SET permissions = excluded.permissions"#,
        user_id,
        server_id,
        permissions,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Returns `false` if the user had no grant.
pub async fn delete_grant(
    db: impl SqliteExecutor<'_>,
    server_id: Uuid,
    user_id: i64,
) -> sqlx::Result<bool> {
    let server_id = server_id.to_string();
    let res = sqlx::query!(
        "DELETE FROM server_permissions WHERE server_id = ?1 AND user_id = ?2",
        server_id,
        user_id,
    )
    .execute(db)
    .await?;
    Ok(res.rows_affected() > 0)
}

pub async fn find(db: &SqlitePool, id: Uuid) -> sqlx::Result<Option<ServerRecord>> {
    let id = id.to_string();
    sqlx::query_as!(
        ServerRecord,
        r#"SELECT id, name, owner_user_id, server_type AS "server_type: ServerType", version,
                  port, memory_mb, autopause AS "autopause: bool", container_id, created_at,
                  crash_restart AS "crash_restart: bool", crash_max_attempts, crash_window_min,
                  crashed_at, crash_reason
           FROM servers WHERE id = ?1"#,
        id,
    )
    .fetch_optional(db)
    .await
}

/// Every server that has a container, for the crash watcher.
pub async fn list_with_container(db: &SqlitePool) -> sqlx::Result<Vec<ServerRecord>> {
    sqlx::query_as!(
        ServerRecord,
        r#"SELECT id, name, owner_user_id, server_type AS "server_type: ServerType", version,
                  port, memory_mb, autopause AS "autopause: bool", container_id, created_at,
                  crash_restart AS "crash_restart: bool", crash_max_attempts, crash_window_min,
                  crashed_at, crash_reason
           FROM servers WHERE container_id IS NOT NULL"#,
    )
    .fetch_all(db)
    .await
}

/// Changes how crashes are handled.
pub async fn set_crash_policy(
    db: &SqlitePool,
    id: Uuid,
    restart: bool,
    max_attempts: i64,
    window_min: i64,
    now: i64,
) -> sqlx::Result<bool> {
    let id = id.to_string();
    let res = sqlx::query!(
        r#"UPDATE servers SET crash_restart = ?2, crash_max_attempts = ?3, crash_window_min = ?4,
                  updated_at = ?5
           WHERE id = ?1"#,
        id,
        restart,
        max_attempts,
        window_min,
        now,
    )
    .execute(db)
    .await?;
    Ok(res.rows_affected() > 0)
}

/// Marks the server as crashed (`Some`) or clears the mark and the reason
/// (`None`).
pub async fn set_crashed(db: &SqlitePool, id: Uuid, at: Option<i64>) -> sqlx::Result<()> {
    let id = id.to_string();
    sqlx::query!(
        "UPDATE servers SET crashed_at = ?2, crash_reason = CASE WHEN ?2 IS NULL THEN NULL ELSE crash_reason END
         WHERE id = ?1",
        id,
        at
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Stores why the server crashed (see [`set_crashed`]).
pub async fn set_crash_reason(db: &SqlitePool, id: Uuid, reason: Option<&str>) -> sqlx::Result<()> {
    let id = id.to_string();
    sqlx::query!(
        "UPDATE servers SET crash_reason = ?2 WHERE id = ?1",
        id,
        reason
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The server's RCON password. Secret: only for the RCON client, never log
/// it or send it to a client.
pub async fn rcon_password(db: &SqlitePool, id: Uuid) -> sqlx::Result<Option<String>> {
    let id = id.to_string();
    sqlx::query_scalar!("SELECT rcon_password FROM servers WHERE id = ?1", id)
        .fetch_optional(db)
        .await
}

/// Servers `user_id` might see: all servers if `all`, otherwise the ones
/// they own or have a grant on. The caller decides visibility with
/// `auth::permissions::effective`.
pub async fn list_candidates(
    db: &SqlitePool,
    user_id: i64,
    all: bool,
) -> sqlx::Result<Vec<ServerWithGrant>> {
    let rows = sqlx::query!(
        r#"SELECT s.id, s.name, s.owner_user_id, s.server_type AS "server_type: ServerType",
                  s.version, s.port, s.memory_mb, s.autopause AS "autopause: bool",
                  s.container_id, s.created_at, s.crash_restart AS "crash_restart: bool",
                  s.crash_max_attempts, s.crash_window_min, s.crashed_at, s.crash_reason,
                  p.permissions AS granted
           FROM servers s
           LEFT JOIN server_permissions p ON p.server_id = s.id AND p.user_id = ?1
           WHERE ?2 OR s.owner_user_id = ?1 OR p.permissions IS NOT NULL
           ORDER BY s.name COLLATE NOCASE, s.id"#,
        user_id,
        all,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| ServerWithGrant {
            server: ServerRecord {
                id: r.id,
                name: r.name,
                owner_user_id: r.owner_user_id,
                server_type: r.server_type,
                version: r.version,
                port: r.port,
                memory_mb: r.memory_mb,
                autopause: r.autopause,
                container_id: r.container_id,
                created_at: r.created_at,
                crash_restart: r.crash_restart,
                crash_max_attempts: r.crash_max_attempts,
                crash_window_min: r.crash_window_min,
                crashed_at: r.crashed_at,
                crash_reason: r.crash_reason,
            },
            granted: r.granted,
        })
        .collect())
}

/// Deletes the server; its grants go with it (ON DELETE CASCADE).
pub async fn delete(conn: &mut SqliteConnection, id: Uuid) -> sqlx::Result<bool> {
    let id = id.to_string();
    let res = sqlx::query!("DELETE FROM servers WHERE id = ?1", id)
        .execute(conn)
        .await?;
    Ok(res.rows_affected() > 0)
}
