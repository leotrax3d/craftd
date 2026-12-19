//! Integration tests for setup, login, sessions, CSRF protection, user
//! management and the audit log.

use std::net::SocketAddr;

use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    response::Response,
    Router,
};
use serde_json::{json, Value};
use tower::ServiceExt;

mod autostart;
mod backups;
mod console;
mod files;
mod live;
mod management;
mod mods;
mod onboarding;
mod permissions;
mod players;
mod properties;
mod schedules;
mod servers;
mod stats;
mod totp;
mod update;

use crate::{
    auth::{
        limiter::{ACCOUNT_MAX_FAILURES, IP_MAX_ATTEMPTS},
        store::HashedStore,
        totp::SecretBox,
    },
    db,
    state::AppState,
};

/// Upload limit in tests (small, to test the limit cheaply).
const TEST_MAX_UPLOAD: u64 = 64 * 1024;
const HOST: &str = "craftd.test";
const ORIGIN: &str = "http://craftd.test";
const ADMIN: &str = "admin";
const PASSWORD: &str = "correct horse battery";

async fn test_app() -> Router {
    test_env().await.app
}

/// The app plus direct access to its database and fake Docker daemon.
struct TestEnv {
    app: Router,
    db: sqlx::SqlitePool,
    docker: std::sync::Arc<crate::docker::fake::FakeDocker>,
    paths: crate::config::ServerPaths,
    manifest: std::sync::Arc<FakeManifest>,
    state: crate::state::SharedState,
    modrinth: std::sync::Arc<crate::modrinth::tests::FakeTransport>,
    releases: std::sync::Arc<crate::update::FakeReleases>,
}

/// Mojang profile stand-in: every name exists except `Nobody`; the UUID is
/// made from the name.
struct FakeProfiles;

#[async_trait::async_trait]
impl crate::players::mojang::ProfileSource for FakeProfiles {
    async fn fetch(
        &self,
        name: &str,
    ) -> Result<Option<crate::players::mojang::Profile>, crate::players::mojang::ProfileError> {
        let mut bytes = [0u8; 16];
        for (b, c) in bytes.iter_mut().zip(name.bytes()) {
            *b = c;
        }
        Ok((name != "Nobody").then(|| crate::players::mojang::Profile {
            uuid: uuid::Uuid::from_bytes(bytes),
            name: name.to_string(),
        }))
    }
}

/// Mojang manifest stand-in: serves a fixed document, or fails if unset.
struct FakeManifest {
    body: std::sync::Mutex<Option<String>>,
    fetches: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl crate::minecraft::versions::ManifestSource for FakeManifest {
    async fn fetch(&self) -> Result<String, crate::minecraft::versions::VersionsError> {
        self.fetches
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.body
            .lock()
            .expect("lock")
            .clone()
            .ok_or_else(|| crate::minecraft::versions::VersionsError::Fetch("down".to_string()))
    }
}

async fn test_env() -> TestEnv {
    let db = db::connect_memory().await.expect("db");
    let store = HashedStore::new(db.clone()).expect("store");
    let docker = std::sync::Arc::new(crate::docker::fake::FakeDocker::default());
    let dir = std::env::temp_dir().join(format!(
        "craftd-test-{}",
        crate::auth::random_hex(8).expect("rnd")
    ));
    let paths = crate::config::ServerPaths {
        data_dir: dir.clone(),
        host_data_dir: dir.clone(),
        backup_dir: dir.join("backups"),
        backup_dir_from_env: false,
    };
    let manifest = std::sync::Arc::new(FakeManifest {
        body: std::sync::Mutex::new(Some(MANIFEST.to_string())),
        fetches: std::sync::atomic::AtomicUsize::new(0),
    });
    let modrinth = std::sync::Arc::new(crate::modrinth::tests::FakeTransport::default());
    let releases = std::sync::Arc::new(crate::update::FakeReleases::new("v1.1.0"));
    let state = AppState::new(
        db.clone(),
        None,
        SecretBox::random(),
        docker.clone(),
        paths.clone(),
        manifest.clone(),
        std::sync::Arc::new(FakeProfiles),
        TEST_MAX_UPLOAD,
        Default::default(),
        modrinth.clone(),
        releases.clone(),
    )
    .expect("state");
    TestEnv {
        app: crate::app(state.clone(), store),
        state,
        db,
        docker,
        paths,
        manifest,
        modrinth,
        releases,
    }
}

const MANIFEST: &str = r#"{
    "latest": {"release": "1.21.4", "snapshot": "25w02a"},
    "versions": [
        {"id": "25w02a", "type": "snapshot", "releaseTime": "2025-01-08T12:00:00+00:00"},
        {"id": "1.21.4", "type": "release", "releaseTime": "2024-12-03T10:12:57+00:00"},
        {"id": "1.20.1", "type": "release", "releaseTime": "2023-06-12T10:00:00+00:00"},
        {"id": "1.RV-Pre1", "type": "snapshot", "releaseTime": "2016-03-31T10:00:00+00:00"},
        {"id": "b1.7.3", "type": "old_beta", "releaseTime": "2011-07-08T00:00:00+00:00"}
    ]
}"#;

struct Req {
    method: &'static str,
    path: String,
    body: Option<Value>,
    cookie: Option<String>,
    origin: Option<&'static str>,
    ip: [u8; 4],
}

impl Req {
    fn get(path: impl Into<String>) -> Self {
        Self {
            method: "GET",
            path: path.into(),
            body: None,
            cookie: None,
            origin: None,
            ip: [10, 0, 0, 1],
        }
    }

    fn post(path: impl Into<String>, body: Option<Value>) -> Self {
        Self {
            method: "POST",
            body,
            origin: Some(ORIGIN),
            ..Self::get(path)
        }
    }

    fn put(path: impl Into<String>, body: Option<Value>) -> Self {
        Self {
            method: "PUT",
            ..Self::post(path, body)
        }
    }

    fn delete(path: impl Into<String>) -> Self {
        Self {
            method: "DELETE",
            ..Self::post(path, None)
        }
    }

    fn cookie(mut self, cookie: &str) -> Self {
        self.cookie = Some(cookie.to_string());
        self
    }

    fn ip(mut self, ip: [u8; 4]) -> Self {
        self.ip = ip;
        self
    }

    async fn send(self, app: &Router) -> Response {
        let mut b = Request::builder()
            .method(self.method)
            .uri(&self.path)
            .header(header::HOST, HOST)
            .extension(ConnectInfo(SocketAddr::from((self.ip, 40000))));
        if let Some(origin) = self.origin {
            b = b.header(header::ORIGIN, origin);
        }
        if let Some(cookie) = self.cookie {
            b = b.header(header::COOKIE, cookie);
        }
        let body = match self.body {
            Some(v) => {
                b = b.header(header::CONTENT_TYPE, "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };
        app.clone()
            .oneshot(b.body(body).expect("request"))
            .await
            .expect("response")
    }
}

async fn json_body(res: Response) -> Value {
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .expect("body");
    serde_json::from_slice(&bytes).expect("json")
}

async fn error_code(res: Response) -> String {
    json_body(res).await["error"]["code"]
        .as_str()
        .expect("error code")
        .to_string()
}

/// `name=value` part of the `Set-Cookie` header.
fn session_cookie(res: &Response) -> String {
    let set = res
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie");
    set.split(';').next().expect("cookie pair").to_string()
}

fn credentials(username: &str, password: &str) -> Option<Value> {
    Some(json!({ "username": username, "password": password }))
}

async fn setup_admin(app: &Router) -> String {
    let res = Req::post("/api/v1/setup", credentials(ADMIN, PASSWORD))
        .send(app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    session_cookie(&res)
}

async fn login(app: &Router, username: &str, password: &str, ip: [u8; 4]) -> Response {
    Req::post("/api/v1/auth/login", credentials(username, password))
        .ip(ip)
        .send(app)
        .await
}

#[tokio::test]
async fn health_is_public() {
    let app = test_app().await;
    let res = Req::get("/api/v1/health").send(&app).await;
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn setup_creates_admin_and_logs_in() {
    let app = test_app().await;
    let res = Req::get("/api/v1/setup").send(&app).await;
    assert_eq!(json_body(res).await["needs_setup"], true);

    let res = Req::post("/api/v1/setup", credentials(ADMIN, PASSWORD))
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let set_cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie")
        .to_string();
    for attr in ["HttpOnly", "SameSite=Strict", "Secure", "Max-Age="] {
        assert!(set_cookie.contains(attr), "missing {attr}");
    }
    let cookie = session_cookie(&res);
    let user = json_body(res).await;
    assert_eq!(user["username"], ADMIN);
    assert_eq!(user["role"], "admin");
    assert!(user.get("password_hash").is_none());

    let res = Req::get("/api/v1/setup").send(&app).await;
    assert_eq!(json_body(res).await["needs_setup"], false);

    let res = Req::get("/api/v1/auth/me").cookie(&cookie).send(&app).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["username"], ADMIN);
}

#[tokio::test]
async fn setup_refused_when_user_exists() {
    let app = test_app().await;
    setup_admin(&app).await;
    let res = Req::post("/api/v1/setup", credentials("intruder", PASSWORD))
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(error_code(res).await, "setup_completed");
    let res = login(&app, "intruder", PASSWORD, [10, 0, 0, 1]).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn concurrent_setup_creates_one_admin() {
    let app = test_app().await;
    let a = Req::post("/api/v1/setup", credentials("first", PASSWORD)).send(&app);
    let b = Req::post("/api/v1/setup", credentials("second", PASSWORD)).send(&app);
    let (a, b) = tokio::join!(a, b);
    let mut statuses = [a.status(), b.status()];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
}

#[tokio::test]
async fn setup_validates_input() {
    let app = test_app().await;
    let res = Req::post("/api/v1/setup", credentials(ADMIN, "short"))
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error_code(res).await, "invalid_password");
    let res = Req::post("/api/v1/setup", credentials("no spaces", PASSWORD))
        .send(&app)
        .await;
    assert_eq!(error_code(res).await, "invalid_username");
    let res = Req::post("/api/v1/setup", Some(json!({ "username": ADMIN })))
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error_code(res).await, "invalid_body");
}

#[tokio::test]
async fn login_ok_and_logout() {
    let app = test_app().await;
    setup_admin(&app).await;

    // Usernames are case-insensitive.
    let res = login(&app, "ADMIN", PASSWORD, [10, 0, 0, 1]).await;
    assert_eq!(res.status(), StatusCode::OK);
    let cookie = session_cookie(&res);
    let body = json_body(res).await;
    assert_eq!(body["status"], "ok");
    assert_eq!(body["user"]["role"], "admin");

    let res = Req::get("/api/v1/auth/me").cookie(&cookie).send(&app).await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = Req::post("/api/v1/auth/logout", None)
        .cookie(&cookie)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let cleared = res
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie");
    assert!(cleared.contains("Max-Age=0"));

    // The session is gone server-side, not just in the browser.
    let res = Req::get("/api/v1/auth/me").cookie(&cookie).send(&app).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn wrong_password_and_unknown_user_look_the_same() {
    let app = test_app().await;
    setup_admin(&app).await;

    let wrong = login(&app, ADMIN, "wrong password!", [10, 0, 0, 1]).await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    assert!(wrong.headers().get(header::SET_COOKIE).is_none());
    let unknown = login(&app, "nobody", "wrong password!", [10, 0, 0, 1]).await;
    assert_eq!(unknown.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(json_body(wrong).await, json_body(unknown).await);
}

#[tokio::test]
async fn account_locked_after_repeated_failures() {
    let app = test_app().await;
    setup_admin(&app).await;

    // Failures from different IPs still lock the account.
    for i in 0..ACCOUNT_MAX_FAILURES {
        let res = login(&app, ADMIN, "wrong password!", [10, 0, 1, i as u8]).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
    // Even the correct password is refused while locked.
    let res = login(&app, ADMIN, PASSWORD, [10, 0, 2, 1]).await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(res.headers().get(header::RETRY_AFTER).is_some());
    assert_eq!(error_code(res).await, "too_many_attempts");

    // Unknown usernames lock the same way, so lockout reveals nothing.
    for i in 0..ACCOUNT_MAX_FAILURES {
        login(&app, "ghost", "wrong password!", [10, 0, 3, i as u8]).await;
    }
    let res = login(&app, "ghost", "wrong password!", [10, 0, 4, 1]).await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn login_rate_limited_per_ip() {
    let app = test_app().await;
    setup_admin(&app).await;
    let ip = [192, 168, 1, 50];
    let usernames = ["u0", "u1", "u2", "u3", "u4", "u5", "u6", "u7", "u8", "u9"];
    for i in 0..IP_MAX_ATTEMPTS as usize {
        let res = login(&app, usernames[i % usernames.len()], "wrong password!", ip).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
    let res = login(&app, ADMIN, PASSWORD, ip).await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    // Other clients are unaffected.
    let res = login(&app, ADMIN, PASSWORD, [192, 168, 1, 51]).await;
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn access_without_session_is_rejected() {
    let app = test_app().await;
    setup_admin(&app).await;

    let res = Req::get("/api/v1/auth/me").send(&app).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(error_code(res).await, "unauthorized");

    let forged = "__Host-craftd_session=AAAAAAAAAAAAAAAAAAAAAA";
    let res = Req::get("/api/v1/auth/me").cookie(forged).send(&app).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let res = Req::post("/api/v1/auth/logout", None).send(&app).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn state_changing_requests_require_matching_origin() {
    let app = test_app().await;
    let cookie = setup_admin(&app).await;

    let mut req = Req::post("/api/v1/auth/login", credentials(ADMIN, PASSWORD));
    req.origin = None;
    let res = req.send(&app).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert_eq!(error_code(res).await, "origin_mismatch");

    let mut req = Req::post("/api/v1/auth/logout", None).cookie(&cookie);
    req.origin = Some("https://evil.example");
    let res = req.send(&app).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // The session survived the forged logout.
    let res = Req::get("/api/v1/auth/me").cookie(&cookie).send(&app).await;
    assert_eq!(res.status(), StatusCode::OK);
}

// --- User management and audit log ---------------------------------------

/// Creates a user as admin and returns its id.
async fn create_user(app: &Router, admin: &str, username: &str, role: &str) -> i64 {
    let res = Req::post(
        "/api/v1/users",
        Some(json!({ "username": username, "password": PASSWORD, "role": role })),
    )
    .cookie(admin)
    .send(app)
    .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    json_body(res).await["id"].as_i64().expect("id")
}

async fn login_cookie(app: &Router, username: &str) -> String {
    let res = login(app, username, PASSWORD, [10, 0, 9, 1]).await;
    assert_eq!(res.status(), StatusCode::OK);
    session_cookie(&res)
}

async fn audit_actions(app: &Router, admin: &str) -> Vec<Value> {
    let res = Req::get("/api/v1/audit?per_page=200")
        .cookie(admin)
        .send(app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    json_body(res).await["entries"]
        .as_array()
        .expect("entries")
        .clone()
}

#[tokio::test]
async fn admin_manages_users() {
    let app = test_app().await;
    let admin = setup_admin(&app).await;
    let bob = create_user(&app, &admin, "bob", "viewer").await;

    // Usernames are unique, case-insensitively.
    let res = Req::post(
        "/api/v1/users",
        Some(json!({ "username": "BOB", "password": PASSWORD, "role": "viewer" })),
    )
    .cookie(&admin)
    .send(&app)
    .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(error_code(res).await, "username_taken");

    let res = Req::post(
        "/api/v1/users",
        Some(json!({ "username": "eve", "password": PASSWORD, "role": "root" })),
    )
    .cookie(&admin)
    .send(&app)
    .await;
    assert_eq!(error_code(res).await, "invalid_body");

    let res = Req::get("/api/v1/users").cookie(&admin).send(&app).await;
    let users = json_body(res).await;
    let names: Vec<_> = users
        .as_array()
        .expect("list")
        .iter()
        .map(|u| u["username"].as_str().expect("name").to_string())
        .collect();
    assert_eq!(names, ["admin", "bob"]);
    assert!(users[1].get("password_hash").is_none());

    let res = Req::put(
        format!("/api/v1/users/{bob}/role"),
        Some(json!({ "role": "moderator" })),
    )
    .cookie(&admin)
    .send(&app)
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["role"], "moderator");

    let res = Req::delete(format!("/api/v1/users/{bob}"))
        .cookie(&admin)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = Req::delete(format!("/api/v1/users/{bob}"))
        .cookie(&admin)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(error_code(res).await, "user_not_found");

    let res = Req::delete("/api/v1/users/abc")
        .cookie(&admin)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error_code(res).await, "invalid_path");
}

#[tokio::test]
async fn non_admins_are_denied_user_management() {
    let app = test_app().await;
    let admin = setup_admin(&app).await;
    let target = create_user(&app, &admin, "target", "viewer").await;
    for (name, role) in [("mod", "moderator"), ("view", "viewer")] {
        create_user(&app, &admin, name, role).await;
        let cookie = login_cookie(&app, name).await;
        let requests = [
            Req::get("/api/v1/users"),
            Req::get("/api/v1/audit"),
            Req::post(
                "/api/v1/users",
                Some(json!({ "username": "new", "password": PASSWORD, "role": "admin" })),
            ),
            Req::put(
                format!("/api/v1/users/{target}/role"),
                Some(json!({ "role": "admin" })),
            ),
            Req::put(
                format!("/api/v1/users/{target}/password"),
                Some(json!({ "password": PASSWORD })),
            ),
            Req::delete(format!("/api/v1/users/{target}")),
        ];
        for req in requests {
            let what = format!("{role} {} {}", req.method, req.path);
            let res = req.cookie(&cookie).send(&app).await;
            assert_eq!(res.status(), StatusCode::FORBIDDEN, "{what}");
            assert_eq!(error_code(res).await, "forbidden", "{what}");
        }
        // Not even a moderator can promote themselves.
        let res = Req::get("/api/v1/auth/me").cookie(&cookie).send(&app).await;
        assert_eq!(json_body(res).await["role"], role);
    }
    // Without a session: 401.
    let res = Req::get("/api/v1/users").send(&app).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn last_admin_and_self_protection() {
    let app = test_app().await;
    let admin = setup_admin(&app).await;
    let res = Req::get("/api/v1/auth/me").cookie(&admin).send(&app).await;
    let admin_id = json_body(res).await["id"].as_i64().expect("id");

    let res = Req::delete(format!("/api/v1/users/{admin_id}"))
        .cookie(&admin)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error_code(res).await, "cannot_delete_self");
    let res = Req::put(
        format!("/api/v1/users/{admin_id}/role"),
        Some(json!({ "role": "viewer" })),
    )
    .cookie(&admin)
    .send(&app)
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error_code(res).await, "cannot_change_own_role");

    // A second admin can demote and delete the first one, but then the
    // remaining admin is protected by the last-admin guard itself.
    let second = create_user(&app, &admin, "second", "admin").await;
    let second_cookie = login_cookie(&app, "second").await;
    let res = Req::put(
        format!("/api/v1/users/{admin_id}/role"),
        Some(json!({ "role": "moderator" })),
    )
    .cookie(&second_cookie)
    .send(&app)
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    // The demoted admin lost admin rights immediately.
    let res = Req::get("/api/v1/users").cookie(&admin).send(&app).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = Req::delete(format!("/api/v1/users/{admin_id}"))
        .cookie(&second_cookie)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = Req::put(
        format!("/api/v1/users/{second}/role"),
        Some(json!({ "role": "viewer" })),
    )
    .cookie(&second_cookie)
    .send(&app)
    .await;
    assert_eq!(error_code(res).await, "cannot_change_own_role");
}

#[tokio::test]
async fn password_reset_invalidates_sessions() {
    let app = test_app().await;
    let admin = setup_admin(&app).await;
    let bob = create_user(&app, &admin, "bob", "moderator").await;
    let bob_cookie = login_cookie(&app, "bob").await;
    let new_password = "a brand new password";

    let res = Req::put(
        format!("/api/v1/users/{bob}/password"),
        Some(json!({ "password": "short" })),
    )
    .cookie(&admin)
    .send(&app)
    .await;
    assert_eq!(error_code(res).await, "invalid_password");

    let res = Req::put(
        format!("/api/v1/users/{bob}/password"),
        Some(json!({ "password": new_password })),
    )
    .cookie(&admin)
    .send(&app)
    .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    let res = Req::get("/api/v1/auth/me")
        .cookie(&bob_cookie)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let res = login(&app, "bob", PASSWORD, [10, 0, 9, 2]).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let res = login(&app, "bob", new_password, [10, 0, 9, 2]).await;
    assert_eq!(res.status(), StatusCode::OK);

    // Admins resetting their own password keep their current session.
    let res = Req::get("/api/v1/auth/me").cookie(&admin).send(&app).await;
    let admin_id = json_body(res).await["id"].as_i64().expect("id");
    let res = Req::put(
        format!("/api/v1/users/{admin_id}/password"),
        Some(json!({ "password": new_password })),
    )
    .cookie(&admin)
    .send(&app)
    .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = Req::get("/api/v1/auth/me").cookie(&admin).send(&app).await;
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn deleted_user_loses_session() {
    let app = test_app().await;
    let admin = setup_admin(&app).await;
    let bob = create_user(&app, &admin, "bob", "viewer").await;
    let bob_cookie = login_cookie(&app, "bob").await;
    Req::delete(format!("/api/v1/users/{bob}"))
        .cookie(&admin)
        .send(&app)
        .await;
    let res = Req::get("/api/v1/auth/me")
        .cookie(&bob_cookie)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn audit_log_records_actions_without_secrets() {
    let app = test_app().await;
    let admin = setup_admin(&app).await;
    let bob = create_user(&app, &admin, "bob", "viewer").await;
    login(&app, "bob", "wrong password!", [10, 0, 9, 3]).await;
    login(&app, "nobody", PASSWORD, [10, 0, 9, 3]).await;
    let bob_cookie = login_cookie(&app, "bob").await;
    Req::post("/api/v1/auth/logout", None)
        .cookie(&bob_cookie)
        .send(&app)
        .await;
    Req::put(
        format!("/api/v1/users/{bob}/role"),
        Some(json!({ "role": "moderator" })),
    )
    .cookie(&admin)
    .send(&app)
    .await;
    Req::put(
        format!("/api/v1/users/{bob}/password"),
        Some(json!({ "password": "another secret pw" })),
    )
    .cookie(&admin)
    .send(&app)
    .await;
    Req::delete(format!("/api/v1/users/{bob}"))
        .cookie(&admin)
        .send(&app)
        .await;

    let entries = audit_actions(&app, &admin).await;
    let summary: Vec<(String, String, String)> = entries
        .iter()
        .rev()
        .map(|e| {
            let s = |k: &str| e[k].as_str().unwrap_or("-").to_string();
            (s("action"), s("actor_username"), s("target_name"))
        })
        .collect();
    let expected = [
        ("auth.setup", "admin", "admin"),
        ("user.create", "admin", "bob"),
        ("auth.login_failed", "-", "bob"),
        ("auth.login_failed", "-", "-"),
        ("auth.login", "bob", "-"),
        ("auth.logout", "bob", "-"),
        ("user.role_change", "admin", "bob"),
        ("user.password_reset", "admin", "bob"),
        ("user.delete", "admin", "bob"),
    ];
    let expected: Vec<_> = expected
        .iter()
        .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
        .collect();
    assert_eq!(summary, expected);

    let role_change = entries
        .iter()
        .find(|e| e["action"] == "user.role_change")
        .expect("role change");
    assert_eq!(role_change["details"], "viewer -> moderator");
    assert_eq!(role_change["ip"], "10.0.0.1");
    assert!(entries.iter().all(|e| e["created_at"].as_i64() > Some(0)));

    // No password, hash or attempted unknown username ends up in the log.
    let raw = serde_json::to_string(&entries).expect("json");
    for secret in [
        PASSWORD,
        "wrong password!",
        "another secret pw",
        "argon2",
        "nobody",
    ] {
        assert!(!raw.contains(secret), "audit log contains {secret:?}");
    }

    let res = Req::get("/api/v1/audit?page=2&per_page=4")
        .cookie(&admin)
        .send(&app)
        .await;
    let page = json_body(res).await;
    assert_eq!(page["total"], 9);
    assert_eq!(page["page"], 2);
    assert_eq!(page["entries"].as_array().expect("entries").len(), 4);
    assert_eq!(page["entries"][0]["action"], "auth.login");

    let res = Req::get("/api/v1/audit?page=-1")
        .cookie(&admin)
        .send(&app)
        .await;
    assert_eq!(error_code(res).await, "invalid_query");
}

#[tokio::test]
async fn last_admin_guard_in_database() {
    // The guard in the database layer refuses to remove the last admin,
    // even if a handler forgot the self checks.
    let db = db::connect_memory().await.expect("db");
    let now = db::now();
    let mut conn = db.acquire().await.expect("conn");
    let only = db::users::create(&mut conn, "only", "x", db::users::Role::Admin, now)
        .await
        .expect("create");
    let other = db::users::create(&mut conn, "other", "x", db::users::Role::Viewer, now)
        .await
        .expect("create");
    assert!(matches!(
        db::users::set_role(&mut conn, only.id, db::users::Role::Viewer, now).await,
        Err(db::users::ChangeError::LastAdmin)
    ));
    assert!(matches!(
        db::users::delete(&mut conn, only.id).await,
        Err(db::users::ChangeError::LastAdmin)
    ));
    assert!(matches!(
        db::users::set_role(&mut conn, 999, db::users::Role::Viewer, now).await,
        Err(db::users::ChangeError::NotFound)
    ));
    // Promoting someone else makes demotion possible again.
    db::users::set_role(&mut conn, other.id, db::users::Role::Admin, now)
        .await
        .expect("promote");
    db::users::set_role(&mut conn, only.id, db::users::Role::Viewer, now)
        .await
        .expect("demote");
}

#[tokio::test]
async fn protected_routes_reject_anonymous_requests_before_parsing_input() {
    let app = test_app().await;
    for (method, path) in [
        ("GET", "/api/v1/alerts"),
        ("GET", "/api/v1/account/sessions"),
        ("DELETE", "/api/v1/account/sessions/1"),
        ("GET", "/api/v1/account/passkeys"),
        ("DELETE", "/api/v1/account/passkeys/1"),
        ("POST", "/api/v1/account/passkeys/start"),
        ("POST", "/api/v1/account/passkeys/finish"),
        ("POST", "/api/v1/servers/1/mods/1/rollback"),
        ("GET", "/api/v1/auth/me"),
        ("POST", "/api/v1/auth/logout"),
        ("GET", "/api/v1/account/totp"),
        ("POST", "/api/v1/account/totp/setup"),
        ("POST", "/api/v1/account/totp/enable"),
        ("POST", "/api/v1/account/totp/disable"),
        ("POST", "/api/v1/account/totp/backup-codes"),
        ("GET", "/api/v1/users"),
        ("POST", "/api/v1/users"),
        ("DELETE", "/api/v1/users/1"),
        ("PUT", "/api/v1/users/1/role"),
        ("PUT", "/api/v1/users/1/password"),
        ("DELETE", "/api/v1/users/1/totp"),
        ("GET", "/api/v1/audit"),
        ("GET", "/api/v1/system/update"),
        ("POST", "/api/v1/system/update"),
        ("GET", "/api/v1/servers"),
        ("POST", "/api/v1/servers"),
        ("GET", "/api/v1/servers/status"),
        ("GET", "/api/v1/servers/1"),
        ("DELETE", "/api/v1/servers/1"),
        ("GET", "/api/v1/servers/1/status"),
        ("GET", "/api/v1/servers/1/permissions"),
        ("PUT", "/api/v1/servers/1/permissions/1"),
        ("DELETE", "/api/v1/servers/1/permissions/1"),
        ("GET", "/api/v1/servers/1/stats"),
        ("GET", "/api/v1/servers/1/stats/players"),
        ("GET", "/api/v1/servers/1/players"),
        ("POST", "/api/v1/servers/1/players/kick"),
        ("POST", "/api/v1/servers/1/players/1"),
        ("DELETE", "/api/v1/servers/1/players/1/1"),
        ("GET", "/api/v1/servers/1/properties"),
        ("PUT", "/api/v1/servers/1/properties"),
        ("GET", "/api/v1/servers/1/files"),
        ("DELETE", "/api/v1/servers/1/files"),
        ("GET", "/api/v1/servers/1/files/content"),
        ("PUT", "/api/v1/servers/1/files/content"),
        ("GET", "/api/v1/servers/1/files/download"),
        ("POST", "/api/v1/servers/1/files/upload"),
        ("POST", "/api/v1/servers/1/files/rename"),
        ("POST", "/api/v1/servers/1/files/mkdir"),
        ("POST", "/api/v1/servers/1/files/unzip"),
        ("GET", "/api/v1/backups"),
        ("GET", "/api/v1/backups/settings"),
        ("PUT", "/api/v1/backups/settings"),
        ("GET", "/api/v1/servers/1/backups"),
        ("POST", "/api/v1/servers/1/backups"),
        ("DELETE", "/api/v1/servers/1/backups/1"),
        ("GET", "/api/v1/servers/1/backups/1/download"),
        ("POST", "/api/v1/servers/1/backups/1/restore"),
        ("GET", "/api/v1/servers/1/schedules"),
        ("POST", "/api/v1/servers/1/schedules"),
        ("PUT", "/api/v1/servers/1/schedules/1"),
        ("DELETE", "/api/v1/servers/1/schedules/1"),
        ("PUT", "/api/v1/servers/1/crash-policy"),
        ("GET", "/api/v1/servers/1/mods"),
        ("POST", "/api/v1/servers/1/mods"),
        ("GET", "/api/v1/servers/1/mods/search"),
        ("GET", "/api/v1/servers/1/mods/updates"),
        ("PUT", "/api/v1/servers/1/mods/automatic"),
        ("DELETE", "/api/v1/servers/1/mods/1"),
        ("POST", "/api/v1/servers/1/mods/1/update"),
        ("POST", "/api/v1/servers/1/start"),
        ("POST", "/api/v1/servers/1/stop"),
        ("POST", "/api/v1/servers/1/restart"),
        ("POST", "/api/v1/servers/1/kill"),
        ("GET", "/api/v1/ws/servers/1/console"),
        ("GET", "/api/v1/minecraft/versions"),
        ("GET", "/api/v1/modrinth/modpacks"),
        ("GET", "/api/v1/modrinth/modpacks/1/versions"),
    ] {
        let request = Req {
            method,
            ..Req::post(path, None)
        };
        let response = request.send(&app).await;
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "{method} {path}"
        );
    }
}

#[tokio::test]
async fn individual_sessions_and_alerts_are_scoped() {
    let env = test_env().await;
    std::fs::create_dir_all(&env.paths.data_dir).unwrap();
    let app = &env.app;
    let admin = setup_admin(app).await;
    let second = login_cookie(app, ADMIN).await;
    create_user(app, &admin, "reader", "viewer").await;
    let viewer = login_cookie(app, "reader").await;
    let sessions = json_body(
        Req::get("/api/v1/account/sessions")
            .cookie(&admin)
            .send(app)
            .await,
    )
    .await;
    let rows = sessions.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let other = rows.iter().find(|r| r["current"] == false).unwrap();
    let path = format!("/api/v1/account/sessions/{}", other["id"]);
    assert_eq!(
        Req::delete(&path).cookie(&viewer).send(app).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        Req::delete(&path).cookie(&admin).send(app).await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        Req::get("/api/v1/auth/me")
            .cookie(&second)
            .send(app)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        Req::get("/api/v1/alerts")
            .cookie(&viewer)
            .send(app)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    for action in [
        "server.crashed",
        "server.backup_failed",
        "server.crash_restart",
    ] {
        sqlx::query("INSERT INTO audit_log(created_at,action,target_name) VALUES(?,?,'Survival')")
            .bind(crate::db::now())
            .bind(action)
            .execute(&env.db)
            .await
            .unwrap();
    }
    let feed = json_body(Req::get("/api/v1/alerts").cookie(&admin).send(app).await).await;
    assert_eq!(feed["events"].as_array().unwrap().len(), 3);
    assert!(feed["used"].as_u64().unwrap() <= 100);
}

#[tokio::test]
async fn passkeys_require_password_and_valid_challenge() {
    let app = test_app().await;
    let admin = setup_admin(&app).await;
    let response = Req::post(
        "/api/v1/account/passkeys/start",
        Some(json!({"password":"wrong"})),
    )
    .cookie(&admin)
    .send(&app)
    .await;
    assert!(!response.status().is_success());
    let response = Req::post(
        "/api/v1/auth/passkey/start",
        Some(json!({"username":ADMIN})),
    )
    .send(&app)
    .await;
    assert!(!response.status().is_success());
}
