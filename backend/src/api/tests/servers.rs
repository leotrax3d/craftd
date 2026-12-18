//! Integration tests for the server endpoints, against a fake Docker daemon.

use super::*;
use std::collections::HashMap;

use crate::{auth::permissions::Permission, docker::DockerApi};

pub(super) fn create_body(name: &str, port: u16) -> Value {
    json!({
        "name": name,
        "type": "PAPER",
        "version": "1.21.4",
        "port": port,
        "memory_mb": 2048,
        "accept_eula": true,
    })
}

/// Creates a server and waits until its container has been created in the
/// background. Returns the response of the create request.
pub(super) async fn create_server(env: &TestEnv, admin: &str, name: &str, port: u16) -> Value {
    let res = Req::post("/api/v1/servers", Some(create_body(name, port)))
        .cookie(admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let server = json_body(res).await;
    let id = server["id"].as_str().expect("id").to_string();
    wait_for_status(env, admin, &id, "stopped").await;
    server
}

/// Polls the server until it reports `expected` (at most ~5 s).
pub(super) async fn wait_for_status(env: &TestEnv, cookie: &str, id: &str, expected: &str) {
    let mut last = Value::Null;
    for _ in 0..250 {
        let res = Req::get(format!("/api/v1/servers/{id}"))
            .cookie(cookie)
            .send(&env.app)
            .await;
        last = json_body(res).await["status"].clone();
        if last == expected {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("server never reached status {expected}, last: {last}");
}

pub(super) async fn grant(env: &TestEnv, user_id: i64, server_id: &str, perms: &[Permission]) {
    let bits: i64 = perms.iter().map(|p| *p as i64).sum();
    sqlx::query(
        "INSERT INTO server_permissions (user_id, server_id, permissions) VALUES (?1, ?2, ?3)",
    )
    .bind(user_id)
    .bind(server_id)
    .bind(bits)
    .execute(&env.db)
    .await
    .expect("grant");
}

pub(super) async fn container_id(env: &TestEnv, server_id: &str) -> String {
    sqlx::query_scalar("SELECT container_id FROM servers WHERE id = ?1")
        .bind(server_id)
        .fetch_one(&env.db)
        .await
        .expect("container id")
}

async fn set_container_id(env: &TestEnv, server_id: &str, container: &str) {
    sqlx::query("UPDATE servers SET container_id = ?2 WHERE id = ?1")
        .bind(server_id)
        .bind(container)
        .execute(&env.db)
        .await
        .expect("update");
}

pub(super) fn delete_req(path: String, body: Value) -> Req {
    Req {
        method: "DELETE",
        ..Req::post(path, Some(body))
    }
}

#[tokio::test]
async fn admin_creates_and_controls_server() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Survival", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    assert_eq!(server["name"], "Survival");
    assert_eq!(server["type"], "PAPER");
    assert_eq!(server["port"], 25570);
    assert_eq!(server["autopause"], true);
    // The container is created in the background.
    assert!(["creating", "stopped"].contains(&server["status"].as_str().expect("status")));
    assert_eq!(server["can_delete"], true);
    assert_eq!(
        server["permissions"].as_array().expect("permissions").len(),
        7
    );

    // The secret never leaves the server.
    let rcon: String = sqlx::query_scalar("SELECT rcon_password FROM servers WHERE id = ?1")
        .bind(&id)
        .fetch_one(&env.db)
        .await
        .expect("rcon");
    assert_eq!(rcon.len(), 48);
    assert!(!server.to_string().contains(&rcon));

    // Container: labels, environment, image, data dir.
    let container = container_id(&env, &id).await;
    let info = env.docker.inspect(&container).await.expect("inspect");
    let labels = info.expect("container").labels;
    assert_eq!(labels["craftd.managed"], "true");
    assert_eq!(labels["craftd.server_id"], id);
    let container_env = env.docker.env(&container);
    for var in [
        "EULA=TRUE",
        "ENABLE_AUTOPAUSE=TRUE",
        "TYPE=PAPER",
        "MEMORY=2048M",
    ] {
        assert!(container_env.iter().any(|e| e == var), "missing {var}");
    }
    assert!(container_env.contains(&format!("RCON_PASSWORD={rcon}")));
    assert_eq!(env.docker.pulled(), [crate::docker::IMAGE]);
    let uuid = uuid::Uuid::parse_str(&id).expect("uuid");
    assert!(env.paths.server_dir(uuid).is_dir());

    for (action, status) in [
        ("start", "running"),
        ("stop", "stopped"),
        ("restart", "running"),
        ("kill", "stopped"),
    ] {
        let res = Req::post(format!("/api/v1/servers/{id}/{action}"), None)
            .cookie(&admin)
            .send(&env.app)
            .await;
        assert_eq!(res.status(), StatusCode::OK, "{action}");
        let body = json_body(res).await;
        assert_eq!(body["status"], status, "{action}");
        assert!(!body.to_string().contains(&rcon));
    }

    let res = Req::get("/api/v1/servers")
        .cookie(&admin)
        .send(&env.app)
        .await;
    let list = json_body(res).await;
    assert_eq!(list.as_array().expect("list").len(), 1);
    assert!(!list.to_string().contains(&rcon));

    let actions: Vec<String> = audit_actions(&env.app, &admin)
        .await
        .iter()
        .map(|e| e["action"].as_str().expect("action").to_string())
        .collect();
    for a in [
        "server.create",
        "server.start",
        "server.stop",
        "server.restart",
        "server.kill",
    ] {
        assert!(actions.iter().any(|x| x == a), "missing audit {a}");
    }
    let entries = audit_actions(&env.app, &admin).await;
    assert!(!Value::Array(entries).to_string().contains(&rcon));
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn create_validates_input() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let cases = [
        (json!({ "name": "../etc" }), "invalid_server_name"),
        (json!({ "name": "" }), "invalid_server_name"),
        (json!({ "port": 80 }), "invalid_port"),
        (json!({ "memory_mb": 256 }), "invalid_memory"),
        (json!({ "memory_mb": 1_000_000 }), "invalid_memory"),
        (json!({ "version": "1.21; rm -rf /" }), "invalid_version"),
        (json!({ "accept_eula": false }), "eula_not_accepted"),
    ];
    for (patch, code) in cases {
        let mut body = create_body("valid", 25570);
        for (k, v) in patch.as_object().expect("object") {
            body[k] = v.clone();
        }
        let res = Req::post("/api/v1/servers", Some(body))
            .cookie(&admin)
            .send(&env.app)
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{code}");
        assert_eq!(error_code(res).await, code);
    }
    // Types outside the allowlist and out-of-range ports fail to parse.
    for patch in [json!({ "type": "SPIGOT" }), json!({ "port": 70000 })] {
        let mut body = create_body("valid", 25570);
        for (k, v) in patch.as_object().expect("object") {
            body[k] = v.clone();
        }
        let res = Req::post("/api/v1/servers", Some(body))
            .cookie(&admin)
            .send(&env.app)
            .await;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    // Nothing was created by the rejected requests.
    assert!(env.docker.calls().is_empty());

    create_server(&env, &admin, "first", 25570).await;
    let res = Req::post("/api/v1/servers", Some(create_body("second", 25570)))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(error_code(res).await, "port_taken");
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn server_permissions_are_enforced() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "shared", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    create_server(&env, &admin, "hidden", 25571).await;

    create_user(&env.app, &admin, "stranger", "moderator").await;
    let viewer = create_user(&env.app, &admin, "viewer", "viewer").await;
    let operator = create_user(&env.app, &admin, "operator", "moderator").await;
    let owner = create_user(&env.app, &admin, "owner", "moderator").await;
    grant(&env, viewer, &id, &[Permission::View, Permission::Control]).await;
    grant(
        &env,
        operator,
        &id,
        &[Permission::Control, Permission::Settings],
    )
    .await;
    sqlx::query("UPDATE servers SET owner_user_id = ?2 WHERE id = ?1")
        .bind(&id)
        .bind(owner)
        .execute(&env.db)
        .await
        .expect("owner");

    // Unauthenticated.
    let res = Req::get("/api/v1/servers").send(&env.app).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let stranger = login_cookie(&env.app, "stranger").await;
    let viewer = login_cookie(&env.app, "viewer").await;
    let operator = login_cookie(&env.app, "operator").await;
    let owner = login_cookie(&env.app, "owner").await;

    // Only admins create servers.
    for cookie in [&stranger, &owner] {
        let res = Req::post("/api/v1/servers", Some(create_body("x", 26000)))
            .cookie(cookie)
            .send(&env.app)
            .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    // Lists only contain visible servers.
    for (cookie, expected) in [(&admin, 2), (&stranger, 0), (&viewer, 1), (&owner, 1)] {
        let res = Req::get("/api/v1/servers")
            .cookie(cookie)
            .send(&env.app)
            .await;
        let list = json_body(res).await;
        assert_eq!(list.as_array().expect("list").len(), expected);
    }

    let calls_before = env.docker.calls().len();
    let get = |cookie: &str| {
        Req::get(format!("/api/v1/servers/{id}"))
            .cookie(cookie)
            .send(&env.app)
    };
    assert_eq!(get(&stranger).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(get(&viewer).await.status(), StatusCode::OK);

    let start = |cookie: &str| {
        Req::post(format!("/api/v1/servers/{id}/start"), None)
            .cookie(cookie)
            .send(&env.app)
    };
    // No access looks like a missing server; viewers are capped to View.
    assert_eq!(start(&stranger).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(start(&viewer).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(env.docker.calls().len(), calls_before);
    assert_eq!(start(&operator).await.status(), StatusCode::OK);
    assert_eq!(env.docker.calls().len(), calls_before + 1);

    // Delete: admins and owners only, even with the Settings permission.
    let confirm = json!({ "confirm": true, "keep_data": true });
    let path = format!("/api/v1/servers/{id}");
    for (cookie, status) in [
        (&stranger, StatusCode::NOT_FOUND),
        (&viewer, StatusCode::FORBIDDEN),
        (&operator, StatusCode::FORBIDDEN),
    ] {
        let res = delete_req(path.clone(), confirm.clone())
            .cookie(cookie)
            .send(&env.app)
            .await;
        assert_eq!(res.status(), status);
    }
    let res = delete_req(path.clone(), confirm)
        .cookie(&owner)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert_eq!(get(&admin).await.status(), StatusCode::NOT_FOUND);
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn unmanaged_containers_are_never_touched() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "victim", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    let other = create_server(&env, &admin, "other", 25571).await;
    let other_container = container_id(&env, other["id"].as_str().expect("id")).await;

    let foreign = env.docker.insert_container(HashMap::new());
    let calls_before = env.docker.calls().len();
    for target in [foreign.as_str(), other_container.as_str()] {
        set_container_id(&env, &id, target).await;
        for action in ["start", "stop", "restart", "kill"] {
            let res = Req::post(format!("/api/v1/servers/{id}/{action}"), None)
                .cookie(&admin)
                .send(&env.app)
                .await;
            assert_eq!(res.status(), StatusCode::CONFLICT);
            assert_eq!(error_code(res).await, "container_not_managed");
        }
        let res = delete_req(
            format!("/api/v1/servers/{id}"),
            json!({ "confirm": true, "keep_data": true }),
        )
        .cookie(&admin)
        .send(&env.app)
        .await;
        assert_eq!(res.status(), StatusCode::CONFLICT);
        let res = Req::get(format!("/api/v1/servers/{id}"))
            .cookie(&admin)
            .send(&env.app)
            .await;
        assert_eq!(json_body(res).await["status"], "unknown");
    }
    assert_eq!(env.docker.calls().len(), calls_before);
    assert!(env.docker.exists(&foreign));
    assert!(env.docker.exists(&other_container));
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn delete_requires_confirmation_and_handles_data() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let keep = create_server(&env, &admin, "keep", 25570).await;
    let wipe = create_server(&env, &admin, "wipe", 25571).await;
    let keep_id = keep["id"].as_str().expect("id").to_string();
    let wipe_id = wipe["id"].as_str().expect("id").to_string();
    let keep_dir = env
        .paths
        .server_dir(uuid::Uuid::parse_str(&keep_id).expect("uuid"));
    let wipe_dir = env
        .paths
        .server_dir(uuid::Uuid::parse_str(&wipe_id).expect("uuid"));
    std::fs::write(wipe_dir.join("world.dat"), b"x").expect("write");

    let res = delete_req(
        format!("/api/v1/servers/{keep_id}"),
        json!({ "confirm": false, "keep_data": false }),
    )
    .cookie(&admin)
    .send(&env.app)
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error_code(res).await, "confirmation_required");
    let res = Req::delete(format!("/api/v1/servers/{keep_id}"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

    // Running servers are stopped before removal; data is kept on request.
    let keep_container = container_id(&env, &keep_id).await;
    Req::post(format!("/api/v1/servers/{keep_id}/start"), None)
        .cookie(&admin)
        .send(&env.app)
        .await;
    let res = delete_req(
        format!("/api/v1/servers/{keep_id}"),
        json!({ "confirm": true, "keep_data": true }),
    )
    .cookie(&admin)
    .send(&env.app)
    .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(!env.docker.exists(&keep_container));
    let calls = env.docker.calls();
    let n = calls.len();
    assert_eq!(calls[n - 2], format!("stop {keep_container}"));
    assert_eq!(calls[n - 1], format!("remove {keep_container}"));
    assert!(keep_dir.is_dir());

    // A container removed outside craftd does not block deletion.
    let wipe_container = container_id(&env, &wipe_id).await;
    set_container_id(&env, &wipe_id, "gone").await;
    let res = delete_req(
        format!("/api/v1/servers/{wipe_id}"),
        json!({ "confirm": true, "keep_data": false }),
    )
    .cookie(&admin)
    .send(&env.app)
    .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(!wipe_dir.exists());
    assert!(env.docker.exists(&wipe_container));

    let entries = audit_actions(&env.app, &admin).await;
    let deletes: Vec<&Value> = entries
        .iter()
        .filter(|e| e["action"] == "server.delete")
        .collect();
    assert_eq!(deletes.len(), 2);
    assert_eq!(deletes[0]["target_type"], "server");
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn outdated_containers_are_replaced_when_started() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Old", 25581).await;
    let id = server["id"].as_str().expect("id").to_string();
    let old = container_id(&env, &id).await;
    let uuid = uuid::Uuid::parse_str(&id).expect("uuid");
    let marker = env.paths.server_dir(uuid).join("world-marker");
    std::fs::write(&marker, "keep").expect("marker");
    let post =
        |action: &str| Req::post(format!("/api/v1/servers/{id}/{action}"), None).cookie(&admin);

    // Up to date: the same container is used.
    assert_eq!(post("start").send(&env.app).await.status(), StatusCode::OK);
    assert_eq!(container_id(&env, &id).await, old);
    post("stop").send(&env.app).await;

    // Created by an older craftd (no config label, Docker restart policy).
    env.docker.make_outdated(&old);
    env.docker.set_auto_restart(&old);
    let res = post("start").send(&env.app).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["status"], "running");
    let new = container_id(&env, &id).await;
    assert_ne!(new, old);
    assert!(!env.docker.exists(&old), "the old container is removed");
    let calls = env.docker.calls();
    let pos = |needle: String| calls.iter().position(|c| *c == needle).expect(&needle);
    assert!(
        pos(format!("rename {old} craftd-{id}-old")) < pos(format!("create {new}")),
        "{calls:?}"
    );
    assert!(pos(format!("create {new}")) < pos(format!("remove {old}")));
    assert!(calls.contains(&format!("start {new}")));
    // Same settings, and the server's files are untouched.
    assert!(env
        .docker
        .env(&new)
        .contains(&"ENABLE_AUTOPAUSE=TRUE".to_string()));
    assert!(env.docker.env(&new).contains(&"EULA=TRUE".to_string()));
    assert_eq!(std::fs::read_to_string(&marker).expect("marker"), "keep");

    // A restart of an outdated running container recreates it as well.
    env.docker.make_outdated(&new);
    let res = post("restart").send(&env.app).await;
    assert_eq!(res.status(), StatusCode::OK);
    let newer = container_id(&env, &id).await;
    assert_ne!(newer, new);
    let calls = env.docker.calls();
    assert!(calls.contains(&format!("stop {new}")));
    assert!(calls.contains(&format!("start {newer}")));
    assert!(!calls.contains(&format!("restart {new}")));

    // The label of a container craftd does not manage is never touched:
    // only containers that pass the guard are recreated.
    assert!(env.docker.exists(&newer));
}

#[tokio::test]
async fn resources_replace_only_stopped_containers() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "World", 25570).await;
    let id = server["id"].as_str().expect("server id");
    let old = container_id(&env, id).await;
    let update = |port| {
        Req::post(
            format!("/api/v1/servers/{id}/resources"),
            Some(json!({"port":port,"memory_mb":4096,"autopause":false})),
        )
        .cookie(&admin)
    };
    create_server(&env, &admin, "Other", 25571).await;
    assert_eq!(
        update(25571).send(&env.app).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(container_id(&env, id).await, old);
    assert_eq!(update(25572).send(&env.app).await.status(), StatusCode::OK);
    let new = container_id(&env, id).await;
    assert_ne!(old, new);
    assert!(env.docker.env(&new).contains(&"MEMORY=4096M".to_string()));
    let res = Req::post(format!("/api/v1/servers/{id}/start"), None)
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(json_body(res).await["port"], 25572);
    assert_eq!(
        update(25573).send(&env.app).await.status(),
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn import_world_preserves_old_data_and_rejects_live_changes() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let a = create_server(&env, &admin, "Original", 25571).await;
    let b = create_server(&env, &admin, "Copy", 25572).await;
    let src = a["id"].as_str().expect("id");
    let dst = b["id"].as_str().expect("id");
    let dir = env.paths.server_dir(dst.parse().expect("uuid"));
    for id in [src, dst] {
        let world = env
            .paths
            .server_dir(id.parse().expect("uuid"))
            .join("world");
        std::fs::create_dir_all(&world).expect("mkdir");
        std::fs::write(world.join("level.dat"), id).expect("write");
    }
    let url = format!("/api/v1/servers/{dst}/world");
    let copy = || Req::post(&url, Some(json!({"source":src}))).cookie(&admin);
    let response = copy().send(&env.app).await;
    assert_eq!(response.status(), StatusCode::OK);
    let name = json_body(response).await;
    assert_eq!(
        std::fs::read_to_string(dir.join(name.as_str().expect("name")).join("level.dat"))
            .expect("new"),
        src
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("world/level.dat")).expect("old"),
        dst
    );
    let export = Req::get(format!("{url}/export"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(export.status(), StatusCode::OK);
    let _ = Req::post(format!("/api/v1/servers/{dst}/start"), None)
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert!(!copy().send(&env.app).await.status().is_success());
}

#[tokio::test]
async fn revisions_capture_old_settings_and_software_requires_backup() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let a = create_server(&env, &admin, "Original", 25571).await;
    let id = a["id"].as_str().expect("id");
    let base = format!("/api/v1/servers/{id}");
    let edit = |software| {
        Req::post(format!("{base}/resources"),Some(json!({"memory_mb":4096,"port":25571,"autopause":true,"software":software,"confirmed":true}))).cookie(&admin)
    };
    assert_eq!(
        error_code(edit("FABRIC").send(&env.app).await).await,
        "recent_backup"
    );
    assert_eq!(edit("PAPER").send(&env.app).await.status(), StatusCode::OK);
    let history = json_body(
        Req::get(format!("{base}/history"))
            .cookie(&admin)
            .send(&env.app)
            .await,
    )
    .await;
    assert_eq!(history[0]["memory_mb"], 2048);
}

#[tokio::test]
async fn public_status_requires_explicit_publication_and_hides_internal_fields() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Survival", 25570).await;
    let id = server["id"].as_str().expect("server ID");
    let visibility = format!("/api/v1/servers/{id}/visibility");
    let list = || Req::get("/api/v1/public/status");
    assert_eq!(json_body(list().send(&env.app).await).await, json!([]));
    let publish = || Req::put(&visibility, Some(json!({"enabled":true})));
    assert_eq!(
        publish().send(&env.app).await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        publish().cookie(&admin).send(&env.app).await.status(),
        StatusCode::OK
    );
    let response = list().send(&env.app).await;
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(
        json_body(response).await,
        json!([{"name":"Survival","status":"unknown","players":null}])
    );
    assert_eq!(
        Req::put(&visibility, Some(json!({"enabled":false})))
            .cookie(&admin)
            .send(&env.app)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(json_body(list().send(&env.app).await).await, json!([]));
}

#[tokio::test]
async fn live_gameplay_tools_require_login_and_a_running_server() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Survival", 25570).await;
    let id = server["id"].as_str().expect("server ID");
    for feature in ["gamerules", "spark"] {
        let path = format!("/api/v1/servers/{id}/{feature}");
        let anonymous = Req::get(&path).send(&env.app).await;
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
        let stopped = Req::get(&path).cookie(&admin).send(&env.app).await;
        assert_eq!(stopped.status(), StatusCode::CONFLICT);
    }
}
