//! Modrinth API v2 client with in-memory caches and rate-limit backoff.

use std::{
    collections::HashMap,
    io::Write,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha512};
use tokio::time::Instant;
use ts_rs::TS;

use super::{
    hex, http::Transport, url_encode, validate_download_url, validate_project_ref,
    validate_version_id, ModrinthError, API_BASE, MAX_JSON_BYTES,
};

pub const SEARCH_TTL: Duration = Duration::from_secs(300);
pub const PROJECT_TTL: Duration = Duration::from_secs(3600);
pub const VERSIONS_TTL: Duration = Duration::from_secs(600);
const CACHE_MAX_ENTRIES: usize = 256;
/// Most results per search page.
pub const MAX_PAGE: u32 = 20;
pub const MAX_QUERY_CHARS: usize = 100;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic while holding the lock cannot leave a cache entry half
    // written, so a poisoned lock is still usable.
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A small map whose entries expire after a fixed time.
pub struct TtlCache<V> {
    ttl: Duration,
    entries: Mutex<HashMap<String, (Instant, Arc<V>)>>,
}

impl<V> TtlCache<V> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: Mutex::default(),
        }
    }

    pub fn get(&self, key: &str) -> Option<Arc<V>> {
        let map = lock(&self.entries);
        map.get(key)
            .filter(|(at, _)| at.elapsed() < self.ttl)
            .map(|(_, v)| v.clone())
    }

    pub fn put(&self, key: String, value: V) -> Arc<V> {
        let value = Arc::new(value);
        let mut map = lock(&self.entries);
        if map.len() >= CACHE_MAX_ENTRIES {
            let ttl = self.ttl;
            map.retain(|_, (at, _)| at.elapsed() < ttl);
            if map.len() >= CACHE_MAX_ENTRIES {
                map.clear();
            }
        }
        map.insert(key, (Instant::now(), value.clone()));
        value
    }
}

// --- API models -----------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchHit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    #[serde(default)]
    #[ts(optional)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub categories: Vec<String>,
    /// Set by craftd: the project is already installed on this server.
    #[serde(default)]
    pub installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
    pub offset: u32,
    pub limit: u32,
    pub total_hits: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Project {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub project_type: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionFile {
    #[serde(default)]
    pub hashes: Hashes,
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Hashes {
    pub sha512: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Dependency {
    pub project_id: Option<String>,
    pub dependency_type: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Version {
    pub id: String,
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    pub version_number: String,
    #[serde(default)]
    pub version_type: String,
    #[serde(default)]
    pub date_published: String,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub files: Vec<VersionFile>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
}

impl Version {
    /// The file to install: the one flagged primary, else the first.
    pub fn primary_file(&self) -> Option<&VersionFile> {
        self.files
            .iter()
            .find(|f| f.primary)
            .or_else(|| self.files.first())
    }

    /// Projects this version cannot work without.
    pub fn required_projects(&self) -> Vec<String> {
        self.projects_of_type("required")
    }

    /// Projects that add features but are not needed.
    pub fn optional_projects(&self) -> Vec<String> {
        self.projects_of_type("optional")
    }

    fn projects_of_type(&self, kind: &str) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        for id in self
            .dependencies
            .iter()
            .filter(|d| d.dependency_type == kind)
            .filter_map(|d| d.project_id.clone())
        {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }

    pub fn info(&self) -> VersionInfo {
        let file = self.primary_file();
        VersionInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            version_number: self.version_number.clone(),
            version_type: self.version_type.clone(),
            date_published: self.date_published.clone(),
            game_versions: self.game_versions.clone(),
            loaders: self.loaders.clone(),
            filename: file.map(|f| f.filename.clone()),
            size: file.map(|f| f.size),
            required_dependencies: self.required_projects(),
        }
    }
}

/// A project version as shown to the user.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct VersionInfo {
    pub id: String,
    pub name: String,
    pub version_number: String,
    /// `release`, `beta` or `alpha`.
    pub version_type: String,
    pub date_published: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    #[ts(optional)]
    pub filename: Option<String>,
    #[ts(optional)]
    pub size: Option<u64>,
    /// Project IDs of required dependencies.
    pub required_dependencies: Vec<String>,
}

/// Newest compatible version, preferring releases over betas and alphas.
/// Modrinth lists versions newest first.
pub fn pick_version(versions: &[Version]) -> Option<&Version> {
    versions
        .iter()
        .find(|v| v.version_type == "release")
        .or_else(|| versions.first())
}

// --- Client ---------------------------------------------------------------

/// Modrinth API client. Cheap to share: wrap it in an `Arc`.
pub struct Client {
    transport: Arc<dyn Transport>,
    searches: TtlCache<SearchResult>,
    projects: TtlCache<Project>,
    version_lists: TtlCache<Vec<Version>>,
    versions: TtlCache<Version>,
    /// No requests before this time (after a `429`).
    blocked_until: Mutex<Option<Instant>>,
}

impl Client {
    pub fn new(transport: Arc<dyn Transport>) -> Self {
        Self {
            transport,
            searches: TtlCache::new(SEARCH_TTL),
            projects: TtlCache::new(PROJECT_TTL),
            version_lists: TtlCache::new(VERSIONS_TTL),
            versions: TtlCache::new(PROJECT_TTL),
            blocked_until: Mutex::new(None),
        }
    }

    fn check_backoff(&self) -> Result<(), ModrinthError> {
        let mut blocked = lock(&self.blocked_until);
        match *blocked {
            Some(until) if Instant::now() < until => Err(ModrinthError::RateLimited(
                until.saturating_duration_since(Instant::now()).as_secs() + 1,
            )),
            Some(_) => {
                *blocked = None;
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn note_error(&self, e: &ModrinthError) {
        if let ModrinthError::RateLimited(secs) = e {
            tracing::warn!("Modrinth rate limit hit, backing off for {secs} s");
            *lock(&self.blocked_until) = Some(Instant::now() + Duration::from_secs(*secs));
        }
    }

    async fn get_json<T: DeserializeOwned + Send + 'static>(
        &self,
        url: String,
    ) -> Result<T, ModrinthError> {
        self.check_backoff()?;
        let transport = self.transport.clone();
        let result = tokio::task::spawn_blocking(move || {
            let mut body = Vec::new();
            transport.get(&url, MAX_JSON_BYTES, &mut body)?;
            if body.len() as u64 > MAX_JSON_BYTES {
                return Err(ModrinthError::TooLarge);
            }
            serde_json::from_slice(&body).map_err(|e| ModrinthError::BadResponse(e.to_string()))
        })
        .await
        .map_err(|e| ModrinthError::Network(e.to_string()))?;
        if let Err(e) = &result {
            self.note_error(e);
        }
        result
    }

    /// `facets` is the JSON text from [`super::facets`].
    pub async fn search(
        &self,
        query: &str,
        facets: &str,
        offset: u32,
        limit: u32,
    ) -> Result<Arc<SearchResult>, ModrinthError> {
        if query.chars().count() > MAX_QUERY_CHARS {
            return Err(ModrinthError::Invalid("search text is too long"));
        }
        let limit = limit.clamp(1, MAX_PAGE);
        let url = format!(
            "{API_BASE}/search?query={}&facets={}&index=relevance&limit={limit}&offset={offset}",
            url_encode(query.trim()),
            url_encode(facets),
        );
        if let Some(hit) = self.searches.get(&url) {
            return Ok(hit);
        }
        let result = self.get_json::<SearchResult>(url.clone()).await?;
        Ok(self.searches.put(url, result))
    }

    pub async fn project(&self, id_or_slug: &str) -> Result<Arc<Project>, ModrinthError> {
        let id = validate_project_ref(id_or_slug)?;
        let url = format!("{API_BASE}/project/{id}");
        if let Some(hit) = self.projects.get(&url) {
            return Ok(hit);
        }
        let project = self.get_json::<Project>(url.clone()).await?;
        Ok(self.projects.put(url, project))
    }

    /// Versions of a project for the given loaders and game version, newest
    /// first. `fresh` skips the cache (used before updating).
    pub async fn project_versions(
        &self,
        project: &str,
        loaders: &[&str],
        game_version: Option<&str>,
        fresh: bool,
    ) -> Result<Arc<Vec<Version>>, ModrinthError> {
        let project = validate_project_ref(project)?;
        let mut url = format!("{API_BASE}/project/{project}/version");
        let mut params = vec!["include_changelog=false".to_string()];
        if !loaders.is_empty() {
            params.push(format!(
                "loaders={}",
                url_encode(&serde_json::json!(loaders).to_string())
            ));
        }
        if let Some(v) = game_version {
            params.push(format!(
                "game_versions={}",
                url_encode(&serde_json::json!([v]).to_string())
            ));
        }
        url.push('?');
        url.push_str(&params.join("&"));
        if !fresh {
            if let Some(hit) = self.version_lists.get(&url) {
                return Ok(hit);
            }
        }
        let versions = self.get_json::<Vec<Version>>(url.clone()).await?;
        Ok(self.version_lists.put(url, versions))
    }

    pub async fn version(&self, id: &str) -> Result<Arc<Version>, ModrinthError> {
        let id = validate_version_id(id)?;
        let url = format!("{API_BASE}/version/{id}");
        if let Some(hit) = self.versions.get(&url) {
            return Ok(hit);
        }
        let version = self.get_json::<Version>(url.clone()).await?;
        Ok(self.versions.put(url, version))
    }

    /// Downloads `url` into `out` (blocking) and checks size and SHA-512.
    /// On any error `out` holds partial data and must be discarded.
    pub fn download_verified(
        &self,
        url: &str,
        expected_sha512: &str,
        max_bytes: u64,
        out: &mut dyn Write,
    ) -> Result<(), ModrinthError> {
        validate_download_url(url)?;
        let expected = expected_sha512.trim();
        if expected.len() != 128 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ModrinthError::BadResponse("missing SHA-512 hash".into()));
        }
        self.check_backoff()?;
        let mut writer = HashingWriter {
            inner: out,
            hasher: Sha512::new(),
            written: 0,
            max: max_bytes,
        };
        if let Err(e) = self.transport.get(url, max_bytes, &mut writer) {
            self.note_error(&e);
            return Err(e);
        }
        let actual = hex(&writer.hasher.finalize());
        if actual.eq_ignore_ascii_case(expected) {
            Ok(())
        } else {
            Err(ModrinthError::HashMismatch)
        }
    }
}

struct HashingWriter<'a> {
    inner: &'a mut dyn Write,
    hasher: Sha512,
    written: u64,
    max: u64,
}

impl Write for HashingWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.written + buf.len() as u64 > self.max {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
