//! Shared application state.

use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};
use tokio::sync::{Mutex, OwnedMutexGuard};
use uuid::Uuid;

use sqlx::SqlitePool;

use crate::{
    auth::{limiter::LoginLimiter, password::Passwords, totp::SecretBox},
    backups::BackupManager,
    clientip::TrustedProxies,
    config::ServerPaths,
    docker::DockerApi,
    live::{CpuTracker, Provisioning},
    minecraft::versions::{ManifestSource, VersionCache, CACHE_TTL},
    modrinth::{http::Transport, Client as ModrinthClient},
    players::mojang::{ProfileCache, ProfileSource},
    rcon::RconPool,
    scheduler::{crash::CrashState, Wake},
    update::{ReleaseSource, Updater},
};

pub type SharedState = Arc<AppState>;

pub struct AppState {
    pub db: SqlitePool,
    operations: Mutex<HashMap<Uuid, Weak<Mutex<()>>>>,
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
    /// Servers whose container is still being created in the background.
    pub provisioning: Provisioning,
    pub cpu: CpuTracker,
    /// Minecraft versions from Mojang, cached for an hour.
    pub versions: VersionCache,
    /// Player name to UUID lookups at Mojang, cached.
    pub profiles: ProfileCache,
    /// Largest file-manager upload in bytes (`CRAFTD_MAX_UPLOAD_MB`).
    pub max_upload_bytes: u64,
    /// Proxies whose forwarded client IP is believed (`CRAFTD_TRUSTED_PROXY`).
    pub trusted_proxies: TrustedProxies,
    /// Running backup and restore jobs.
    pub backups: BackupManager,
    /// Wakes the scheduler when a schedule changes.
    pub scheduler: Wake,
    /// Stops craftd requested and restart attempts, for crash handling.
    pub crash: CrashState,
    /// Modrinth API client with its caches.
    pub modrinth: ModrinthClient,
    /// Shared RCON connections, one per awake server.
    pub rcon: RconPool,
    /// One-click panel updates through the host updater.
    pub updater: Updater,
}

impl AppState {
    /// Serialize mod changes with panel starts and backup job registration.
    /// No map lock is held while waiting for an individual server.
    pub async fn operation(&self, id: Uuid) -> OwnedMutexGuard<()> {
        let lock = {
            let mut active = self.operations.lock().await;
            active.retain(|_, entry| entry.strong_count() > 0);
            let lock = active.get(&id).and_then(Weak::upgrade).unwrap_or_default();
            active.insert(id, Arc::downgrade(&lock));
            lock
        };
        lock.lock_owned().await
    }

    #[allow(clippy::too_many_arguments)] // plain wiring, called twice
    pub fn new(
        db: SqlitePool,
        public_url: Option<&crate::config::PublicUrl>,
        secrets: SecretBox,
        docker: Arc<dyn DockerApi>,
        paths: ServerPaths,
        manifest: Arc<dyn ManifestSource>,
        profiles: Arc<dyn ProfileSource>,
        max_upload_bytes: u64,
        trusted_proxies: TrustedProxies,
        modrinth: Arc<dyn Transport>,
        releases: Arc<dyn ReleaseSource>,
    ) -> anyhow::Result<SharedState> {
        Ok(Arc::new(Self {
            db,
            operations: Mutex::default(),
            passwords: Arc::new(Passwords::new()?),
            limiter: LoginLimiter::default(),
            secrets,
            // Secure unless the public URL explicitly uses plain http.
            secure_cookies: public_url.is_none_or(|u| u.https),
            public_origin: public_url.map(|u| u.origin.clone()),
            docker,
            paths,
            provisioning: Provisioning::default(),
            cpu: CpuTracker::default(),
            versions: VersionCache::new(manifest, CACHE_TTL),
            profiles: ProfileCache::new(profiles),
            max_upload_bytes,
            trusted_proxies,
            backups: BackupManager::default(),
            scheduler: Wake::default(),
            crash: CrashState::default(),
            modrinth: ModrinthClient::new(modrinth),
            rcon: RconPool::default(),
            updater: Updater::new(releases),
        }))
    }
}
