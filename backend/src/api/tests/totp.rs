//! Integration tests for TOTP two-factor authentication.

use super::*;
use crate::auth::totp::code_at;

const BOB_IP: [u8; 4] = [10, 0, 7, 1];
/// Account endpoints are throttled per IP too; keep tests within budget.
const ACCOUNT_IP: [u8; 4] = [10, 0, 5, 1];

fn decode_secret(base32: &str) -> Vec<u8> {
    totp_rs::Secret::try_from_base32(base32)
        .expect("base32")
        .as_bytes()
        .to_vec()
}

/// A 6-digit code that is not valid anywhere near `now`.
fn wrong_code(secret: &[u8], now: i64) -> String {
    let valid: Vec<String> = (-2..=2).map(|i| code_at(secret, now + i * 30)).collect();
    (0..)
        .map(|n| format!("{n:06}"))
        .find(|c| !valid.contains(c))
        .expect("free code")
}

struct Enrolled {
    secret: Vec<u8>,
    backup_codes: Vec<String>,
}

/// Enrolls the user behind `cookie` and checks the enrollment rules.
async fn enroll(app: &Router, cookie: &str) -> Enrolled {
    let res = Req::post(
        "/api/v1/account/totp/setup",
        Some(json!({ "password": "wrong password!" })),
    )
    .cookie(cookie)
    .send(app)
    .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(error_code(res).await, "invalid_current_password");

    // Confirming without a started setup is refused.
    let res = Req::post(
        "/api/v1/account/totp/enable",
        Some(json!({ "code": "123456" })),
    )
    .cookie(cookie)
    .send(app)
    .await;
    assert_eq!(error_code(res).await, "totp_setup_missing");

    let res = Req::post(
        "/api/v1/account/totp/setup",
        Some(json!({ "password": PASSWORD })),
    )
    .cookie(cookie)
    .send(app)
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let setup = json_body(res).await;
    let secret_b32 = setup["secret"].as_str().expect("secret").to_string();
    assert!(setup["qr_svg"].as_str().expect("svg").contains("<svg"));
    assert!(setup["otpauth_url"]
        .as_str()
        .expect("url")
        .starts_with("otpauth://totp/"));
    let secret = decode_secret(&secret_b32);

    // A pending enrollment does not change login.
    let res = Req::get("/api/v1/account/totp")
        .cookie(cookie)
        .send(app)
        .await;
    assert_eq!(json_body(res).await["enabled"], false);

    let now = db::now();
    let res = Req::post(
        "/api/v1/account/totp/enable",
        Some(json!({ "code": wrong_code(&secret, now) })),
    )
    .cookie(cookie)
    .send(app)
    .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(error_code(res).await, "invalid_totp_code");

    let res = Req::post(
        "/api/v1/account/totp/enable",
        Some(json!({ "code": code_at(&secret, now) })),
    )
    .cookie(cookie)
    .send(app)
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let backup_codes: Vec<String> = json_body(res).await["codes"]
        .as_array()
        .expect("codes")
        .iter()
        .map(|c| c.as_str().expect("code").to_string())
        .collect();
    assert_eq!(backup_codes.len(), 10);

    let res = Req::get("/api/v1/account/totp")
        .cookie(cookie)
        .send(app)
        .await;
    let status = json_body(res).await;
    assert_eq!(status["enabled"], true);
    assert_eq!(status["backup_codes_left"], 10);
    // The secret is never returned again.
    assert!(!status.to_string().contains(&secret_b32));
    let res = Req::post(
        "/api/v1/account/totp/setup",
        Some(json!({ "password": PASSWORD })),
    )
    .cookie(cookie)
    .send(app)
    .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(error_code(res).await, "totp_already_enabled");

    Enrolled {
        secret,
        backup_codes,
    }
}

async fn totp_step(app: &Router, cookie: Option<&str>, code: &str) -> Response {
    let mut req = Req::post("/api/v1/auth/login/totp", Some(json!({ "code": code }))).ip(BOB_IP);
    if let Some(cookie) = cookie {
        req = req.cookie(cookie);
    }
    req.send(app).await
}

/// Runs the password step; returns the pending-session cookie.
async fn password_step(app: &Router, ip: [u8; 4]) -> String {
    let res = login(app, "bob", PASSWORD, ip).await;
    assert_eq!(res.status(), StatusCode::OK);
    let cookie = session_cookie(&res);
    assert_eq!(json_body(res).await, json!({ "status": "totp_required" }));
    cookie
}

async fn bob_with_totp(app: &Router) -> (String, Enrolled) {
    let admin = setup_admin(app).await;
    create_user(app, &admin, "bob", "moderator").await;
    let bob = login_cookie(app, "bob").await;
    let enrolled = enroll(app, &bob).await;
    (admin, enrolled)
}

#[tokio::test]
async fn login_requires_second_factor() {
    let app = test_app().await;
    let (admin, bob) = bob_with_totp(&app).await;

    // Users without 2FA still sign in with the password alone.
    let res = login(&app, ADMIN, PASSWORD, [10, 0, 8, 1]).await;
    assert_eq!(json_body(res).await["status"], "ok");

    let pending = password_step(&app, [10, 0, 8, 2]).await;
    // The pending state is not an authenticated session.
    let res = Req::get("/api/v1/auth/me")
        .cookie(&pending)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let res = Req::get("/api/v1/account/totp")
        .cookie(&pending)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // The second step needs the pending session.
    let code = code_at(&bob.secret, db::now() + 30);
    let res = totp_step(&app, None, &code).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(error_code(res).await, "login_expired");

    let res = totp_step(&app, Some(&pending), &wrong_code(&bob.secret, db::now())).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(error_code(res).await, "invalid_totp_code");

    let res = totp_step(&app, Some(&pending), &code).await;
    assert_eq!(res.status(), StatusCode::OK);
    let session = session_cookie(&res);
    assert_ne!(session, pending, "session id must change on login");
    assert_eq!(json_body(res).await["username"], "bob");
    let res = Req::get("/api/v1/auth/me")
        .cookie(&session)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    // The pending state is consumed.
    let res = totp_step(&app, Some(&session), &code).await;
    assert_eq!(error_code(res).await, "login_expired");

    // The same code cannot be replayed within its validity window.
    let pending = password_step(&app, [10, 0, 8, 3]).await;
    let res = totp_step(&app, Some(&pending), &code).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(error_code(res).await, "invalid_totp_code");

    // A backup code works exactly once (formatting is ignored).
    let backup = bob.backup_codes[0].to_uppercase().replace('-', " ");
    let res = totp_step(&app, Some(&pending), &backup).await;
    assert_eq!(res.status(), StatusCode::OK);
    let bob_session = session_cookie(&res);
    let pending = password_step(&app, [10, 0, 8, 4]).await;
    let res = totp_step(&app, Some(&pending), &bob.backup_codes[0]).await;
    assert_eq!(error_code(res).await, "invalid_totp_code");
    let res = Req::get("/api/v1/account/totp")
        .cookie(&bob_session)
        .send(&app)
        .await;
    assert_eq!(json_body(res).await["backup_codes_left"], 9);

    let entries = audit_actions(&app, &admin).await;
    let actions: Vec<&str> = entries
        .iter()
        .rev()
        .map(|e| e["action"].as_str().expect("action"))
        .collect();
    assert!(actions.contains(&"user.totp_enable"));
    assert!(actions.contains(&"auth.backup_code_used"));
    let used = entries
        .iter()
        .find(|e| e["action"] == "auth.backup_code_used")
        .expect("backup code entry");
    assert_eq!(used["actor_username"], "bob");
    assert_eq!(used["details"], "9 left");
    assert!(entries
        .iter()
        .any(|e| e["action"] == "auth.login" && e["details"] == "2fa"));
    assert!(entries
        .iter()
        .any(|e| e["action"] == "auth.login_failed" && e["details"] == "2fa"));
    let raw = serde_json::to_string(&entries).expect("json");
    for code in &bob.backup_codes {
        assert!(!raw.contains(code.as_str()));
    }
}

#[tokio::test]
async fn wrong_codes_count_toward_lockout() {
    let app = test_app().await;
    let (_, bob) = bob_with_totp(&app).await;
    let pending = password_step(&app, [10, 0, 8, 1]).await;
    let wrong = wrong_code(&bob.secret, db::now());
    for _ in 0..ACCOUNT_MAX_FAILURES {
        let res = totp_step(&app, Some(&pending), &wrong).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
    // Locked: even a correct code or the password step is refused.
    let res = totp_step(&app, Some(&pending), &code_at(&bob.secret, db::now() + 30)).await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    let res = login(&app, "bob", PASSWORD, [10, 0, 8, 2]).await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn second_step_is_rate_limited_per_ip() {
    let app = test_app().await;
    let (_, bob) = bob_with_totp(&app).await;
    let pending = password_step(&app, [10, 0, 8, 1]).await;
    let ip = [10, 0, 6, 6];
    let wrong = wrong_code(&bob.secret, db::now());
    for _ in 0..IP_MAX_ATTEMPTS {
        Req::post("/api/v1/auth/login/totp", Some(json!({ "code": wrong })))
            .cookie(&pending)
            .ip(ip)
            .send(&app)
            .await;
    }
    let res = Req::post("/api/v1/auth/login/totp", Some(json!({ "code": wrong })))
        .cookie(&pending)
        .ip(ip)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn disable_and_regenerate_require_password_and_code() {
    let app = test_app().await;
    let (admin, bob) = bob_with_totp(&app).await;
    let pending = password_step(&app, [10, 0, 8, 1]).await;
    let res = totp_step(&app, Some(&pending), &bob.backup_codes[1]).await;
    let cookie = session_cookie(&res);

    let confirm = |password: &str, code: &str| Some(json!({ "password": password, "code": code }));
    let res = Req::post(
        "/api/v1/account/totp/disable",
        confirm("wrong password!", &bob.backup_codes[2]),
    )
    .cookie(&cookie)
    .ip(ACCOUNT_IP)
    .send(&app)
    .await;
    assert_eq!(error_code(res).await, "invalid_current_password");
    let res = Req::post(
        "/api/v1/account/totp/disable",
        confirm(PASSWORD, &wrong_code(&bob.secret, db::now())),
    )
    .cookie(&cookie)
    .ip(ACCOUNT_IP)
    .send(&app)
    .await;
    assert_eq!(error_code(res).await, "invalid_totp_code");

    // Regenerating invalidates all old backup codes.
    let res = Req::post(
        "/api/v1/account/totp/backup-codes",
        confirm(PASSWORD, &bob.backup_codes[2]),
    )
    .cookie(&cookie)
    .ip(ACCOUNT_IP)
    .send(&app)
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let new_codes = json_body(res).await["codes"].clone();
    let new_code = new_codes[0].as_str().expect("code").to_string();
    let res = Req::post(
        "/api/v1/account/totp/disable",
        confirm(PASSWORD, &bob.backup_codes[3]),
    )
    .cookie(&cookie)
    .ip(ACCOUNT_IP)
    .send(&app)
    .await;
    assert_eq!(error_code(res).await, "invalid_totp_code");

    let res = Req::post("/api/v1/account/totp/disable", confirm(PASSWORD, &new_code))
        .cookie(&cookie)
        .ip(ACCOUNT_IP)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = Req::get("/api/v1/account/totp")
        .cookie(&cookie)
        .ip(ACCOUNT_IP)
        .send(&app)
        .await;
    assert_eq!(
        json_body(res).await,
        json!({ "enabled": false, "backup_codes_left": 0 })
    );
    let res = login(&app, "bob", PASSWORD, [10, 0, 8, 2]).await;
    assert_eq!(json_body(res).await["status"], "ok");

    let actions: Vec<String> = audit_actions(&app, &admin)
        .await
        .iter()
        .map(|e| e["action"].as_str().expect("action").to_string())
        .collect();
    assert!(actions.contains(&"user.backup_codes_regenerate".to_string()));
    assert!(actions.contains(&"user.totp_disable".to_string()));
}

#[tokio::test]
async fn admin_resets_totp() {
    let app = test_app().await;
    let (admin, _) = bob_with_totp(&app).await;
    let res = Req::get("/api/v1/users").cookie(&admin).send(&app).await;
    let users = json_body(res).await;
    let bob = users
        .as_array()
        .expect("users")
        .iter()
        .find(|u| u["username"] == "bob")
        .expect("bob");
    assert_eq!(bob["totp_enabled"], true);
    let bob_id = bob["id"].as_i64().expect("id");
    let admin_id = users[0]["id"].as_i64().expect("id");

    // A password change in between voids a pending login.
    let pending = password_step(&app, [10, 0, 8, 1]).await;
    Req::put(
        format!("/api/v1/users/{bob_id}/password"),
        Some(json!({ "password": PASSWORD })),
    )
    .cookie(&admin)
    .send(&app)
    .await;
    let res = totp_step(&app, Some(&pending), "123456").await;
    assert_eq!(error_code(res).await, "login_expired");

    // Only admins, and not for themselves.
    let carol = create_user(&app, &admin, "carol", "moderator").await;
    let carol_cookie = login_cookie(&app, "carol").await;
    let res = Req::delete(format!("/api/v1/users/{bob_id}/totp"))
        .cookie(&carol_cookie)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = Req::delete(format!("/api/v1/users/{admin_id}/totp"))
        .cookie(&admin)
        .send(&app)
        .await;
    assert_eq!(error_code(res).await, "cannot_reset_own_totp");
    let res = Req::delete(format!("/api/v1/users/{carol}/totp"))
        .cookie(&admin)
        .send(&app)
        .await;
    assert_eq!(error_code(res).await, "totp_not_enabled");

    let res = Req::delete(format!("/api/v1/users/{bob_id}/totp"))
        .cookie(&admin)
        .send(&app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = login(&app, "bob", PASSWORD, [10, 0, 8, 2]).await;
    assert_eq!(json_body(res).await["status"], "ok");

    let entries = audit_actions(&app, &admin).await;
    let reset = entries
        .iter()
        .find(|e| e["action"] == "user.totp_reset")
        .expect("reset entry");
    assert_eq!(reset["actor_username"], ADMIN);
    assert_eq!(reset["target_name"], "bob");
}
