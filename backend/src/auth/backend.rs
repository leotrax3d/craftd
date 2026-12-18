//! axum-login backend: credential verification and user lookup.

use std::sync::Arc;

use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use super::password::Passwords;
use crate::{
    db::{self, users::User},
    error::ApiError,
};

pub type AuthSession = axum_login::AuthSession<Backend>;

/// The user stored in a session.
#[derive(Clone)]
pub struct SessionUser {
    pub user: User,
    /// SHA-256 of the password hash. axum-login invalidates sessions whose
    /// stored value no longer matches, i.e. after a password change.
    auth_hash: [u8; 32],
}

impl SessionUser {
    pub fn new(user: User, password_hash: &str) -> Self {
        Self {
            user,
            auth_hash: Sha256::digest(password_hash.as_bytes()).into(),
        }
    }
}

impl std::fmt::Debug for SessionUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionUser")
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

impl axum_login::AuthUser for SessionUser {
    type Id = i64;

    fn id(&self) -> i64 {
        self.user.id
    }

    fn session_auth_hash(&self) -> &[u8] {
        &self.auth_hash
    }
}

pub struct Credentials {
    pub username: String,
    pub password: String,
}

#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

#[derive(Clone)]
pub struct Backend {
    db: SqlitePool,
    passwords: Arc<Passwords>,
}

impl Backend {
    pub fn new(db: SqlitePool, passwords: Arc<Passwords>) -> Self {
        Self { db, passwords }
    }
}

impl axum_login::AuthnBackend for Backend {
    type User = SessionUser;
    type Credentials = Credentials;
    type Error = BackendError;

    async fn authenticate(&self, creds: Credentials) -> Result<Option<SessionUser>, BackendError> {
        let found = db::users::find_by_username(&self.db, &creds.username).await?;
        // Unknown users are verified against a dummy hash so both paths take
        // the same time and do not reveal whether the username exists.
        let hash = found.as_ref().map(|u| u.password_hash.clone());
        let ok = self.passwords.verify(creds.password, hash).await?;
        Ok(found
            .filter(|_| ok)
            .map(|u| SessionUser::new(u.user, &u.password_hash)))
    }

    async fn get_user(&self, id: &i64) -> Result<Option<SessionUser>, BackendError> {
        let found = db::users::find_by_id(&self.db, *id).await?;
        Ok(found.map(|u| SessionUser::new(u.user, &u.password_hash)))
    }
}

impl From<axum_login::Error<Backend>> for ApiError {
    fn from(e: axum_login::Error<Backend>) -> Self {
        Self::Internal(anyhow::Error::new(e))
    }
}
