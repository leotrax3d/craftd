//! TOTP secrets and backup codes (see `auth::totp`).

use sqlx::{SqliteConnection, SqliteExecutor};

/// A user's TOTP row. `secret_enc` is encrypted; deliberately no `Debug`.
pub struct TotpRow {
    pub secret_enc: Vec<u8>,
    pub enabled: bool,
}

pub async fn get(db: impl SqliteExecutor<'_>, user_id: i64) -> sqlx::Result<Option<TotpRow>> {
    sqlx::query_as!(
        TotpRow,
        r#"SELECT secret_enc, enabled_at IS NOT NULL AS "enabled!: bool"
           FROM user_totp WHERE user_id = ?1"#,
        user_id,
    )
    .fetch_optional(db)
    .await
}

pub async fn is_enabled(db: impl SqliteExecutor<'_>, user_id: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM user_totp
                          WHERE user_id = ?1 AND enabled_at IS NOT NULL) AS "e!: bool""#,
        user_id,
    )
    .fetch_one(db)
    .await
}

/// Stores a new, not yet confirmed secret, replacing an earlier unconfirmed
/// one. Returns `false` (and changes nothing) if 2FA is already enabled.
pub async fn start_enrollment(
    db: impl SqliteExecutor<'_>,
    user_id: i64,
    secret_enc: &[u8],
    now: i64,
) -> sqlx::Result<bool> {
    let res = sqlx::query!(
        r#"INSERT INTO user_totp (user_id, secret_enc, enabled_at, last_step, created_at)
           VALUES (?1, ?2, NULL, NULL, ?3)
           ON CONFLICT (user_id) DO UPDATE
             SET secret_enc = excluded.secret_enc, last_step = NULL,
                 created_at = excluded.created_at
             WHERE user_totp.enabled_at IS NULL"#,
        user_id,
        secret_enc,
        now,
    )
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Records `step` as used. Returns `false` if this or a later step was
/// already used (replay), atomically, so two concurrent requests with the
/// same code cannot both succeed.
pub async fn consume_step(
    conn: &mut SqliteConnection,
    user_id: i64,
    step: i64,
) -> sqlx::Result<bool> {
    let res = sqlx::query!(
        r#"UPDATE user_totp SET last_step = ?2
           WHERE user_id = ?1 AND (last_step IS NULL OR last_step < ?2)"#,
        user_id,
        step,
    )
    .execute(conn)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Marks a pending enrollment as enabled. Returns `false` if there is none.
pub async fn enable(conn: &mut SqliteConnection, user_id: i64, now: i64) -> sqlx::Result<bool> {
    let res = sqlx::query!(
        "UPDATE user_totp SET enabled_at = ?2 WHERE user_id = ?1 AND enabled_at IS NULL",
        user_id,
        now,
    )
    .execute(conn)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Removes 2FA (enabled or pending) and all backup codes. Returns whether
/// 2FA was enabled.
pub async fn disable(conn: &mut SqliteConnection, user_id: i64) -> sqlx::Result<bool> {
    let enabled = is_enabled(&mut *conn, user_id).await?;
    sqlx::query!("DELETE FROM user_totp WHERE user_id = ?1", user_id)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM user_backup_codes WHERE user_id = ?1", user_id)
        .execute(&mut *conn)
        .await?;
    Ok(enabled)
}

pub async fn replace_backup_codes(
    conn: &mut SqliteConnection,
    user_id: i64,
    hashes: &[Vec<u8>],
) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM user_backup_codes WHERE user_id = ?1", user_id)
        .execute(&mut *conn)
        .await?;
    for hash in hashes {
        sqlx::query!(
            "INSERT INTO user_backup_codes (user_id, code_hash) VALUES (?1, ?2)",
            user_id,
            hash,
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Marks an unused backup code as used. Returns `false` if no such unused
/// code exists; the check and the update are one statement.
pub async fn use_backup_code(
    conn: &mut SqliteConnection,
    user_id: i64,
    hash: &[u8],
    now: i64,
) -> sqlx::Result<bool> {
    let res = sqlx::query!(
        r#"UPDATE user_backup_codes SET used_at = ?3
           WHERE user_id = ?1 AND code_hash = ?2 AND used_at IS NULL"#,
        user_id,
        hash,
        now,
    )
    .execute(conn)
    .await?;
    Ok(res.rows_affected() == 1)
}

pub async fn backup_codes_left(db: impl SqliteExecutor<'_>, user_id: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!: i64" FROM user_backup_codes
           WHERE user_id = ?1 AND used_at IS NULL"#,
        user_id,
    )
    .fetch_one(db)
    .await
}
