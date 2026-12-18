//! Server queries. The table is a stub until the Docker integration lands.

use sqlx::SqlitePool;
use uuid::Uuid;

/// What the permission check needs to know about a user and a server.
pub struct Access {
    pub owner_user_id: Option<i64>,
    /// Raw `server_permissions.permissions` bits, if any were granted.
    pub granted: Option<i64>,
}

/// `None` if the server does not exist.
#[allow(dead_code)] // used through auth::permissions by the server endpoints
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
