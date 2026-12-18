//! User model and queries.

use serde::Serialize;
use sqlx::SqlitePool;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type, TS)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
#[ts(export)]
pub enum Role {
    Admin,
    Moderator,
    Viewer,
}

/// A user as exposed by the API. Never contains the password hash.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub role: Role,
}

/// A user row including the password hash, for login only.
pub struct UserWithHash {
    pub user: User,
    pub password_hash: String,
}

pub async fn any_exist(db: &SqlitePool) -> sqlx::Result<bool> {
    sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM users) AS "exists!: bool""#)
        .fetch_one(db)
        .await
}

/// Creates the first admin. The `WHERE NOT EXISTS` check and the insert are a
/// single statement, which SQLite runs atomically under its write lock, so
/// concurrent setup requests can never create two admins.
/// Returns `None` if any user already exists.
pub async fn create_first_admin(
    db: &SqlitePool,
    username: &str,
    password_hash: &str,
    now: i64,
) -> sqlx::Result<Option<User>> {
    sqlx::query_as!(
        User,
        r#"INSERT INTO users (username, password_hash, role, created_at, updated_at)
           SELECT ?1, ?2, 'admin', ?3, ?3
           WHERE NOT EXISTS (SELECT 1 FROM users)
           RETURNING id AS "id!", username AS "username!", role AS "role!: Role""#,
        username,
        password_hash,
        now,
    )
    .fetch_optional(db)
    .await
}

pub async fn find_by_username(
    db: &SqlitePool,
    username: &str,
) -> sqlx::Result<Option<UserWithHash>> {
    let row = sqlx::query!(
        r#"SELECT id AS "id!", username, password_hash, role AS "role: Role"
           FROM users WHERE username = ?1"#,
        username,
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| UserWithHash {
        user: User {
            id: r.id,
            username: r.username,
            role: r.role,
        },
        password_hash: r.password_hash,
    }))
}

pub async fn find_by_id(db: &SqlitePool, id: i64) -> sqlx::Result<Option<UserWithHash>> {
    let row = sqlx::query!(
        r#"SELECT id AS "id!", username, password_hash, role AS "role: Role"
           FROM users WHERE id = ?1"#,
        id,
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| UserWithHash {
        user: User {
            id: r.id,
            username: r.username,
            role: r.role,
        },
        password_hash: r.password_hash,
    }))
}
