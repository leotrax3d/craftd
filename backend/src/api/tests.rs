//! Integration tests for setup, login, sessions and CSRF protection.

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

use crate::{
    auth::{
        limiter::{ACCOUNT_MAX_FAILURES, IP_MAX_ATTEMPTS},
        store::HashedStore,
    },
    db,
    state::AppState,
};

const HOST: &str = "craftd.test";
const ORIGIN: &str = "http://craftd.test";
const ADMIN: &str = "admin";
const PASSWORD: &str = "correct horse battery";

async fn test_app() -> Router {
    let db = db::connect_memory().await.expect("db");
    let store = HashedStore::new(db.clone()).expect("store");
    let state = AppState::new(db, None).expect("state");
    crate::app(state, store)
}

struct Req {
    method: &'static str,
    path: &'static str,
    body: Option<Value>,
    cookie: Option<String>,
    origin: Option<&'static str>,
    ip: [u8; 4],
}

impl Req {
    fn get(path: &'static str) -> Self {
        Self {
            method: "GET",
            path,
            body: None,
            cookie: None,
            origin: None,
            ip: [10, 0, 0, 1],
        }
    }

    fn post(path: &'static str, body: Option<Value>) -> Self {
        Self {
            method: "POST",
            body,
            origin: Some(ORIGIN),
            ..Self::get(path)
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
            .uri(self.path)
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
    assert_eq!(json_body(res).await["role"], "admin");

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
