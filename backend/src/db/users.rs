//! User model and queries.

use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};
use ts_rs::TS;

/// Global role. Admins can do everything; what moderators and viewers may do
/// on a server is decided by `auth::permissions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, TS)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
#[ts(export)]
pub enum Role {
    Admin,
    Moderator,
    Viewer,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Moderator => "moderator",
            Self::Viewer => "viewer",
        }
    }
}

/// A user as exposed by the API. Never contains the password hash.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub role: Role,
}

/// A user as listed in user management.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct UserSummary {
    pub id: i64,
    pub username: String,
    pub role: Role,
    /// Unix seconds.
    pub created_at: i64,
    /// Whether two-factor authentication is enabled.
    pub totp_enabled: bool,
    pub custom_role_id: Option<i64>,
}

impl UserSummary {
    pub fn to_user(&self) -> User {
        User {
            id: self.id,
            username: self.username.clone(),
            role: self.role,
        }
    }
}

/// Why a guarded user change was refused.
#[derive(Debug, thiserror::Error)]
pub enum ChangeError {
    #[error("user not found")]
    NotFound,
    #[error("the last admin cannot be removed or demoted")]
    LastAdmin,
    #[error("username already taken")]
    UsernameTaken,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// A user row including the password hash, for login only.
pub struct UserWithHash {
    pub user: User,
    pub password_hash: String,
}

pub async fn role_cap(db: &SqlitePool, user_id: i64) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "SELECT r.permissions FROM users u JOIN custom_roles r ON r.id = u.custom_role_id WHERE u.id = ?",
    ).bind(user_id).fetch_optional(db).await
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

pub async fn find_by_id(
    db: impl SqliteExecutor<'_>,
    id: i64,
) -> sqlx::Result<Option<UserWithHash>> {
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

pub async fn find_public_by_username(
    db: &SqlitePool,
    username: &str,
) -> sqlx::Result<Option<User>> {
    sqlx::query_as!(
        User,
        r#"SELECT id AS "id!", username, role AS "role: Role" FROM users WHERE username = ?1"#,
        username,
    )
    .fetch_optional(db)
    .await
}

pub async fn list(db: &SqlitePool) -> sqlx::Result<Vec<UserSummary>> {
    sqlx::query_as!(
        UserSummary,
        r#"SELECT id AS "id!", username, role AS "role: Role", created_at, custom_role_id,
                  EXISTS (SELECT 1 FROM user_totp t WHERE t.user_id = users.id AND t.enabled_at IS NOT NULL) AS "totp_enabled!: bool"
           FROM users ORDER BY username"#,
    )
    .fetch_all(db)
    .await
}

pub async fn create(
    conn: &mut SqliteConnection,
    username: &str,
    password_hash: &str,
    role: Role,
    now: i64,
) -> Result<UserSummary, ChangeError> {
    let role = role.as_str();
    sqlx::query_as!(
        UserSummary,
        r#"INSERT INTO users (username, password_hash, role, created_at, updated_at)
           VALUES (?1, ?2, ?3, ?4, ?4)
           RETURNING id AS "id!", username AS "username!", role AS "role!: Role",
                     created_at AS "created_at!", custom_role_id,
                     EXISTS (SELECT 1 FROM user_totp t WHERE t.user_id = users.id AND t.enabled_at IS NOT NULL) AS "totp_enabled!: bool""#,
        username,
        password_hash,
        role,
        now,
    )
    .fetch_one(conn)
    .await
    .map_err(|e| match e.as_database_error() {
        Some(d) if d.is_unique_violation() => ChangeError::UsernameTaken,
        _ => ChangeError::Db(e),
    })
}

/// Distinguishes "no such user" from "refused by the last-admin guard"
/// after a guarded statement changed no row.
async fn refusal(conn: &mut SqliteConnection, id: i64) -> ChangeError {
    match sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM users WHERE id = ?1) AS "e!: bool""#,
        id
    )
    .fetch_one(conn)
    .await
    {
        Ok(true) => ChangeError::LastAdmin,
        Ok(false) => ChangeError::NotFound,
        Err(e) => ChangeError::Db(e),
    }
}

/// Changes a user's role. Demoting the last admin is refused; the check and
/// the update are one statement, so concurrent demotions cannot remove all
/// admins.
pub async fn set_role(
    conn: &mut SqliteConnection,
    id: i64,
    role: Role,
    now: i64,
) -> Result<UserSummary, ChangeError> {
    let role = role.as_str();
    let updated = sqlx::query_as!(
        UserSummary,
        r#"UPDATE users SET role = ?2, updated_at = ?3, custom_role_id = NULL
           WHERE id = ?1
             AND (?2 = 'admin' OR role != 'admin'
                  OR (SELECT COUNT(*) FROM users WHERE role = 'admin') > 1)
           RETURNING id AS "id!", username AS "username!", role AS "role!: Role",
                     created_at AS "created_at!", custom_role_id,
                     EXISTS (SELECT 1 FROM user_totp t WHERE t.user_id = users.id AND t.enabled_at IS NOT NULL) AS "totp_enabled!: bool""#,
        id,
        role,
        now,
    )
    .fetch_optional(&mut *conn)
    .await?;
    match updated {
        Some(u) => Ok(u),
        None => Err(refusal(conn, id).await),
    }
}

/// Deletes a user. Deleting the last admin is refused (atomically, as in
/// [`set_role`]). Their sessions stop working because the user no longer
/// resolves; per-server permissions are removed by `ON DELETE CASCADE`.
pub async fn delete(conn: &mut SqliteConnection, id: i64) -> Result<UserSummary, ChangeError> {
    let deleted = sqlx::query_as!(
        UserSummary,
        r#"DELETE FROM users
           WHERE id = ?1
             AND (role != 'admin' OR (SELECT COUNT(*) FROM users WHERE role = 'admin') > 1)
           RETURNING id AS "id!", username AS "username!", role AS "role!: Role",
                     created_at AS "created_at!", custom_role_id,
                     EXISTS (SELECT 1 FROM user_totp t WHERE t.user_id = users.id AND t.enabled_at IS NOT NULL) AS "totp_enabled!: bool""#,
        id,
    )
    .fetch_optional(&mut *conn)
    .await?;
    match deleted {
        Some(u) => Ok(u),
        None => Err(refusal(conn, id).await),
    }
}

/// Replaces a user's password hash. Existing sessions of the user become
/// invalid, because each session stores a hash of the password hash (see
/// `auth::backend::SessionUser`).
pub async fn set_password(
    conn: &mut SqliteConnection,
    id: i64,
    password_hash: &str,
    now: i64,
) -> Result<UserSummary, ChangeError> {
    sqlx::query_as!(
        UserSummary,
        r#"UPDATE users SET password_hash = ?2, updated_at = ?3 WHERE id = ?1
           RETURNING id AS "id!", username AS "username!", role AS "role!: Role",
                     created_at AS "created_at!", custom_role_id,
                     EXISTS (SELECT 1 FROM user_totp t WHERE t.user_id = users.id AND t.enabled_at IS NOT NULL) AS "totp_enabled!: bool""#,
        id,
        password_hash,
        now,
    )
    .fetch_optional(conn)
    .await?
    .ok_or(ChangeError::NotFound)
}
