//! Per-server permissions.
//!
//! # Model
//!
//! - **Admin** (global role): every permission on every server. Admins also
//!   manage users and global settings.
//! - **Moderator**: only servers they own or were granted permissions on in
//!   the `server_permissions` table. Any permission can be granted.
//! - **Viewer**: like a moderator, but capped to [`Permission::View`]:
//!   other granted bits are ignored, so a viewer is always read-only.
//!
//! The owner of a server has all permissions on it (capped by their role).
//! Any granted permission implies [`Permission::View`].
//!
//! # Usage
//!
//! Every endpoint that touches a server must call
//! [`require_server_permission`] before doing anything else:
//!
//! ```ignore
//! async fn start(
//!     State(state): State<SharedState>,
//!     CurrentUser(user): CurrentUser,
//!     ApiPath(server_id): ApiPath<Uuid>,
//! ) -> Result<StatusCode, ApiError> {
//!     require_server_permission(&state.db, &user, server_id, Permission::Control).await?;
//!     // ... only now touch the server ...
//! }
//! ```

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use ts_rs::TS;
use uuid::Uuid;

use crate::{
    db::{
        self,
        users::{Role, User},
    },
    error::ApiError,
};

/// A single permission on a server. The discriminant is its bit in
/// `server_permissions.permissions`; never renumber existing variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
#[allow(dead_code)] // some permissions are used by later features
pub enum Permission {
    /// See the server, its status and logs.
    View = 1 << 0,
    /// Read the live console and send commands.
    Console = 1 << 1,
    /// Start, stop, restart and kill.
    Control = 1 << 2,
    /// Use the file manager.
    Files = 1 << 3,
    /// Manage whitelist, ops and bans.
    Players = 1 << 4,
    /// Create and restore backups.
    Backups = 1 << 5,
    /// Change server settings (`server.properties`, schedules, mods).
    Settings = 1 << 6,
}

/// A set of [`Permission`]s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Permissions(u32);

impl Permissions {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self((1 << 7) - 1);

    /// The permission set containing exactly `perms`, plus [`Permission::View`]
    /// if it is not empty (every permission implies it).
    pub fn from_list(perms: &[Permission]) -> Self {
        let set = perms.iter().fold(Self::NONE, |s, p| s.with(*p));
        if set.is_empty() {
            set
        } else {
            set.with(Permission::View)
        }
    }

    /// The raw bits as stored in `server_permissions.permissions`.
    pub fn bits(self) -> i64 {
        i64::from(self.0)
    }

    /// The contained permissions in a stable order.
    pub fn list(self) -> Vec<Permission> {
        use Permission::*;
        [View, Console, Control, Files, Players, Backups, Settings]
            .into_iter()
            .filter(|p| self.contains(*p))
            .collect()
    }

    /// From the database column; unknown bits are dropped.
    pub fn from_bits(bits: i64) -> Self {
        Self((bits & i64::from(Self::ALL.0)) as u32)
    }

    pub fn contains(self, p: Permission) -> bool {
        self.0 & p as u32 != 0
    }

    pub fn with(self, p: Permission) -> Self {
        Self(self.0 | p as u32)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// The permissions a user effectively has on a server.
pub fn effective(role: Role, is_owner: bool, granted: Permissions) -> Permissions {
    let cap = match role {
        Role::Admin => return Permissions::ALL,
        Role::Moderator => Permissions::ALL,
        Role::Viewer => Permissions::NONE.with(Permission::View),
    };
    let mut perms = if is_owner { Permissions::ALL } else { granted };
    if !perms.is_empty() {
        perms = perms.with(Permission::View);
    }
    Permissions(perms.0 & cap.0)
}

pub fn effective_with_cap(
    role: Role,
    is_owner: bool,
    granted: Permissions,
    cap: Option<i64>,
) -> Permissions {
    if let Some(cap) = cap {
        let eligible = effective(Role::Moderator, is_owner, granted);
        Permissions(eligible.0 & Permissions::from_bits(cap).0)
    } else {
        effective(role, is_owner, granted)
    }
}

fn server_not_found() -> ApiError {
    ApiError::not_found("server_not_found", "server not found")
}

/// Checks that `user` has `permission` on the server and returns all of the
/// user's effective permissions on it.
///
/// Servers the user cannot see at all are reported as `404 server_not_found`,
/// exactly like servers that do not exist, so their existence is not leaked.
/// A visible server without the requested permission yields `403 forbidden`.
/// Admins pass for every existing server.
pub async fn require_server_permission(
    db: &SqlitePool,
    user: &User,
    server_id: Uuid,
    permission: Permission,
) -> Result<Permissions, ApiError> {
    let access = db::servers::access(db, server_id, user.id)
        .await?
        .ok_or_else(server_not_found)?;
    let is_owner = access.owner_user_id == Some(user.id);
    let perms = effective_with_cap(
        user.role,
        is_owner,
        Permissions::from_bits(access.granted.unwrap_or(0)),
        db::users::role_cap(db, user.id).await?,
    );
    if perms.contains(permission) {
        Ok(perms)
    } else if perms.contains(Permission::View) {
        Err(ApiError::forbidden())
    } else {
        Err(server_not_found())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Permission::*;

    const EVERY: [Permission; 7] = [View, Console, Control, Files, Players, Backups, Settings];

    fn set(perms: &[Permission]) -> Permissions {
        perms.iter().fold(Permissions::NONE, |s, p| s.with(*p))
    }

    #[test]
    fn all_contains_every_permission() {
        for p in EVERY {
            assert!(Permissions::ALL.contains(p));
            assert!(!Permissions::NONE.contains(p));
        }
        assert_eq!(Permissions::from_bits(i64::MAX), Permissions::ALL);
        assert_eq!(Permissions::from_bits(1 << 20), Permissions::NONE);
    }

    #[test]
    fn lists_and_bits_roundtrip() {
        assert!(Permissions::from_list(&[]).is_empty());
        // Any permission implies View.
        let p = Permissions::from_list(&[Control, Console, Control]);
        assert_eq!(p.list(), [View, Console, Control]);
        assert_eq!(Permissions::from_bits(p.bits()), p);
        assert_eq!(Permissions::ALL.list().len(), EVERY.len());
        assert_eq!(
            serde_json::to_string(&Permissions::ALL.list()).expect("json"),
            r#"["view","console","control","files","players","backups","settings"]"#
        );
    }

    #[test]
    fn effective_permission_matrix() {
        let console = set(&[Console]);
        let cases = [
            // role, owner, granted, expected
            (Role::Admin, false, Permissions::NONE, Permissions::ALL),
            (Role::Admin, true, Permissions::NONE, Permissions::ALL),
            (Role::Moderator, false, Permissions::NONE, Permissions::NONE),
            (Role::Moderator, true, Permissions::NONE, Permissions::ALL),
            (Role::Moderator, false, console, set(&[View, Console])),
            (Role::Moderator, false, set(&[View]), set(&[View])),
            (Role::Moderator, false, Permissions::ALL, Permissions::ALL),
            (Role::Viewer, false, Permissions::NONE, Permissions::NONE),
            (Role::Viewer, true, Permissions::NONE, set(&[View])),
            (Role::Viewer, false, console, set(&[View])),
            (Role::Viewer, false, Permissions::ALL, set(&[View])),
        ];
        for (role, owner, granted, expected) in cases {
            assert_eq!(
                effective(role, owner, granted),
                expected,
                "{role:?} owner={owner} granted={granted:?}"
            );
        }
    }

    #[tokio::test]
    async fn require_server_permission_checks_database() {
        use axum::http::StatusCode;
        use axum::response::IntoResponse;

        let db = db::connect_memory().await.expect("db");
        let now = db::now();
        let mut conn = db.acquire().await.expect("conn");
        let mut users = Vec::new();
        for (name, role) in [
            ("admin", Role::Admin),
            ("owner", Role::Moderator),
            ("moderator", Role::Moderator),
            ("viewer", Role::Viewer),
            ("stranger", Role::Moderator),
        ] {
            let u = db::users::create(&mut conn, name, "x", role, now)
                .await
                .expect("create");
            users.push(u.to_user());
        }
        drop(conn);
        let [admin, owner, moderator, viewer, stranger] = users.try_into().expect("5 users");

        let server = Uuid::from_u128(1);
        sqlx::query(
            "INSERT INTO servers (id, name, owner_user_id, server_type, version, port, memory_mb,
                                  eula_accepted_at, rcon_password, created_at, updated_at)
             VALUES (?1, 's', ?2, 'VANILLA', 'LATEST', 25565, 2048, 0, 'x', 0, 0)",
        )
        .bind(server.to_string())
        .bind(owner.id)
        .execute(&db)
        .await
        .expect("server");
        for (u, perms) in [
            (&moderator, Console as i64),
            (&viewer, Permissions::ALL.0 as i64),
        ] {
            sqlx::query("INSERT INTO server_permissions (user_id, server_id, permissions) VALUES (?1, ?2, ?3)")
                .bind(u.id)
                .bind(server.to_string())
                .bind(perms)
                .execute(&db)
                .await
                .expect("grant");
        }

        let status = |r: Result<Permissions, ApiError>| match r {
            Ok(_) => StatusCode::OK,
            Err(e) => e.into_response().status(),
        };
        let missing = Uuid::from_u128(2);
        let cases = [
            (&admin, server, Settings, StatusCode::OK),
            (&admin, missing, View, StatusCode::NOT_FOUND),
            (&owner, server, Settings, StatusCode::OK),
            (&moderator, server, Console, StatusCode::OK),
            (&moderator, server, View, StatusCode::OK),
            (&moderator, server, Files, StatusCode::FORBIDDEN),
            (&viewer, server, View, StatusCode::OK),
            (&viewer, server, Console, StatusCode::FORBIDDEN),
            // No access at all looks exactly like a missing server.
            (&stranger, server, View, StatusCode::NOT_FOUND),
            (&stranger, missing, View, StatusCode::NOT_FOUND),
        ];
        for (user, id, perm, expected) in cases {
            let got = status(require_server_permission(&db, user, id, perm).await);
            assert_eq!(got, expected, "{} {perm:?} on {id}", user.username);
        }

        // Grants disappear with the user (ON DELETE CASCADE).
        let mut conn = db.acquire().await.expect("conn");
        db::users::delete(&mut conn, moderator.id)
            .await
            .expect("delete");
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM server_permissions")
            .fetch_one(&mut *conn)
            .await
            .expect("count");
        assert_eq!(left, 1);
    }
}
