//! Shared application state.

use std::sync::Arc;

use sqlx::SqlitePool;

use crate::{
    auth::{limiter::LoginLimiter, password::Passwords, totp::SecretBox},
    config::ServerPaths,
    docker::DockerApi,
};

pub type SharedState = Arc<AppState>;

pub struct AppState {
    pub db: SqlitePool,
    pub passwords: Arc<Passwords>,
    pub limiter: LoginLimiter,
    /// Encrypts TOTP secrets at rest.
    pub secrets: SecretBox,
    /// Whether session cookies get the `Secure` flag.
    pub secure_cookies: bool,
    /// Expected `Origin` for state-changing requests, from `CRAFTD_PUBLIC_URL`.
    /// When unset, the `Origin` host must match the `Host` header.
    pub public_origin: Option<String>,
    /// Docker access. Only use it through `crate::docker::guard`.
    pub docker: Arc<dyn DockerApi>,
    pub paths: ServerPaths,
}

impl AppState {
    pub fn new(
        db: SqlitePool,
        public_url: Option<&crate::config::PublicUrl>,
        secrets: SecretBox,
        docker: Arc<dyn DockerApi>,
        paths: ServerPaths,
    ) -> anyhow::Result<SharedState> {
        Ok(Arc::new(Self {
            db,
            passwords: Arc::new(Passwords::new()?),
            limiter: LoginLimiter::default(),
            secrets,
            // Secure unless the public URL explicitly uses plain http.
            secure_cookies: public_url.is_none_or(|u| u.https),
            public_origin: public_url.map(|u| u.origin.clone()),
            docker,
            paths,
        }))
    }
}
