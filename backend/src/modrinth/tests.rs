//! Unit tests for the Modrinth client: facets, validation, cache, backoff
//! and verified downloads. The HTTP layer is replaced by [`FakeTransport`].

use std::{
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::json;
use sha2::{Digest, Sha512};

use super::{
    client::{Client, Version, SEARCH_TTL},
    facets::{self, Loader},
    hex,
    http::Transport,
    install, validate_download_url, validate_filename, validate_project_ref, validate_version_id,
    ModrinthError,
};
use crate::db::servers::ServerType;

pub enum Reply {
    Ok(Vec<u8>),
    NotFound,
    RateLimited(u64),
}

/// Serves canned replies. A route matches when its text is part of the
/// requested URL; later routes win.
#[derive(Default)]
pub struct FakeTransport {
    routes: Mutex<Vec<(String, Reply)>>,
    requests: Mutex<Vec<String>>,
}

impl FakeTransport {
    pub fn route(&self, part: &str, reply: Reply) {
        self.routes
            .lock()
            .expect("lock")
            .push((part.to_string(), reply));
    }

    pub fn json(&self, part: &str, value: &serde_json::Value) {
        self.route(part, Reply::Ok(value.to_string().into_bytes()));
    }

    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().expect("lock").clone()
    }
}

impl Transport for FakeTransport {
    fn get(&self, url: &str, _max: u64, out: &mut dyn Write) -> Result<(), ModrinthError> {
        self.requests.lock().expect("lock").push(url.to_string());
        let routes = self.routes.lock().expect("lock");
        let Some((_, reply)) = routes.iter().rev().find(|(part, _)| url.contains(part)) else {
            return Err(ModrinthError::NotFound);
        };
        match reply {
            Reply::NotFound => Err(ModrinthError::NotFound),
            Reply::RateLimited(s) => Err(ModrinthError::RateLimited(*s)),
            Reply::Ok(body) => {
                for chunk in body.chunks(1000) {
                    out.write_all(chunk).map_err(|e| {
                        if e.kind() == std::io::ErrorKind::FileTooLarge {
                            ModrinthError::TooLarge
                        } else {
                            ModrinthError::Io(e.to_string())
                        }
                    })?;
                }
                Ok(())
            }
        }
    }
}

pub fn sha512_hex(data: &[u8]) -> String {
    hex(&Sha512::digest(data))
}

/// A Modrinth version document with one primary file.
pub fn version_json(
    id: &str,
    project: &str,
    loaders: &[&str],
    game: &str,
    filename: &str,
    url: &str,
    data: &[u8],
) -> serde_json::Value {
    json!({
        "id": id,
        "project_id": project,
        "name": format!("Version {id}"),
        "version_number": format!("1.0.{id}"),
        "version_type": "release",
        "date_published": "2025-01-01T00:00:00Z",
        "game_versions": [game],
        "loaders": loaders,
        "files": [{
            "hashes": { "sha512": sha512_hex(data), "sha1": "x" },
            "url": url,
            "filename": filename,
            "primary": true,
            "size": data.len(),
        }],
        "dependencies": [{ "project_id": "depproj1", "version_id": null, "dependency_type": "required" },
                         { "project_id": "optproj1", "version_id": null, "dependency_type": "optional" }],
    })
}

fn client() -> (Arc<FakeTransport>, Client) {
    let t = Arc::new(FakeTransport::default());
    (t.clone(), Client::new(t))
}

// --- facets ---------------------------------------------------------------

#[test]
fn loader_per_server_type() {
    assert_eq!(Loader::for_server(ServerType::Vanilla), None);
    assert_eq!(Loader::for_server(ServerType::Paper), Some(Loader::Paper));
    assert_eq!(Loader::for_server(ServerType::Fabric), Some(Loader::Fabric));
    assert_eq!(Loader::for_server(ServerType::Forge), Some(Loader::Forge));
    assert_eq!(
        Loader::for_server(ServerType::Neoforge),
        Some(Loader::NeoForge)
    );
    assert_eq!(Loader::Paper.folder(), "plugins");
    assert_eq!(Loader::Fabric.folder(), "mods");
}

fn facet_value(loader: Loader, version: &str) -> serde_json::Value {
    serde_json::from_str(&facets::mod_facets(loader, version)).expect("json")
}

#[test]
fn facets_fabric() {
    assert_eq!(
        facet_value(Loader::Fabric, "1.21.4"),
        json!([
            ["project_type:mod"],
            ["categories:fabric"],
            ["versions:1.21.4"]
        ])
    );
}

#[test]
fn facets_forge_and_neoforge() {
    assert_eq!(
        facet_value(Loader::Forge, "1.20.1")[1],
        json!(["categories:forge"])
    );
    assert_eq!(
        facet_value(Loader::NeoForge, "1.21.1")[1],
        json!(["categories:neoforge"])
    );
}

#[test]
fn facets_paper_covers_plugin_loaders() {
    assert_eq!(
        facet_value(Loader::Paper, "1.21.4"),
        json!([
            ["project_type:mod", "project_type:plugin"],
            ["categories:paper", "categories:spigot", "categories:bukkit"],
            ["versions:1.21.4"]
        ])
    );
}

#[test]
fn facets_quote_odd_versions_safely() {
    let f = facets::mod_facets(Loader::Fabric, "1.21\"],[\"x");
    let parsed: serde_json::Value = serde_json::from_str(&f).expect("still valid json");
    assert_eq!(parsed.as_array().expect("array").len(), 3);
}

#[test]
fn modpack_facets_optional_version() {
    let f: serde_json::Value = serde_json::from_str(&facets::modpack_facets(None)).expect("json");
    assert_eq!(f[0], json!(["project_type:modpack"]));
    assert_eq!(f.as_array().expect("array").len(), 3);
    let f: serde_json::Value =
        serde_json::from_str(&facets::modpack_facets(Some("1.21.4"))).expect("json");
    assert_eq!(f[3], json!(["versions:1.21.4"]));
}

// --- validation -----------------------------------------------------------

#[test]
fn download_url_allowlist() {
    assert!(
        validate_download_url("https://cdn.modrinth.com/data/P7dR8mSH/versions/x/a.jar").is_ok()
    );
    for bad in [
        "http://cdn.modrinth.com/data/a.jar",
        "https://cdn.modrinth.com.evil.com/a.jar",
        "https://evil.com/cdn.modrinth.com/a.jar",
        "https://cdn.modrinth.com@evil.com/a.jar",
        "https://evil.com@cdn.modrinth.com/a.jar",
        "https://cdn.modrinth.com:8443/a.jar",
        "https://cdn.modrinth.com\\@evil.com/a.jar",
        "https://api.modrinth.com/v2/project/x",
        "https://cdn.modrinth.com",
        "https://cdn.modrinth.com/",
        "https://cdn.modrinth.com/a b.jar",
        "https://cdn.modrinth.com/a\n.jar",
        "ftp://cdn.modrinth.com/a.jar",
        "//cdn.modrinth.com/a.jar",
        "",
    ] {
        assert!(validate_download_url(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn filename_validation() {
    for ok in [
        "fabric-api-0.119.2+1.21.4.jar",
        "EssentialsX-2.21.2.jar",
        "Some Mod [Fabric] (1.21).jar",
        "a_b.JAR",
    ] {
        assert!(validate_filename(ok).is_ok(), "{ok}");
    }
    let long = format!("{}.jar", "a".repeat(130));
    for bad in [
        "",
        ".jar",
        "mod.zip",
        "mod.jar.exe",
        "mod",
        "../mod.jar",
        "a/b.jar",
        "a\\b.jar",
        ".hidden.jar",
        " lead.jar",
        "a..b.jar",
        "mod\n.jar",
        "mod\0.jar",
        "mod;rm.jar",
        "mod$x.jar",
        "ünï.jar",
        long.as_str(),
    ] {
        assert!(validate_filename(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn id_validation() {
    for ok in ["P7dR8mSH", "fabric-api", "my_mod"] {
        assert!(validate_project_ref(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "a",
        "../x",
        "a/b",
        "a b",
        "a?b=1",
        "a%2e",
        &"x".repeat(65),
    ] {
        assert!(validate_project_ref(bad).is_err(), "{bad:?}");
    }
    assert!(validate_version_id("bQZpGIz0").is_ok());
    for bad in ["", "a-b", "a/b", "a b", "x".repeat(17).as_str()] {
        assert!(validate_version_id(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn url_encoding() {
    assert_eq!(super::url_encode("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
    assert_eq!(super::url_encode("A-z_0.9~"), "A-z_0.9~");
}

// --- cache and backoff ----------------------------------------------------

fn search_body() -> serde_json::Value {
    json!({ "hits": [{
        "project_id": "P7dR8mSH", "slug": "fabric-api", "title": "Fabric API",
        "description": "d", "downloads": 5, "author": "a", "categories": ["fabric"],
        "project_type": "mod"
    }], "offset": 0, "limit": 20, "total_hits": 1 })
}

#[tokio::test(start_paused = true)]
async fn search_is_cached_until_ttl() {
    let (t, c) = client();
    t.json("/search", &search_body());
    let first = c.search("api", "[]", 0, 20).await.expect("search");
    assert_eq!(first.hits[0].slug, "fabric-api");
    c.search("api", "[]", 0, 20).await.expect("cached");
    assert_eq!(t.requests().len(), 1);
    // Other parameters are other cache entries.
    c.search("api", "[]", 20, 20).await.expect("search");
    assert_eq!(t.requests().len(), 2);

    tokio::time::advance(SEARCH_TTL + Duration::from_secs(1)).await;
    c.search("api", "[]", 0, 20).await.expect("refetch");
    assert_eq!(t.requests().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn errors_are_not_cached() {
    let (t, c) = client();
    assert!(matches!(
        c.project("fabric-api").await,
        Err(ModrinthError::NotFound)
    ));
    t.json(
        "/project/fabric-api",
        &json!({"id":"P7dR8mSH","slug":"fabric-api","title":"Fabric API","project_type":"mod"}),
    );
    assert_eq!(
        c.project("fabric-api").await.expect("project").id,
        "P7dR8mSH"
    );
}

#[tokio::test(start_paused = true)]
async fn rate_limit_backs_off_then_recovers() {
    let (t, c) = client();
    t.route("/project/", Reply::RateLimited(30));
    assert!(matches!(
        c.project("fabric-api").await,
        Err(ModrinthError::RateLimited(30))
    ));
    let sent = t.requests().len();
    // Within the back-off window no request leaves the machine.
    assert!(matches!(
        c.project("other-mod").await,
        Err(ModrinthError::RateLimited(_))
    ));
    assert_eq!(t.requests().len(), sent);

    tokio::time::advance(Duration::from_secs(31)).await;
    t.json(
        "/project/",
        &json!({"id":"P7dR8mSH","slug":"s","title":"T","project_type":"mod"}),
    );
    c.project("other-mod").await.expect("works again");
}

#[tokio::test]
async fn invalid_ids_never_reach_the_network() {
    let (t, c) = client();
    assert!(c.project("../../etc").await.is_err());
    assert!(c.version("a/b").await.is_err());
    assert!(c.project_versions("a b", &[], None, false).await.is_err());
    assert!(t.requests().is_empty());
}

#[tokio::test]
async fn versions_url_filters_by_loader_and_game_version() {
    let (t, c) = client();
    t.json("/version?", &json!([]));
    c.project_versions("fabric-api", &["paper", "spigot"], Some("1.21.4"), false)
        .await
        .expect("versions");
    let url = &t.requests()[0];
    assert!(url.starts_with("https://api.modrinth.com/v2/project/fabric-api/version?"));
    assert!(
        url.contains("loaders=%5B%22paper%22%2C%22spigot%22%5D"),
        "{url}"
    );
    assert!(url.contains("game_versions=%5B%221.21.4%22%5D"), "{url}");
}

// --- downloads ------------------------------------------------------------

const JAR_URL: &str = "https://cdn.modrinth.com/data/P7dR8mSH/versions/abc/mod.jar";

#[test]
fn download_verifies_sha512() {
    let (t, c) = client();
    let data = b"jar bytes".to_vec();
    t.route("cdn.modrinth.com", Reply::Ok(data.clone()));
    let mut out = Vec::new();
    c.download_verified(JAR_URL, &sha512_hex(&data), 1024, &mut out)
        .expect("matches");
    assert_eq!(out, data);
}

#[test]
fn download_rejects_sha512_mismatch() {
    let (t, c) = client();
    t.route("cdn.modrinth.com", Reply::Ok(b"tampered".to_vec()));
    let mut out = Vec::new();
    let err = c
        .download_verified(JAR_URL, &sha512_hex(b"original"), 1024, &mut out)
        .expect_err("mismatch");
    assert!(matches!(err, ModrinthError::HashMismatch));
}

#[test]
fn download_rejects_bad_hash_format_foreign_host_and_size() {
    let (t, c) = client();
    t.route("modrinth.com", Reply::Ok(b"x".repeat(100)));
    let good = sha512_hex(&b"x".repeat(100));
    let mut out = Vec::new();
    assert!(matches!(
        c.download_verified(JAR_URL, "abc", 1024, &mut out),
        Err(ModrinthError::BadResponse(_))
    ));
    assert!(matches!(
        c.download_verified("https://evil.example/a.jar", &good, 1024, &mut out),
        Err(ModrinthError::UrlNotAllowed)
    ));
    assert!(matches!(
        c.download_verified(JAR_URL, &good, 50, &mut out),
        Err(ModrinthError::TooLarge)
    ));
    // Nothing was requested for the rejected URL.
    assert!(t.requests().iter().all(|u| u.contains("cdn.modrinth.com")));
}

#[test]
fn install_file_writes_only_after_verification() {
    let (t, c) = client();
    let dir = std::env::temp_dir().join(format!(
        "craftd-mr-{}",
        crate::auth::random_hex(8).expect("rnd")
    ));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let data = b"real jar".to_vec();
    let version: Version = serde_json::from_value(version_json(
        "abc",
        "P7dR8mSH",
        &["fabric"],
        "1.21.4",
        "mod-1.0.jar",
        JAR_URL,
        &data,
    ))
    .expect("version");

    // Mismatch: no file, no temp file left behind.
    t.route("cdn.modrinth.com", Reply::Ok(b"evil".to_vec()));
    let file = version.primary_file().expect("file");
    assert!(install::install_file(&c, &dir, "mods", file, false).is_err());
    let left: Vec<_> = std::fs::read_dir(dir.join("mods"))
        .expect("mods dir")
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // Match: file in place; a second install refuses to overwrite.
    t.route("cdn.modrinth.com", Reply::Ok(data.clone()));
    let sha = install::install_file(&c, &dir, "mods", file, false).expect("install");
    assert_eq!(sha, sha512_hex(&data));
    assert_eq!(
        std::fs::read(dir.join("mods/mod-1.0.jar")).expect("read"),
        data
    );
    assert!(install::install_file(&c, &dir, "mods", file, false).is_err());
    install::install_file(&c, &dir, "mods", file, true).expect("overwrite");

    install::remove_file(&dir, "mods", "mod-1.0.jar").expect("remove");
    assert!(!dir.join("mods/mod-1.0.jar").exists());
    install::remove_file(&dir, "mods", "mod-1.0.jar").expect("already gone");
    assert!(install::remove_file(&dir, "mods", "../x.jar").is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn install_refuses_symlinked_mods_folder() {
    let (t, c) = client();
    let base = std::env::temp_dir().join(format!(
        "craftd-mr-{}",
        crate::auth::random_hex(8).expect("rnd")
    ));
    let dir = base.join("server");
    let outside = base.join("outside");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::create_dir_all(&outside).expect("mkdir");
    std::os::unix::fs::symlink(&outside, dir.join("mods")).expect("symlink");
    let data = b"jar".to_vec();
    t.route("cdn.modrinth.com", Reply::Ok(data.clone()));
    let version: Version = serde_json::from_value(version_json(
        "abc",
        "P7dR8mSH",
        &["fabric"],
        "1.21.4",
        "mod.jar",
        JAR_URL,
        &data,
    ))
    .expect("version");
    let file = version.primary_file().expect("file");
    assert!(install::install_file(&c, &dir, "mods", file, false).is_err());
    assert_eq!(std::fs::read_dir(&outside).expect("read").count(), 0);
    std::fs::remove_dir_all(&base).ok();
}
