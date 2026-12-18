//! Minecraft versions from Mojang's version manifest, cached in memory.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::{sync::Mutex, time::Instant};
use ts_rs::TS;

pub const MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
/// How long a fetched manifest is served without asking Mojang again.
pub const CACHE_TTL: Duration = Duration::from_secs(3600);
/// After a failed refresh, wait this long before trying again.
const RETRY_AFTER: Duration = Duration::from_secs(60);
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum VersionsError {
    #[error("failed to fetch the version manifest: {0}")]
    Fetch(String),
    #[error("invalid version manifest: {0}")]
    Parse(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum VersionKind {
    Release,
    Snapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct MinecraftVersion {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: VersionKind,
    /// ISO 8601 release time.
    pub release_time: String,
}

/// Releases and snapshots, newest first (Mojang's order).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct MinecraftVersions {
    pub latest_release: String,
    pub latest_snapshot: String,
    pub versions: Vec<MinecraftVersion>,
}

#[derive(Deserialize)]
struct RawManifest {
    latest: RawLatest,
    versions: Vec<RawVersion>,
}

#[derive(Deserialize)]
struct RawLatest {
    release: String,
    snapshot: String,
}

#[derive(Deserialize)]
struct RawVersion {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "releaseTime")]
    release_time: String,
}

/// Parses the manifest. Old alpha/beta versions are dropped: itzg cannot
/// run them.
pub fn parse_manifest(json: &str) -> Result<MinecraftVersions, VersionsError> {
    let raw: RawManifest =
        serde_json::from_str(json).map_err(|e| VersionsError::Parse(e.to_string()))?;
    let versions = raw
        .versions
        .into_iter()
        .filter_map(|v| {
            let kind = match v.kind.as_str() {
                "release" => VersionKind::Release,
                "snapshot" => VersionKind::Snapshot,
                _ => return None,
            };
            Some(MinecraftVersion {
                id: v.id,
                kind,
                release_time: v.release_time,
            })
        })
        .collect();
    Ok(MinecraftVersions {
        latest_release: raw.latest.release,
        latest_snapshot: raw.latest.snapshot,
        versions,
    })
}

/// Where the manifest comes from; faked in tests.
#[async_trait]
pub trait ManifestSource: Send + Sync {
    async fn fetch(&self) -> Result<String, VersionsError>;
}

/// Fetches the manifest from Mojang over HTTPS.
pub struct MojangSource {
    agent: ureq::Agent,
}

impl MojangSource {
    pub fn new() -> Self {
        // The deprecation is about missing post-quantum key exchange, which
        // does not matter for downloading a public manifest.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(provider)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(FETCH_TIMEOUT))
            .user_agent(concat!("craftd/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Self { agent }
    }
}

#[async_trait]
impl ManifestSource for MojangSource {
    async fn fetch(&self) -> Result<String, VersionsError> {
        let agent = self.agent.clone();
        tokio::task::spawn_blocking(move || {
            agent
                .get(MANIFEST_URL)
                .call()
                .and_then(|mut res| {
                    res.body_mut()
                        .with_config()
                        .limit(MAX_MANIFEST_BYTES)
                        .read_to_string()
                })
                .map_err(|e| VersionsError::Fetch(e.to_string()))
        })
        .await
        .map_err(|e| VersionsError::Fetch(e.to_string()))?
    }
}

struct Cached {
    versions: Arc<MinecraftVersions>,
    /// When to refresh (fetch time plus TTL, or the retry time after a failure).
    expires: Instant,
}

/// In-memory cache in front of a [`ManifestSource`].
///
/// - Concurrent requests share one fetch (the lock is held while fetching).
/// - If a refresh fails, the stale data is served and the next attempt waits
///   [`RETRY_AFTER`].
/// - Without any data, failures are remembered for [`RETRY_AFTER`] as well,
///   so a broken connection does not turn every request into a slow fetch.
pub struct VersionCache {
    source: Arc<dyn ManifestSource>,
    ttl: Duration,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    cached: Option<Cached>,
    failed_at: Option<Instant>,
}

impl VersionCache {
    pub fn new(source: Arc<dyn ManifestSource>, ttl: Duration) -> Self {
        Self {
            source,
            ttl,
            state: Mutex::default(),
        }
    }

    pub async fn get(&self) -> Result<Arc<MinecraftVersions>, VersionsError> {
        let mut state = self.state.lock().await;
        let now = Instant::now();
        if let Some(c) = &state.cached {
            if now < c.expires {
                return Ok(c.versions.clone());
            }
        } else if state.failed_at.is_some_and(|t| now < t + RETRY_AFTER) {
            return Err(VersionsError::Fetch("recent fetch failed".to_string()));
        }

        let fetched = match self.source.fetch().await {
            Ok(body) => parse_manifest(&body),
            Err(e) => Err(e),
        };
        match fetched {
            Ok(versions) => {
                let versions = Arc::new(versions);
                state.failed_at = None;
                state.cached = Some(Cached {
                    versions: versions.clone(),
                    expires: now + self.ttl,
                });
                Ok(versions)
            }
            Err(e) => {
                tracing::warn!("cannot refresh the Minecraft version list: {e}");
                match &mut state.cached {
                    Some(c) => {
                        c.expires = now + RETRY_AFTER;
                        Ok(c.versions.clone())
                    }
                    None => {
                        state.failed_at = Some(now);
                        Err(e)
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const MANIFEST: &str = r#"{
        "latest": {"release": "1.21.4", "snapshot": "25w02a"},
        "versions": [
            {"id": "25w02a", "type": "snapshot", "url": "x", "time": "t", "releaseTime": "2025-01-08T12:00:00+00:00", "sha1": "x", "complianceLevel": 1},
            {"id": "1.21.4", "type": "release", "url": "x", "time": "t", "releaseTime": "2024-12-03T10:12:57+00:00", "sha1": "x", "complianceLevel": 1},
            {"id": "b1.7.3", "type": "old_beta", "url": "x", "time": "t", "releaseTime": "2011-07-08T00:00:00+00:00", "sha1": "x", "complianceLevel": 0},
            {"id": "a1.0.4", "type": "old_alpha", "url": "x", "time": "t", "releaseTime": "2010-06-30T00:00:00+00:00", "sha1": "x", "complianceLevel": 0}
        ]
    }"#;

    /// Counts fetches; fails while `fail` is set.
    #[derive(Default)]
    struct FakeSource {
        calls: AtomicUsize,
        fail: std::sync::atomic::AtomicBool,
    }

    #[async_trait]
    impl ManifestSource for FakeSource {
        async fn fetch(&self) -> Result<String, VersionsError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fail.load(Ordering::SeqCst) {
                Err(VersionsError::Fetch("down".to_string()))
            } else {
                Ok(MANIFEST.to_string())
            }
        }
    }

    fn cache(source: &Arc<FakeSource>) -> VersionCache {
        VersionCache::new(source.clone(), CACHE_TTL)
    }

    #[test]
    fn parses_releases_and_snapshots_only() {
        let v = parse_manifest(MANIFEST).expect("manifest");
        assert_eq!(v.latest_release, "1.21.4");
        assert_eq!(v.latest_snapshot, "25w02a");
        let ids: Vec<&str> = v.versions.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["25w02a", "1.21.4"]);
        assert_eq!(v.versions[1].kind, VersionKind::Release);
        assert!(parse_manifest("{}").is_err());
        assert!(parse_manifest("not json").is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn serves_from_cache_until_it_expires() {
        let source = Arc::new(FakeSource::default());
        let cache = cache(&source);
        for _ in 0..3 {
            cache.get().await.expect("versions");
        }
        assert_eq!(source.calls.load(Ordering::SeqCst), 1);

        tokio::time::advance(CACHE_TTL - Duration::from_secs(1)).await;
        cache.get().await.expect("versions");
        assert_eq!(source.calls.load(Ordering::SeqCst), 1);

        tokio::time::advance(Duration::from_secs(2)).await;
        cache.get().await.expect("versions");
        assert_eq!(source.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn serves_stale_data_when_refresh_fails() {
        let source = Arc::new(FakeSource::default());
        let cache = cache(&source);
        cache.get().await.expect("versions");

        source.fail.store(true, Ordering::SeqCst);
        tokio::time::advance(CACHE_TTL + Duration::from_secs(1)).await;
        let stale = cache.get().await.expect("stale data");
        assert_eq!(stale.latest_release, "1.21.4");
        assert_eq!(source.calls.load(Ordering::SeqCst), 2);
        // No hammering: the next attempt waits for the retry delay.
        cache.get().await.expect("stale data");
        assert_eq!(source.calls.load(Ordering::SeqCst), 2);
        tokio::time::advance(RETRY_AFTER + Duration::from_secs(1)).await;
        cache.get().await.expect("stale data");
        assert_eq!(source.calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn failures_without_data_are_remembered_briefly() {
        let source = Arc::new(FakeSource::default());
        source.fail.store(true, Ordering::SeqCst);
        let cache = cache(&source);
        assert!(cache.get().await.is_err());
        assert!(cache.get().await.is_err());
        assert_eq!(source.calls.load(Ordering::SeqCst), 1);

        source.fail.store(false, Ordering::SeqCst);
        tokio::time::advance(RETRY_AFTER + Duration::from_secs(1)).await;
        assert!(cache.get().await.is_ok());
        assert_eq!(source.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn invalid_manifest_counts_as_failure() {
        struct Garbage;
        #[async_trait]
        impl ManifestSource for Garbage {
            async fn fetch(&self) -> Result<String, VersionsError> {
                Ok("<html>".to_string())
            }
        }
        let cache = VersionCache::new(Arc::new(Garbage), CACHE_TTL);
        assert!(matches!(cache.get().await, Err(VersionsError::Parse(_))));
    }
}
