//! Name to UUID lookups through Mojang's public profile API, cached.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use uuid::Uuid;

use super::validate_name;

const URL: &str = "https://api.mojang.com/users/profiles/minecraft/";
const FOUND_TTL: Duration = Duration::from_secs(3600);
const MISSING_TTL: Duration = Duration::from_secs(300);
const MAX_ENTRIES: usize = 1000;
const MAX_BODY: u64 = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub uuid: Uuid,
    /// Name with Mojang's capitalization.
    pub name: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("invalid player name")]
    InvalidName,
    #[error("profile lookup failed: {0}")]
    Unavailable(String),
}

/// Where profiles come from; faked in tests.
#[async_trait]
pub trait ProfileSource: Send + Sync {
    /// `None` if no such account exists. The name is already validated.
    async fn fetch(&self, name: &str) -> Result<Option<Profile>, ProfileError>;
}

pub struct MojangProfiles {
    agent: ureq::Agent,
}

impl MojangProfiles {
    pub fn new() -> Self {
        Self {
            agent: crate::minecraft::http_agent(),
        }
    }
}

#[derive(serde::Deserialize)]
struct RawProfile {
    id: String,
    name: String,
}

#[async_trait]
impl ProfileSource for MojangProfiles {
    async fn fetch(&self, name: &str) -> Result<Option<Profile>, ProfileError> {
        // Defense in depth: the name goes into a URL.
        if !validate_name(name) {
            return Err(ProfileError::InvalidName);
        }
        let agent = self.agent.clone();
        let url = format!("{URL}{name}");
        let result = tokio::task::spawn_blocking(move || {
            match agent.get(&url).call() {
                Ok(mut res) => res
                    .body_mut()
                    .with_config()
                    .limit(MAX_BODY)
                    .read_to_string()
                    .map_err(|e| ProfileError::Unavailable(e.to_string()))
                    .and_then(|body| {
                        serde_json::from_str::<RawProfile>(&body)
                            .map(Some)
                            .map_err(|e| ProfileError::Unavailable(e.to_string()))
                    }),
                // Unknown accounts answer 404 (older API versions 204).
                Err(ureq::Error::StatusCode(404 | 204)) => Ok(None),
                Err(e) => Err(ProfileError::Unavailable(e.to_string())),
            }
        })
        .await
        .map_err(|e| ProfileError::Unavailable(e.to_string()))??;
        result
            .map(|raw| {
                let uuid = Uuid::parse_str(&raw.id)
                    .map_err(|e| ProfileError::Unavailable(e.to_string()))?;
                if !validate_name(&raw.name) {
                    return Err(ProfileError::Unavailable("invalid name in reply".into()));
                }
                Ok(Profile {
                    uuid,
                    name: raw.name,
                })
            })
            .transpose()
    }
}

/// In-memory cache in front of a [`ProfileSource`]. Found profiles are kept
/// for an hour, unknown names for five minutes. Failures are not cached.
pub struct ProfileCache {
    source: Arc<dyn ProfileSource>,
    entries: Mutex<HashMap<String, (Option<Profile>, Instant)>>,
}

impl ProfileCache {
    pub fn new(source: Arc<dyn ProfileSource>) -> Self {
        Self {
            source,
            entries: Mutex::default(),
        }
    }

    pub async fn resolve(&self, name: &str) -> Result<Option<Profile>, ProfileError> {
        if !validate_name(name) {
            return Err(ProfileError::InvalidName);
        }
        let key = name.to_ascii_lowercase();
        if let Some(hit) = self.lookup(&key) {
            return Ok(hit);
        }
        let profile = self.source.fetch(name).await?;
        let ttl = if profile.is_some() {
            FOUND_TTL
        } else {
            MISSING_TTL
        };
        if let Ok(mut map) = self.entries.lock() {
            if map.len() >= MAX_ENTRIES {
                map.retain(|_, (_, expires)| *expires > Instant::now());
                if map.len() >= MAX_ENTRIES {
                    map.clear();
                }
            }
            map.insert(key, (profile.clone(), Instant::now() + ttl));
        }
        Ok(profile)
    }

    fn lookup(&self, key: &str) -> Option<Option<Profile>> {
        let map = self.entries.lock().ok()?;
        let (profile, expires) = map.get(key)?;
        (*expires > Instant::now()).then(|| profile.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct Counting(AtomicUsize);

    #[async_trait]
    impl ProfileSource for Counting {
        async fn fetch(&self, name: &str) -> Result<Option<Profile>, ProfileError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok((name != "Nobody").then(|| Profile {
                uuid: Uuid::from_u128(1),
                name: name.to_string(),
            }))
        }
    }

    #[tokio::test]
    async fn caches_found_and_missing_case_insensitively() {
        let source = Arc::new(Counting(AtomicUsize::new(0)));
        let cache = ProfileCache::new(source.clone());
        assert!(cache.resolve("Steve").await.expect("ok").is_some());
        assert!(cache.resolve("STEVE").await.expect("ok").is_some());
        assert!(cache.resolve("Nobody").await.expect("ok").is_none());
        assert!(cache.resolve("Nobody").await.expect("ok").is_none());
        assert_eq!(source.0.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn rejects_invalid_names_without_fetching() {
        let source = Arc::new(Counting(AtomicUsize::new(0)));
        let cache = ProfileCache::new(source.clone());
        assert!(matches!(
            cache.resolve("../x").await,
            Err(ProfileError::InvalidName)
        ));
        assert_eq!(source.0.load(Ordering::SeqCst), 0);
    }
}
