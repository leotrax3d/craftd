//! Audit log: who did what, when, from where.
//!
//! Entries are written for authentication, user-management and server actions.
//! They must never contain secrets (passwords, hashes, tokens).

use std::net::IpAddr;

use serde::Serialize;
use sqlx::{SqliteExecutor, SqlitePool};
use ts_rs::TS;

use super::users::User;

/// Entries older than this are deleted by the hourly cleanup.
pub const RETENTION_DAYS: i64 = 365;

/// Stable action codes (translated in the UI under `audit.actions.*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Setup,
    Login,
    LoginFailed,
    Logout,
    UserCreate,
    UserRoleChange,
    CustomRoleCreate,
    CustomRoleUpdate,
    CustomRoleDelete,
    UserPasswordReset,
    UserDelete,
    TotpEnable,
    TotpDisable,
    TotpReset,
    BackupCodesRegenerate,
    BackupCodeUsed,
    ServerCreate,
    ServerStart,
    ServerStop,
    ServerRestart,
    ServerKill,
    ServerConsoleCommand,
    ServerDelete,
    ServerPlayerAdd,
    ServerPlayerRemove,
    ServerPlayerKick,
    ServerDiscipline,
    ServerInventory,
    ServerChunky,
    ServerResources,
    ServerPropertiesUpdate,
    ServerPermissionSet,
    ServerPermissionRevoke,
    ServerFileWrite,
    ServerFileUpload,
    ServerFileRename,
    ServerFileDelete,
    ServerFileMkdir,
    ServerFileUnzip,
    ServerBackupCreate,
    ServerBackupDelete,
    ServerBackupDownload,
    ServerBackupRestore,
    ServerBackupFailed,
    ServerScheduleCreate,
    ServerScheduleUpdate,
    ServerScheduleDelete,
    /// A schedule ran (written by the scheduler, without an actor).
    ServerScheduleRun,
    ServerCrashPolicy,
    /// craftd restarted a crashed server (no actor).
    ServerCrashRestart,
    /// craftd gave up restarting a crashed server (no actor).
    ServerCrashed,
    /// craftd started a server that was running before a restart (no actor).
    ServerAutostart,
    /// The "start automatically" setting was changed.
    ServerAutostartSet,
    BackupSettingsUpdate,
    ServerModInstall,
    ServerModUpdate,
    ServerModAutomatic,
    ServerModRemove,
    ServerIconUpdate,
    ServerIconRemove,
    /// An admin asked the host to update the panel.
    PanelUpdateRequest,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Setup => "auth.setup",
            Self::Login => "auth.login",
            Self::LoginFailed => "auth.login_failed",
            Self::Logout => "auth.logout",
            Self::UserCreate => "user.create",
            Self::CustomRoleCreate => "role.create",
            Self::CustomRoleUpdate => "role.update",
            Self::CustomRoleDelete => "role.delete",
            Self::UserRoleChange => "user.role_change",
            Self::UserPasswordReset => "user.password_reset",
            Self::UserDelete => "user.delete",
            Self::TotpEnable => "user.totp_enable",
            Self::TotpDisable => "user.totp_disable",
            Self::TotpReset => "user.totp_reset",
            Self::BackupCodesRegenerate => "user.backup_codes_regenerate",
            Self::BackupCodeUsed => "auth.backup_code_used",
            Self::ServerCreate => "server.create",
            Self::ServerStart => "server.start",
            Self::ServerStop => "server.stop",
            Self::ServerRestart => "server.restart",
            Self::ServerKill => "server.kill",
            Self::ServerConsoleCommand => "server.console_command",
            Self::ServerDelete => "server.delete",
            Self::ServerPlayerAdd => "server.player_add",
            Self::ServerPlayerRemove => "server.player_remove",
            Self::ServerChunky => "server.chunky",
            Self::ServerInventory => "server.inventory",
            Self::ServerResources => "server.resources",
            Self::ServerDiscipline => "server.discipline",
            Self::ServerPlayerKick => "server.player_kick",
            Self::ServerPropertiesUpdate => "server.properties_update",
            Self::ServerPermissionSet => "server.permission_set",
            Self::ServerPermissionRevoke => "server.permission_revoke",
            Self::ServerFileWrite => "server.file_write",
            Self::ServerFileUpload => "server.file_upload",
            Self::ServerFileRename => "server.file_rename",
            Self::ServerFileDelete => "server.file_delete",
            Self::ServerFileMkdir => "server.file_mkdir",
            Self::ServerFileUnzip => "server.file_unzip",
            Self::ServerBackupCreate => "server.backup_create",
            Self::ServerBackupDelete => "server.backup_delete",
            Self::ServerBackupDownload => "server.backup_download",
            Self::ServerBackupRestore => "server.backup_restore",
            Self::ServerBackupFailed => "server.backup_failed",
            Self::ServerScheduleCreate => "server.schedule_create",
            Self::ServerScheduleUpdate => "server.schedule_update",
            Self::ServerScheduleDelete => "server.schedule_delete",
            Self::ServerScheduleRun => "server.schedule_run",
            Self::ServerCrashPolicy => "server.crash_policy",
            Self::ServerCrashRestart => "server.crash_restart",
            Self::ServerCrashed => "server.crashed",
            Self::ServerAutostart => "server.autostart",
            Self::ServerAutostartSet => "server.autostart_set",
            Self::BackupSettingsUpdate => "backup.settings_update",
            Self::ServerModInstall => "server.mod_install",
            Self::ServerModUpdate => "server.mod_update",
            Self::ServerModAutomatic => "server.mod_automatic",
            Self::ServerModRemove => "server.mod_remove",
            Self::ServerIconUpdate => "server.icon_update",
            Self::ServerIconRemove => "server.icon_remove",
            Self::PanelUpdateRequest => "panel.update_request",
        }
    }
}

/// A new audit log entry.
pub struct NewEntry<'a> {
    pub action: Action,
    pub actor: Option<&'a User>,
    /// Target of the action (type, id, name), if any.
    pub target: Option<(&'static str, String, &'a str)>,
    /// Short non-secret detail, e.g. `viewer -> admin`.
    pub details: Option<String>,
    pub ip: Option<IpAddr>,
}

impl<'a> NewEntry<'a> {
    pub fn new(action: Action, ip: Option<IpAddr>) -> Self {
        Self {
            action,
            actor: None,
            target: None,
            details: None,
            ip,
        }
    }

    pub fn actor(mut self, actor: &'a User) -> Self {
        self.actor = Some(actor);
        self
    }

    pub fn target_user(mut self, id: i64, username: &'a str) -> Self {
        self.target = Some(("user", id.to_string(), username));
        self
    }

    pub fn target_server(mut self, id: uuid::Uuid, name: &'a str) -> Self {
        self.target = Some(("server", id.to_string(), name));
        self
    }

    pub fn details(mut self, details: impl Into<String>) -> Self {
        self.details = Some(details.into());
        self
    }
}

/// An audit log entry as exposed by the API.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AuditEntry {
    pub id: i64,
    /// Unix seconds.
    pub created_at: i64,
    pub actor_user_id: Option<i64>,
    pub actor_username: Option<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub target_name: Option<String>,
    pub details: Option<String>,
    pub ip: Option<String>,
}

/// Writes an entry. Accepts a pool or a transaction, so user changes and
/// their audit entry can be committed atomically.
pub async fn record(
    db: impl SqliteExecutor<'_>,
    entry: NewEntry<'_>,
    now: i64,
) -> sqlx::Result<()> {
    let action = entry.action.as_str();
    let actor_id = entry.actor.map(|u| u.id);
    let actor_name = entry.actor.map(|u| u.username.as_str());
    let (target_type, target_id, target_name) = match entry.target {
        Some((kind, id, name)) => (Some(kind), Some(id), Some(name)),
        None => (None, None, None),
    };
    let ip = entry.ip.map(|ip| ip.to_canonical().to_string());
    sqlx::query!(
        r#"INSERT INTO audit_log (created_at, actor_user_id, actor_username, action,
                                  target_type, target_id, target_name, details, ip)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"#,
        now,
        actor_id,
        actor_name,
        action,
        target_type,
        target_id,
        target_name,
        entry.details,
        ip,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// One page of entries, newest first, plus the total number of entries.
pub async fn page(
    db: &SqlitePool,
    limit: i64,
    offset: i64,
) -> sqlx::Result<(Vec<AuditEntry>, i64)> {
    let entries = sqlx::query_as!(
        AuditEntry,
        r#"SELECT id AS "id!", created_at, actor_user_id, actor_username, action,
                  target_type, target_id, target_name, details, ip
           FROM audit_log ORDER BY id DESC LIMIT ?1 OFFSET ?2"#,
        limit,
        offset,
    )
    .fetch_all(db)
    .await?;
    let total = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "count!: i64" FROM audit_log"#)
        .fetch_one(db)
        .await?;
    Ok((entries, total))
}

/// Deletes entries older than [`RETENTION_DAYS`].
pub async fn delete_expired(db: &SqlitePool, now: i64) -> sqlx::Result<u64> {
    let cutoff = now - RETENTION_DAYS * 86_400;
    let res = sqlx::query!("DELETE FROM audit_log WHERE created_at < ?1", cutoff)
        .execute(db)
        .await?;
    Ok(res.rows_affected())
}
