//! One-click update: validation, permissions, single request, status files.

use std::{fs, os::unix::fs::PermissionsExt};

use super::*;

const URL: &str = "/api/v1/system/update";

/// Pretends the installer on the host is set up and runs `installed`.
fn host(env: &TestEnv, installed: &str) {
    let dir = env.paths.data_dir.join("update");
    fs::create_dir_all(&dir).expect("dir");
    fs::write(
        dir.join("host.json"),
        format!(r#"{{"installed":"{installed}","updated_at":1}}"#),
    )
    .expect("marker");
}

fn request_file(env: &TestEnv) -> std::path::PathBuf {
    env.paths.data_dir.join("update/request.json")
}

async fn ask(env: &TestEnv, cookie: &str, version: &str) -> Response {
    Req::post(URL, Some(json!({ "version": version })))
        .cookie(cookie)
        .send(&env.app)
        .await
}

#[tokio::test]
async fn without_host_updater_requests_are_refused() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let res = Req::get(URL).cookie(&admin).send(&env.app).await;
    assert_eq!(res.status(), StatusCode::OK);
    let info = json_body(res).await;
    assert_eq!(info["host_updater"], false);
    assert_eq!(info["running"], false);
    let res = ask(&env, &admin, "1.1.0").await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(error_code(res).await, "update_unavailable");
    assert!(!request_file(&env).exists());
}

#[tokio::test]
async fn admin_requests_the_latest_release() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    host(&env, "1.0.0");
    let res = ask(&env, &admin, "1.1.0").await;
    assert_eq!(res.status(), StatusCode::OK);
    let info = json_body(res).await;
    assert_eq!(info["host_updater"], true);
    assert_eq!(info["installed"], "1.0.0");
    assert_eq!(info["pending"]["version"], "1.1.0");
    assert_eq!(info["pending"]["requested_by"], ADMIN);
    // The file the host reads: private, exact content.
    let file = request_file(&env);
    assert_eq!(
        fs::metadata(&file).expect("file").permissions().mode() & 0o777,
        0o600
    );
    let written: Value =
        serde_json::from_str(&fs::read_to_string(&file).expect("read")).expect("json");
    assert_eq!(written["version"], "1.1.0");
    // Audit log.
    let entries = audit_actions(&env.app, &admin).await;
    let entry = entries
        .iter()
        .find(|e| e["action"] == "panel.update_request")
        .expect("audit entry");
    assert_eq!(entry["actor_username"], ADMIN);
    assert_eq!(entry["details"], "1.1.0");
}

#[tokio::test]
async fn invalid_old_and_unreleased_versions_are_refused() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    host(&env, "1.0.0");
    for bad in [
        "",
        "v1.1.0",
        "1.1",
        "1.1.0-rc1",
        "1.1.0; reboot",
        "../1.1.0",
        "1.1.0\n",
        "01.1.0",
    ] {
        let res = ask(&env, &admin, bad).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{bad:?}");
        assert_eq!(error_code(res).await, "invalid_release");
    }
    // Same or older than installed.
    for old in ["1.0.0", "0.9.9"] {
        let res = ask(&env, &admin, old).await;
        assert_eq!(res.status(), StatusCode::CONFLICT, "{old}");
        assert_eq!(error_code(res).await, "not_newer");
    }
    // Newer than installed, but not what GitHub calls the latest release.
    for other in ["1.0.1", "2.0.0"] {
        let res = ask(&env, &admin, other).await;
        assert_eq!(res.status(), StatusCode::CONFLICT, "{other}");
        assert_eq!(error_code(res).await, "not_latest");
    }
    // GitHub unreachable or answering with a pre-release style tag.
    env.releases.set(Err("down".to_string()));
    let res = ask(&env, &admin, "1.1.0").await;
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(error_code(res).await, "release_unavailable");
    env.releases.set(Ok("v1.1.0-beta".to_string()));
    let res = ask(&env, &admin, "1.1.0").await;
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    assert!(!request_file(&env).exists());
    let entries = audit_actions(&env.app, &admin).await;
    assert!(entries
        .iter()
        .all(|e| e["action"] != "panel.update_request"));
}

#[tokio::test]
async fn non_admins_are_denied() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    host(&env, "1.0.0");
    for (name, role) in [("mod", "moderator"), ("view", "viewer")] {
        create_user(&env.app, &admin, name, role).await;
        let cookie = login_cookie(&env.app, name).await;
        let res = Req::get(URL).cookie(&cookie).send(&env.app).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{role}");
        let res = ask(&env, &cookie, "1.1.0").await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{role}");
    }
    assert!(!request_file(&env).exists());
}

#[tokio::test]
async fn only_one_request_at_a_time() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    host(&env, "1.0.0");
    assert_eq!(ask(&env, &admin, "1.1.0").await.status(), StatusCode::OK);
    let res = ask(&env, &admin, "1.1.0").await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(error_code(res).await, "update_pending");

    // The host picked it up: a running update blocks as well.
    fs::remove_file(request_file(&env)).expect("remove");
    let now = db::now();
    let status = format!(
        r#"{{"phase":"verifying","version":"1.1.0","result":null,"started_at":{now},"updated_at":{now},"error":null}}"#
    );
    fs::write(env.paths.data_dir.join("update/status.json"), status).expect("status");
    let info = json_body(Req::get(URL).cookie(&admin).send(&env.app).await).await;
    assert_eq!(info["running"], true);
    assert_eq!(info["status"]["phase"], "verifying");
    let res = ask(&env, &admin, "1.1.0").await;
    assert_eq!(error_code(res).await, "update_running");

    // An abandoned status does not block forever.
    let old = now - crate::update::RUNNING_TTL_SECS - 1;
    let status = format!(
        r#"{{"phase":"verifying","version":"1.1.0","result":null,"started_at":{old},"updated_at":{old},"error":null}}"#
    );
    fs::write(env.paths.data_dir.join("update/status.json"), status).expect("status");
    assert_eq!(ask(&env, &admin, "1.1.0").await.status(), StatusCode::OK);
}

#[tokio::test]
async fn concurrent_requests_queue_one() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    host(&env, "1.0.0");
    let (a, b) = tokio::join!(ask(&env, &admin, "1.1.0"), ask(&env, &admin, "1.1.0"));
    let mut codes = [a.status().as_u16(), b.status().as_u16()];
    codes.sort_unstable();
    assert_eq!(codes, [200, 409]);
}

#[tokio::test]
async fn stale_request_is_replaced() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    host(&env, "1.0.0");
    let old = db::now() - crate::update::REQUEST_TTL_SECS - 1;
    fs::write(
        request_file(&env),
        format!(r#"{{"version":"1.1.0","requested_by":"admin","requested_at":{old}}}"#),
    )
    .expect("request");
    let info = json_body(Req::get(URL).cookie(&admin).send(&env.app).await).await;
    assert!(info["pending"].is_null());
    assert_eq!(ask(&env, &admin, "1.1.0").await.status(), StatusCode::OK);
}

#[tokio::test]
async fn status_from_the_host_is_parsed_strictly() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    host(&env, "1.1.0");
    let path = env.paths.data_dir.join("update/status.json");
    fs::write(
        &path,
        r#"{"phase":"rolled_back","version":"1.1.0","result":"rolled_back","started_at":10,"updated_at":20,"error":"RuntimeError: unhealthy"}"#,
    )
    .expect("status");
    let info = json_body(Req::get(URL).cookie(&admin).send(&env.app).await).await;
    assert_eq!(info["status"]["result"], "rolled_back");
    assert_eq!(info["status"]["error"], "RuntimeError: unhealthy");
    assert_eq!(info["running"], false);
    // Garbage is treated as no status.
    for bad in [
        "{",
        r#"{"phase":"x"}"#,
        r#"{"phase":"done","result":"maybe","started_at":1,"updated_at":1}"#,
    ] {
        fs::write(&path, bad).expect("status");
        let info = json_body(Req::get(URL).cookie(&admin).send(&env.app).await).await;
        assert!(info["status"].is_null(), "{bad}");
    }
}

#[tokio::test]
async fn symlinked_update_directory_is_not_followed() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let elsewhere = env.paths.data_dir.join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("dir");
    fs::write(elsewhere.join("host.json"), r#"{"installed":"1.0.0"}"#).expect("marker");
    std::os::unix::fs::symlink(&elsewhere, env.paths.data_dir.join("update")).expect("link");
    let info = json_body(Req::get(URL).cookie(&admin).send(&env.app).await).await;
    assert_eq!(info["host_updater"], false);
    assert_eq!(
        ask(&env, &admin, "1.1.0").await.status(),
        StatusCode::CONFLICT
    );
    assert!(!elsewhere.join("request.json").exists());
}
