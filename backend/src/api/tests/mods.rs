//! Integration tests for the Modrinth endpoints: install, update, remove,
//! verification failures, permissions and modpack creation. Modrinth is
//! replaced by a fake transport.

use super::servers::{container_id, create_body, create_server, grant};
use super::*;
use crate::{
    auth::permissions::Permission,
    modrinth::tests::{sha512_hex, version_json, FakeTransport, Reply},
};

const CDN: &str = "https://cdn.modrinth.com/data/essx1234/versions";

struct Setup {
    env: TestEnv,
    admin: String,
    id: String,
    base: String,
}

fn project_json(id: &str, title: &str, kind: &str) -> Value {
    json!({ "id": id, "slug": title.to_lowercase(), "title": title, "project_type": kind })
}

fn fake_modrinth(t: &FakeTransport, jar: &[u8]) {
    t.json(
        "/project/essx1234",
        &project_json("essx1234", "EssentialsX", "mod"),
    );
    t.json(
        "/project/depproj1",
        &project_json("depproj1", "Vault", "mod"),
    );
    t.json(
        "/project/essx1234/version",
        &json!([version_json(
            "verA0001",
            "essx1234",
            &["paper", "spigot"],
            "1.21.4",
            "EssentialsX-1.0.jar",
            &format!("{CDN}/verA0001/EssentialsX-1.0.jar"),
            jar
        )]),
    );
    t.route("cdn.modrinth.com", Reply::Ok(jar.to_vec()));
    // No version of the dependency fits (tests that need one add it).
    t.route("/project/depproj1/version", Reply::NotFound);
}

async fn setup() -> Setup {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Survival", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    std::fs::create_dir_all(env.paths.server_dir(id.parse().expect("uuid"))).expect("mkdir");
    Setup {
        base: format!("/api/v1/servers/{id}/mods"),
        env,
        admin,
        id,
    }
}

impl Setup {
    fn dir(&self) -> std::path::PathBuf {
        self.env.paths.server_dir(self.id.parse().expect("uuid"))
    }

    async fn install(&self, body: Value) -> Response {
        Req::post(&self.base, Some(body))
            .cookie(&self.admin)
            .send(&self.env.app)
            .await
    }

    async fn actions(&self) -> Vec<String> {
        audit_actions(&self.env.app, &self.admin)
            .await
            .iter()
            .filter(|e| e["target_id"] == self.id.as_str())
            .map(|e| e["action"].as_str().expect("action").to_string())
            .collect()
    }

    async fn row_count(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM server_mods WHERE server_id = ?1")
            .bind(&self.id)
            .fetch_one(&self.env.db)
            .await
            .expect("count")
    }
}

#[tokio::test]
async fn install_update_remove_flow() {
    let s = setup().await;
    let jar = b"essentials v1".to_vec();
    fake_modrinth(&s.env.modrinth, &jar);

    // Search is filtered by loader and version and marks installed projects.
    s.env.modrinth.json(
        "/search",
        &json!({ "hits": [{ "project_id": "essx1234", "slug": "essentialsx", "title": "EssentialsX",
                 "description": "d", "downloads": 1, "author": "a", "categories": [] }],
                 "offset": 0, "limit": 20, "total_hits": 1 }),
    );
    let res = Req::get(format!("{}/search?query=ess", s.base))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = json_body(res).await;
    assert_eq!(body["hits"][0]["installed"], false);
    let url = s.env.modrinth.requests().pop().expect("request");
    for part in [
        "categories%3Apaper",
        "categories%3Aspigot",
        "versions%3A1.21.4",
        "query=ess",
    ] {
        assert!(url.contains(part), "{part} in {url}");
    }

    // Install: file in plugins/, row, audit, dependencies listed.
    let res = s.install(json!({ "project_id": "essx1234" })).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let body = json_body(res).await;
    assert_eq!(body["installed"]["filename"], "EssentialsX-1.0.jar");
    assert_eq!(body["installed"]["folder"], "plugins");
    assert_eq!(body["installed"]["sha512"], sha512_hex(&jar));
    assert_eq!(body["dependencies"][0]["project_id"], "depproj1");
    assert_eq!(body["dependencies"][0]["title"], "Vault");
    assert_eq!(body["dependencies"].as_array().expect("deps").len(), 1);
    assert_eq!(
        std::fs::read(s.dir().join("plugins/EssentialsX-1.0.jar")).expect("jar"),
        jar
    );

    // A second install is refused.
    let res = s.install(json!({ "project_id": "essx1234" })).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(error_code(res).await, "mod_already_installed");

    let res = Req::get(&s.base).cookie(&s.admin).send(&s.env.app).await;
    let list = json_body(res).await;
    assert_eq!(list["supported"], true);
    assert_eq!(list["loader"], "paper");
    assert_eq!(list["folder"], "plugins");
    assert_eq!(list["mods"][0]["project_id"], "essx1234");

    // Up to date: nothing to update.
    let res = Req::get(format!("{}/updates", s.base))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(json_body(res).await, json!([]));
    let res = Req::post(format!("{}/essx1234/update", s.base), None)
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(error_code(res).await, "mod_up_to_date");

    // A newer version appears.
    let jar2 = b"essentials v2".to_vec();
    let mut v2 = version_json(
        "verB0002",
        "essx1234",
        &["paper"],
        "1.21.4",
        "EssentialsX-2.0.jar",
        &format!("{CDN}/verB0002/EssentialsX-2.0.jar"),
        &jar2,
    );
    v2["version_number"] = json!("2.0");
    s.env
        .modrinth
        .json("/project/essx1234/version", &json!([v2]));
    s.env
        .modrinth
        .route("cdn.modrinth.com", Reply::Ok(jar2.clone()));
    // The cached list is 10 minutes old at most; the update check uses it,
    // the update itself asks again.
    let res = Req::post(format!("{}/essx1234/update", s.base), None)
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = json_body(res).await;
    assert_eq!(body["installed"]["version_number"], "2.0");
    assert!(s.dir().join("plugins/EssentialsX-2.0.jar").exists());
    assert!(!s.dir().join("plugins/EssentialsX-1.0.jar").exists());
    assert_eq!(s.row_count().await, 1);

    // Remove: file and row are gone.
    let res = Req::delete(format!("{}/essx1234", s.base))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["orphans"], json!([]));
    assert!(!s.dir().join("plugins/EssentialsX-2.0.jar").exists());
    assert_eq!(s.row_count().await, 0);
    let res = Req::delete(format!("{}/essx1234", s.base))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let actions = s.actions().await;
    for a in [
        "server.mod_install",
        "server.mod_update",
        "server.mod_remove",
    ] {
        assert!(actions.iter().any(|x| x == a), "{a}: {actions:?}");
    }
}

#[tokio::test]
async fn sha512_mismatch_installs_nothing() {
    let s = setup().await;
    fake_modrinth(&s.env.modrinth, b"expected bytes");
    s.env
        .modrinth
        .route("cdn.modrinth.com", Reply::Ok(b"tampered".to_vec()));
    let res = s.install(json!({ "project_id": "essx1234" })).await;
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(error_code(res).await, "mod_hash_mismatch");
    assert_eq!(s.row_count().await, 0);
    let left = std::fs::read_dir(s.dir().join("plugins"))
        .map(|d| d.count())
        .unwrap_or(0);
    assert_eq!(left, 0, "no jar and no temp file");
    assert!(!s.actions().await.iter().any(|a| a == "server.mod_install"));
}

#[tokio::test]
async fn foreign_download_hosts_are_refused() {
    let s = setup().await;
    fake_modrinth(&s.env.modrinth, b"jar");
    s.env.modrinth.json(
        "/project/essx1234/version",
        &json!([version_json(
            "verA0001",
            "essx1234",
            &["paper"],
            "1.21.4",
            "A.jar",
            "https://evil.example/cdn.modrinth.com/A.jar",
            b"jar"
        )]),
    );
    let res = s.install(json!({ "project_id": "essx1234" })).await;
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(error_code(res).await, "mod_url_not_allowed");
    assert!(s
        .env
        .modrinth
        .requests()
        .iter()
        .all(|u| !u.contains("evil.example")));
}

#[tokio::test]
async fn unsafe_filenames_are_refused() {
    let s = setup().await;
    fake_modrinth(&s.env.modrinth, b"jar");
    for name in ["../../evil.jar", "evil.exe", "a/b.jar"] {
        s.env.modrinth.json(
            "/project/essx1234/version",
            &json!([version_json(
                "verA0001",
                "essx1234",
                &["paper"],
                "1.21.4",
                name,
                &format!("{CDN}/verA0001/x.jar"),
                b"jar"
            )]),
        );
        let res = s.install(json!({ "project_id": "essx1234" })).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{name}");
        assert_eq!(error_code(res).await, "unsafe_filename");
    }
    assert!(!s.dir().join("evil.jar").exists());
    assert_eq!(s.row_count().await, 0);
}

#[tokio::test]
async fn invalid_ids_and_incompatible_versions() {
    let s = setup().await;
    fake_modrinth(&s.env.modrinth, b"jar");
    let res = s.install(json!({ "project_id": "../../etc" })).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    // A project that is not a mod or plugin.
    s.env.modrinth.json(
        "/project/packproj",
        &project_json("packproj", "Pack", "modpack"),
    );
    let res = s.install(json!({ "project_id": "packproj" })).await;
    assert_eq!(error_code(res).await, "not_a_mod");
    // A version for another loader is rejected even if asked for by id.
    s.env.modrinth.json(
        "/version/fabricVer",
        &version_json(
            "fabricVer",
            "essx1234",
            &["fabric"],
            "1.21.4",
            "F.jar",
            &format!("{CDN}/fabricVer/F.jar"),
            b"jar",
        ),
    );
    let res = s
        .install(json!({ "project_id": "essx1234", "version_id": "fabricVer" }))
        .await;
    assert_eq!(error_code(res).await, "incompatible_version");
    // Nothing fits at all.
    s.env.modrinth.json("/project/essx1234/version", &json!([]));
    let res = s.install(json!({ "project_id": "essx1234" })).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(error_code(res).await, "no_compatible_version");
}

#[tokio::test]
async fn rate_limit_is_reported() {
    let s = setup().await;
    s.env.modrinth.route("/search", Reply::RateLimited(42));
    let res = Req::get(format!("{}/search?query=x", s.base))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error_code(res).await, "modrinth_rate_limited");
    s.env.modrinth.route("/project/", Reply::NotFound);
    let res = s.install(json!({ "project_id": "essx1234" })).await;
    assert_eq!(
        res.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "still backing off"
    );
}

#[tokio::test]
async fn vanilla_servers_have_no_mod_support() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let mut body = create_body("Vanilla", 25571);
    body["type"] = json!("VANILLA");
    let res = Req::post("/api/v1/servers", Some(body))
        .cookie(&admin)
        .send(&env.app)
        .await;
    let id = json_body(res).await["id"].as_str().expect("id").to_string();
    let base = format!("/api/v1/servers/{id}/mods");

    let res = Req::get(&base).cookie(&admin).send(&env.app).await;
    let body = json_body(res).await;
    assert_eq!(body["supported"], false);
    assert_eq!(body["mods"], json!([]));
    let res = Req::get(format!("{base}/search?query=x"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error_code(res).await, "no_mod_support");
    assert!(env.modrinth.requests().is_empty());
}

#[tokio::test]
async fn fabric_search_uses_fabric_facets_and_mods_folder() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let mut body = create_body("Modded", 25572);
    body["type"] = json!("FABRIC");
    let res = Req::post("/api/v1/servers", Some(body))
        .cookie(&admin)
        .send(&env.app)
        .await;
    let id = json_body(res).await["id"].as_str().expect("id").to_string();
    env.modrinth.json(
        "/search",
        &json!({"hits": [], "offset": 0, "limit": 20, "total_hits": 0}),
    );
    let res = Req::get(format!("/api/v1/servers/{id}/mods/search"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let url = env.modrinth.requests().pop().expect("request");
    assert!(
        url.contains("categories%3Afabric") && !url.contains("paper"),
        "{url}"
    );
    let res = Req::get(format!("/api/v1/servers/{id}/mods"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(json_body(res).await["folder"], "mods");
}

#[tokio::test]
async fn permissions_are_enforced() {
    let s = setup().await;
    fake_modrinth(&s.env.modrinth, b"jar");
    let jar_installed = s.install(json!({ "project_id": "essx1234" })).await;
    assert_eq!(jar_installed.status(), StatusCode::CREATED);
    let moderator = create_user(&s.env.app, &s.admin, "mod1", "moderator").await;
    let cookie = login_cookie(&s.env.app, "mod1").await;
    grant(
        &s.env,
        moderator,
        &s.id,
        &[Permission::View, Permission::Console],
    )
    .await;

    let denied = Req::put(
        format!("{}/automatic", s.base),
        Some(json!({"enabled":true})),
    )
    .cookie(&cookie)
    .send(&s.env.app)
    .await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    // Viewing what is installed is allowed ...
    let res = Req::get(&s.base).cookie(&cookie).send(&s.env.app).await;
    assert_eq!(res.status(), StatusCode::OK);
    // ... everything else needs `settings`.
    let before = s.env.modrinth.requests().len();
    let res = Req::get(format!("{}/search?query=x", s.base))
        .cookie(&cookie)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = Req::get(format!("{}/updates", s.base))
        .cookie(&cookie)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = Req::post(&s.base, Some(json!({ "project_id": "essx1234" })))
        .cookie(&cookie)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = Req::post(format!("{}/essx1234/update", s.base), None)
        .cookie(&cookie)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = Req::delete(format!("{}/essx1234", s.base))
        .cookie(&cookie)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        s.env.modrinth.requests().len(),
        before,
        "no Modrinth traffic when denied"
    );
    assert_eq!(s.row_count().await, 1);

    // Without any access the server does not even exist for the user.
    create_user(&s.env.app, &s.admin, "stranger", "viewer").await;
    let stranger = login_cookie(&s.env.app, "stranger").await;
    let res = Req::get(&s.base).cookie(&stranger).send(&s.env.app).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let res = Req::get(&s.base).send(&s.env.app).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // Modpack lookups are admin only.
    let res = Req::get("/api/v1/modrinth/modpacks")
        .cookie(&cookie)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = Req::get("/api/v1/modrinth/modpacks/packproj/versions")
        .cookie(&cookie)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn modpack_server_creation() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    env.modrinth.json(
        "/project/packproj",
        &project_json("packproj", "Cool Pack", "modpack"),
    );
    env.modrinth.json(
        "/version/packVer1",
        &version_json(
            "packVer1",
            "packproj",
            &["fabric"],
            "1.21.1",
            "pack.mrpack",
            "https://cdn.modrinth.com/data/packproj/versions/packVer1/pack.mrpack",
            b"x",
        ),
    );
    env.modrinth.json(
        "/project/packproj/version",
        &json!([
            version_json(
                "packVer1",
                "packproj",
                &["fabric"],
                "1.21.1",
                "pack.mrpack",
                "https://cdn.modrinth.com/data/packproj/versions/packVer1/pack.mrpack",
                b"x"
            ),
            version_json(
                "quiltVer",
                "packproj",
                &["quilt"],
                "1.21.1",
                "q.mrpack",
                "https://cdn.modrinth.com/data/packproj/versions/quiltVer/q.mrpack",
                b"x"
            )
        ]),
    );
    env.modrinth.json(
        "/search",
        &json!({"hits": [], "offset": 0, "limit": 20, "total_hits": 0}),
    );

    // Dialog lookups.
    let res = Req::get("/api/v1/modrinth/modpacks?query=cool&game_version=1.21.1")
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let url = env.modrinth.requests().pop().expect("request");
    assert!(
        url.contains("project_type%3Amodpack") && url.contains("versions%3A1.21.1"),
        "{url}"
    );
    let res = Req::get("/api/v1/modrinth/modpacks/packproj/versions")
        .cookie(&admin)
        .send(&env.app)
        .await;
    let versions = json_body(res).await;
    // Only versions with a supported loader are offered.
    assert_eq!(versions.as_array().expect("versions").len(), 1);
    assert_eq!(versions[0]["id"], "packVer1");

    // The pack decides type and version; what the client sent is ignored.
    let mut body = create_body("Pack Server", 25573);
    body["modpack"] = json!({ "project_id": "packproj", "version_id": "packVer1" });
    let res = Req::post("/api/v1/servers", Some(body))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let server = json_body(res).await;
    assert_eq!(server["type"], "FABRIC");
    assert_eq!(server["version"], "1.21.1");
    let id = server["id"].as_str().expect("id").to_string();
    super::servers::wait_for_status(&env, &admin, &id, "stopped").await;
    let container = container_id(&env, &id).await;
    let vars = env.docker.env(&container);
    for var in [
        "TYPE=MODRINTH",
        "MODRINTH_MODPACK=packproj",
        "MODRINTH_VERSION=packVer1",
        "VERSION=1.21.1",
    ] {
        assert!(vars.iter().any(|v| v == var), "{var}: {vars:?}");
    }
    let res = Req::get(format!("/api/v1/servers/{id}/mods"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(json_body(res).await["modpack"]["title"], "Cool Pack");

    // Bad selections never create a server.
    for (project, version, code) in [
        ("../x", "packVer1", "invalid_modrinth_input"),
        ("packproj", "bad/id", "invalid_modrinth_input"),
        ("packproj", "quiltVer", "unsupported_modpack_loader"),
    ] {
        env.modrinth.json(
            "/version/quiltVer",
            &version_json(
                "quiltVer",
                "packproj",
                &["quilt"],
                "1.21.1",
                "q.mrpack",
                "https://cdn.modrinth.com/data/packproj/versions/quiltVer/q.mrpack",
                b"x",
            ),
        );
        let mut body = create_body("Other", 25574);
        body["modpack"] = json!({ "project_id": project, "version_id": version });
        let res = Req::post("/api/v1/servers", Some(body))
            .cookie(&admin)
            .send(&env.app)
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{project} {version}");
        assert_eq!(error_code(res).await, code);
    }
    // A non-modpack project is refused.
    env.modrinth
        .json("/project/modproj1", &project_json("modproj1", "Mod", "mod"));
    let mut body = create_body("Other", 25574);
    body["modpack"] = json!({ "project_id": "modproj1", "version_id": "packVer1" });
    let res = Req::post("/api/v1/servers", Some(body))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(error_code(res).await, "not_a_modpack");
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM servers")
        .fetch_one(&env.db)
        .await
        .expect("count");
    assert_eq!(count, 1);
}

#[tokio::test]
async fn automatic_is_opt_in_and_persisted() {
    let s = setup().await;
    for enabled in [false, true, false] {
        let response = Req::put(
            format!("{}/automatic", s.base),
            Some(json!({"enabled":enabled})),
        )
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM automatic_mod_updates WHERE server_id=?")
                .bind(&s.id)
                .fetch_one(&s.env.db)
                .await
                .unwrap();
        assert_eq!(count, i64::from(enabled));
    }
    assert!(s
        .actions()
        .await
        .contains(&"server.mod_automatic".to_string()));
}

#[tokio::test]
async fn automatic_installs_a_newer_release_once() {
    let s = setup().await;
    let fake = &s.env.modrinth;
    fake_modrinth(fake, b"old");
    let old = version_json(
        "verA0001",
        "essx1234",
        &["paper"],
        "1.21.4",
        "old.jar",
        &format!("{CDN}/verA0001/old.jar"),
        b"old",
    );
    fake.json("/version/verA0001", &old);
    let response = s
        .install(json!({"project_id":"essx1234","version_id":"verA0001"}))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let mut new = version_json(
        "verB0002",
        "essx1234",
        &["paper"],
        "1.21.4",
        "new.jar",
        &format!("{CDN}/verB0002/new.jar"),
        b"new",
    );
    new["date_published"] = json!("2026-01-01T00:00:00Z");
    new["dependencies"] = json!([]);
    fake.json("/project/essx1234/version", &json!([new]));
    fake.route("cdn.modrinth.com", Reply::Ok(b"new".to_vec()));
    let response = Req::put(
        format!("{}/automatic", s.base),
        Some(json!({"enabled":true})),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let uid: i64 = sqlx::query_scalar("SELECT user_id FROM automatic_mod_updates")
        .fetch_one(&s.env.db)
        .await
        .unwrap();
    for _ in 0..2 {
        crate::api::mods::run_due(&s.env.state, s.id.parse().unwrap(), uid)
            .await
            .unwrap();
    }
    assert_eq!(
        std::fs::read(s.dir().join("plugins/new.jar")).unwrap(),
        b"new"
    );
    assert!(!s.dir().join("plugins/old.jar").exists());
    assert_eq!(
        s.actions()
            .await
            .iter()
            .filter(|a| a.as_str() == "server.mod_update")
            .count(),
        1
    );

    let response = Req::post(format!("{}/essx1234/rollback", s.base), None)
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        std::fs::read(s.dir().join("plugins/old.jar")).unwrap(),
        b"old"
    );
    assert!(!s.dir().join("plugins/new.jar").exists());
    let list = json_body(Req::get(&s.base).cookie(&s.admin).send(&s.env.app).await).await;
    assert_eq!(list["automatic"], false);
    assert_eq!(list["mods"][0]["version_id"], "verA0001");
}

// --- Required dependencies --------------------------------------------------

const VAULT: &[u8] = b"vault v1";

/// Modrinth knows a compatible version of the dependency (Vault).
fn fake_dependency(s: &Setup) {
    s.env.modrinth.json(
        "/project/depproj1/version",
        &json!([version_json(
            "verD0001",
            "depproj1",
            &["paper"],
            "1.21.4",
            "Vault-1.0.jar",
            "https://cdn.modrinth.com/data/depproj1/versions/verD0001/Vault-1.0.jar",
            VAULT
        )]),
    );
    s.env
        .modrinth
        .route("Vault-1.0.jar", Reply::Ok(VAULT.to_vec()));
}

async fn post(s: &Setup, path: &str) -> Response {
    Req::post(format!("{}{path}", s.base), None)
        .cookie(&s.admin)
        .send(&s.env.app)
        .await
}

#[tokio::test]
async fn required_dependencies_are_installed_with_the_mod() {
    let s = setup().await;
    let jar = b"essentials v1".to_vec();
    fake_modrinth(&s.env.modrinth, &jar);
    fake_dependency(&s);

    let res = s.install(json!({ "project_id": "essx1234" })).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let body = json_body(res).await;
    assert_eq!(body["auto_installed"][0]["project_id"], "depproj1");
    assert_eq!(body["auto_installed"][0]["auto_installed"], true);
    assert_eq!(body["auto_installed"][0]["sha512"], sha512_hex(VAULT));
    assert_eq!(body["dependencies"][0]["installed"], true);
    assert_eq!(body["unresolved"], json!([]));
    // Optional dependencies are listed, not installed.
    assert_eq!(body["optional_dependencies"][0]["project_id"], "optproj1");
    assert_eq!(body["optional_dependencies"][0]["installed"], false);
    assert_eq!(s.row_count().await, 2);
    assert_eq!(
        std::fs::read(s.dir().join("plugins/Vault-1.0.jar")).expect("jar"),
        VAULT
    );
    let list = json_body(Req::get(&s.base).cookie(&s.admin).send(&s.env.app).await).await;
    let flags: Vec<(&str, bool)> = list["mods"]
        .as_array()
        .expect("mods")
        .iter()
        .map(|m| {
            (
                m["project_id"].as_str().expect("id"),
                m["auto_installed"].as_bool().expect("flag"),
            )
        })
        .collect();
    assert!(flags.contains(&("essx1234", false)) && flags.contains(&("depproj1", true)));
    assert!(
        s.actions()
            .await
            .iter()
            .filter(|a| *a == "server.mod_install")
            .count()
            >= 2
    );

    // Removing the project offers its dependency; nothing is removed yet.
    let res = Req::delete(format!("{}/essx1234", s.base))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let orphans = json_body(res).await["orphans"].clone();
    assert_eq!(orphans[0]["project_id"], "depproj1");
    assert_eq!(orphans[0]["title"], "Vault");
    assert!(s.dir().join("plugins/Vault-1.0.jar").exists());

    let res = post(&s, "/remove-orphans").await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await[0]["project_id"], "depproj1");
    assert!(!s.dir().join("plugins/Vault-1.0.jar").exists());
    assert_eq!(s.row_count().await, 0);
}

#[tokio::test]
async fn dependencies_in_use_are_not_orphans() {
    let s = setup().await;
    let jar = b"essentials v1".to_vec();
    fake_modrinth(&s.env.modrinth, &jar);
    fake_dependency(&s);
    assert_eq!(
        s.install(json!({ "project_id": "essx1234" }))
            .await
            .status(),
        StatusCode::CREATED
    );
    // Vault was installed by craftd, but a user wants it as well: it is
    // still needed by EssentialsX until that goes.
    let res = post(&s, "/remove-orphans").await;
    assert_eq!(json_body(res).await, json!([]));
    assert_eq!(s.row_count().await, 2);
}

#[tokio::test]
async fn a_failed_install_removes_the_dependencies_again() {
    let s = setup().await;
    let jar = b"essentials v1".to_vec();
    fake_modrinth(&s.env.modrinth, &jar);
    fake_dependency(&s);
    // The mod's own download does not match its checksum.
    s.env
        .modrinth
        .route("EssentialsX-1.0.jar", Reply::Ok(b"tampered".to_vec()));
    let res = s.install(json!({ "project_id": "essx1234" })).await;
    assert_eq!(error_code(res).await, "mod_hash_mismatch");
    assert_eq!(s.row_count().await, 0);
    assert!(!s.dir().join("plugins/Vault-1.0.jar").exists());
    assert!(!s.dir().join("plugins/EssentialsX-1.0.jar").exists());
}

#[tokio::test]
async fn a_dependency_with_a_bad_checksum_is_refused_like_any_download() {
    let s = setup().await;
    let jar = b"essentials v1".to_vec();
    fake_modrinth(&s.env.modrinth, &jar);
    fake_dependency(&s);
    s.env
        .modrinth
        .route("Vault-1.0.jar", Reply::Ok(b"tampered".to_vec()));
    let res = s.install(json!({ "project_id": "essx1234" })).await;
    assert_eq!(error_code(res).await, "mod_hash_mismatch");
    assert_eq!(s.row_count().await, 0);
    assert!(!s.dir().join("plugins/EssentialsX-1.0.jar").exists());
}

#[tokio::test]
async fn unresolvable_dependencies_are_reported_not_fatal_and_can_be_checked_later() {
    let s = setup().await;
    let jar = b"essentials v1".to_vec();
    fake_modrinth(&s.env.modrinth, &jar);
    // Modrinth has no version of Vault for this server (yet).
    let res = s.install(json!({ "project_id": "essx1234" })).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let body = json_body(res).await;
    assert_eq!(body["unresolved"][0]["project_id"], "depproj1");
    assert_eq!(body["unresolved"][0]["reason"], "modrinth_not_found");
    assert_eq!(body["dependencies"][0]["installed"], false);
    assert_eq!(s.row_count().await, 1);

    // Later it exists: the check installs it for the installed mod.
    s.env.modrinth.json(
        "/version/verA0001",
        &version_json(
            "verA0001",
            "essx1234",
            &["paper", "spigot"],
            "1.21.4",
            "EssentialsX-1.0.jar",
            &format!("{CDN}/verA0001/EssentialsX-1.0.jar"),
            &jar,
        ),
    );
    fake_dependency(&s);
    let res = post(&s, "/check-dependencies").await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = json_body(res).await;
    assert_eq!(body["installed"][0]["project_id"], "depproj1");
    assert_eq!(body["unresolved"], json!([]));
    assert_eq!(body["checked"], 1);
    assert!(s.dir().join("plugins/Vault-1.0.jar").exists());

    // Nothing is missing any more, and the dependency is in use.
    let res = post(&s, "/check-dependencies").await;
    assert_eq!(json_body(res).await["installed"], json!([]));
    assert_eq!(
        json_body(post(&s, "/remove-orphans").await).await,
        json!([])
    );
}

#[tokio::test]
async fn dependency_endpoints_need_the_settings_permission() {
    let s = setup().await;
    let viewer_id = create_user(&s.env.app, &s.admin, "viewer", "viewer").await;
    grant(&s.env, viewer_id, &s.id, &[Permission::View]).await;
    let viewer = login_cookie(&s.env.app, "viewer").await;
    for path in ["/check-dependencies", "/remove-orphans"] {
        let res = Req::post(format!("{}{path}", s.base), None)
            .cookie(&viewer)
            .send(&s.env.app)
            .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{path}");
    }
}
