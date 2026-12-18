//! Mods and plugins installed from Modrinth, and server modpacks.

use serde::Serialize;
use sqlx::{SqliteConnection, SqlitePool};
use ts_rs::TS;
use uuid::Uuid;

/// A project installed on a server.
#[derive(Debug, Clone, serde::Deserialize, Serialize, TS)]
#[ts(export)]
pub struct InstalledMod {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub version_id: String,
    pub version_number: String,
    /// `mods` or `plugins`.
    pub folder: String,
    pub filename: String,
    pub sha512: String,
    /// Unix seconds.
    pub installed_at: i64,
    /// Installed by craftd as a required dependency of another project, not
    /// chosen by a user.
    #[serde(default)]
    pub auto_installed: bool,
}

/// The modpack a server was created from.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Modpack {
    pub project_id: String,
    pub version_id: String,
    pub title: String,
}

pub async fn list(db: &SqlitePool, server_id: Uuid) -> sqlx::Result<Vec<InstalledMod>> {
    let server_id = server_id.to_string();
    sqlx::query_as!(
        InstalledMod,
        r#"SELECT project_id, slug, title, version_id, version_number, folder, filename, sha512,
                  installed_at, auto_installed AS "auto_installed: bool"
           FROM server_mods WHERE server_id = ?1
           ORDER BY title COLLATE NOCASE, project_id"#,
        server_id,
    )
    .fetch_all(db)
    .await
}

pub async fn find(
    db: &SqlitePool,
    server_id: Uuid,
    project_id: &str,
) -> sqlx::Result<Option<InstalledMod>> {
    let server_id = server_id.to_string();
    sqlx::query_as!(
        InstalledMod,
        r#"SELECT project_id, slug, title, version_id, version_number, folder, filename, sha512,
                  installed_at, auto_installed AS "auto_installed: bool"
           FROM server_mods WHERE server_id = ?1 AND project_id = ?2"#,
        server_id,
        project_id,
    )
    .fetch_optional(db)
    .await
}

/// Returns `false` if the project is already installed.
pub async fn insert(db: &SqlitePool, server_id: Uuid, m: &InstalledMod) -> sqlx::Result<bool> {
    let server_id = server_id.to_string();
    let res = sqlx::query!(
        r#"INSERT INTO server_mods (server_id, project_id, slug, title, version_id, version_number,
                                    folder, filename, sha512, installed_at, auto_installed)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"#,
        server_id,
        m.project_id,
        m.slug,
        m.title,
        m.version_id,
        m.version_number,
        m.folder,
        m.filename,
        m.sha512,
        m.installed_at,
        m.auto_installed,
    )
    .execute(db)
    .await;
    match res {
        Ok(_) => Ok(true),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Ok(false),
        Err(e) => Err(e),
    }
}

/// Points the row at a newly installed version.
pub async fn set_version(db: &SqlitePool, server_id: Uuid, m: &InstalledMod) -> sqlx::Result<()> {
    let server_id = server_id.to_string();
    sqlx::query!(
        r#"UPDATE server_mods
           SET version_id = ?3, version_number = ?4, filename = ?5, sha512 = ?6, installed_at = ?7
           WHERE server_id = ?1 AND project_id = ?2"#,
        server_id,
        m.project_id,
        m.version_id,
        m.version_number,
        m.filename,
        m.sha512,
        m.installed_at,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delete(db: &SqlitePool, server_id: Uuid, project_id: &str) -> sqlx::Result<bool> {
    let server_id = server_id.to_string();
    let res = sqlx::query!(
        "DELETE FROM server_mods WHERE server_id = ?1 AND project_id = ?2",
        server_id,
        project_id,
    )
    .execute(db)
    .await?;
    // What it needed is no longer needed by it.
    sqlx::query!(
        "DELETE FROM server_mod_deps WHERE server_id = ?1 AND project_id = ?2",
        server_id,
        project_id,
    )
    .execute(db)
    .await?;
    Ok(res.rows_affected() > 0)
}

/// Replaces the list of projects `project_id` requires.
pub async fn set_dependencies(
    db: &SqlitePool,
    server_id: Uuid,
    project_id: &str,
    depends_on: &[String],
) -> sqlx::Result<()> {
    let server_id = server_id.to_string();
    let mut tx = db.begin().await?;
    sqlx::query!(
        "DELETE FROM server_mod_deps WHERE server_id = ?1 AND project_id = ?2",
        server_id,
        project_id,
    )
    .execute(&mut *tx)
    .await?;
    for dep in depends_on {
        sqlx::query!(
            "INSERT OR IGNORE INTO server_mod_deps (server_id, project_id, depends_on)
             VALUES (?1, ?2, ?3)",
            server_id,
            project_id,
            dep,
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// Auto-installed projects that no installed project needs any more.
pub async fn orphans(db: &SqlitePool, server_id: Uuid) -> sqlx::Result<Vec<InstalledMod>> {
    let server_id = server_id.to_string();
    sqlx::query_as!(
        InstalledMod,
        r#"SELECT m.project_id, m.slug, m.title, m.version_id, m.version_number, m.folder,
                  m.filename, m.sha512, m.installed_at,
                  m.auto_installed AS "auto_installed: bool"
           FROM server_mods m
           WHERE m.server_id = ?1 AND m.auto_installed = 1
             AND NOT EXISTS (
                 SELECT 1 FROM server_mod_deps d
                 JOIN server_mods needer ON needer.server_id = d.server_id
                                      AND needer.project_id = d.project_id
                 WHERE d.server_id = m.server_id AND d.depends_on = m.project_id
                   AND d.project_id <> m.project_id)
           ORDER BY m.title COLLATE NOCASE, m.project_id"#,
        server_id,
    )
    .fetch_all(db)
    .await
}

pub async fn insert_modpack(
    conn: &mut SqliteConnection,
    server_id: Uuid,
    pack: &Modpack,
) -> sqlx::Result<()> {
    let server_id = server_id.to_string();
    sqlx::query!(
        "INSERT INTO server_modpacks (server_id, project_id, version_id, title)
         VALUES (?1, ?2, ?3, ?4)",
        server_id,
        pack.project_id,
        pack.version_id,
        pack.title,
    )
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn find_modpack(db: &SqlitePool, server_id: Uuid) -> sqlx::Result<Option<Modpack>> {
    let server_id = server_id.to_string();
    sqlx::query_as!(
        Modpack,
        "SELECT project_id, version_id, title FROM server_modpacks WHERE server_id = ?1",
        server_id,
    )
    .fetch_optional(db)
    .await
}
