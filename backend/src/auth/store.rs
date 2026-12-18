//! Session storage and cookie configuration (tower-sessions).
//!
//! Sessions are stored by `tower-sessions-sqlx-store`. [`HashedStore`] wraps
//! it so that the database only ever sees the SHA-256 hash of the session ID
//! from the cookie: a leaked database does not contain usable sessions.

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tower_sessions::{
    cookie::{time::Duration, SameSite},
    session::{Id, Record},
    session_store, ExpiredDeletion, Expiry, SessionManagerLayer, SessionStore,
};
use tower_sessions_sqlx_store::SqliteStore;

/// Session lifetime, counted from login (sessions are only re-saved when
/// their data changes, so there is no write per request).
pub const SESSION_TTL_DAYS: i64 = 7;

#[derive(Debug, Clone)]
pub struct HashedStore {
    inner: SqliteStore,
}

impl HashedStore {
    pub fn new(db: SqlitePool) -> anyhow::Result<Self> {
        let inner = SqliteStore::new(db)
            .with_table_name("sessions")
            .map_err(anyhow::Error::msg)?;
        Ok(Self { inner })
    }
}

fn hashed(id: &Id) -> Id {
    let digest = Sha256::digest(id.0.to_le_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Id(i128::from_le_bytes(bytes))
}

fn with_hashed_id(record: &Record) -> Record {
    Record {
        id: hashed(&record.id),
        ..record.clone()
    }
}

#[async_trait]
impl SessionStore for HashedStore {
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        // IDs are 128 random bits, so a collision is practically impossible;
        // still never overwrite an existing session.
        while self.inner.load(&hashed(&record.id)).await?.is_some() {
            record.id = Id::default();
        }
        self.inner.save(&with_hashed_id(record)).await
    }

    async fn save(&self, record: &Record) -> session_store::Result<()> {
        self.inner.save(&with_hashed_id(record)).await
    }

    async fn load(&self, id: &Id) -> session_store::Result<Option<Record>> {
        let record = self.inner.load(&hashed(id)).await?;
        Ok(record.map(|r| Record { id: *id, ..r }))
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.inner.delete(&hashed(id)).await
    }
}

#[async_trait]
impl ExpiredDeletion for HashedStore {
    async fn delete_expired(&self) -> session_store::Result<()> {
        self.inner.delete_expired().await
    }
}

/// Session cookie: HttpOnly, SameSite=Strict, and Secure unless
/// `CRAFTD_PUBLIC_URL` explicitly uses plain http. The `__Host-` prefix makes
/// browsers additionally enforce Secure, `Path=/` and no `Domain`.
pub fn session_layer(store: HashedStore, secure: bool) -> SessionManagerLayer<HashedStore> {
    let name = if secure {
        "__Host-craftd_session"
    } else {
        "craftd_session"
    };
    SessionManagerLayer::new(store)
        .with_name(name)
        .with_http_only(true)
        .with_secure(secure)
        .with_same_site(SameSite::Strict)
        .with_path("/")
        .with_expiry(Expiry::OnInactivity(Duration::days(SESSION_TTL_DAYS)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn database_only_sees_hashed_ids() {
        let db = crate::db::connect_memory().await.expect("db");
        let store = HashedStore::new(db.clone()).expect("store");
        let mut record = Record {
            id: Id::default(),
            data: Default::default(),
            expiry_date: tower_sessions::cookie::time::OffsetDateTime::now_utc()
                + Duration::hours(1),
        };
        store.create(&mut record).await.expect("create");
        let stored: String = sqlx::query_scalar("SELECT id FROM sessions")
            .fetch_one(&db)
            .await
            .expect("row");
        assert_ne!(stored, record.id.to_string());
        assert_eq!(stored, hashed(&record.id).to_string());
        let loaded = store.load(&record.id).await.expect("load").expect("some");
        assert_eq!(loaded.id, record.id);
        store.delete(&record.id).await.expect("delete");
        assert!(store.load(&record.id).await.expect("load").is_none());
    }
}
