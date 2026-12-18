//! Instance-wide settings (key/value), edited by admins in the UI.

use sqlx::SqlitePool;

/// Absolute path of the backup target directory.
pub const BACKUP_DIR: &str = "backup_dir";

pub async fn get(db: &SqlitePool, key: &str) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar!("SELECT value FROM settings WHERE key = ?1", key)
        .fetch_optional(db)
        .await
}

/// Sets the value, or removes the setting for `None`.
pub async fn set(db: &SqlitePool, key: &str, value: Option<&str>) -> sqlx::Result<()> {
    match value {
        Some(value) => {
            sqlx::query!(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                key,
                value,
            )
            .execute(db)
            .await?;
        }
        None => {
            sqlx::query!("DELETE FROM settings WHERE key = ?1", key)
                .execute(db)
                .await?;
        }
    }
    Ok(())
}
