//! Integration tests for background creation, live status and versions.

use super::servers::{create_body, create_server, grant, wait_for_status};
use super::*;
use crate::{
    auth::permissions::Permission,
    docker::{ContainerState, ContainerStats, Health},
    minecraft::ping::testing::serve_status,
};

async fn server_container(env: &TestEnv, id: &str) -> String {
    super::servers::container_id(env, id).await
}

async fn live(env: &TestEnv, cookie: &str) -> Vec<Value> {
    let res = Req::get("/api/v1/servers/status")
        .cookie(cookie)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    json_body(res).await.as_array().expect("list").clone()
}

#[tokio::test]
async fn create_returns_while_the_image_is_pulled() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let gate = env.docker.gate_pulls();

    let res = Req::post("/api/v1/servers", Some(create_body("slow", 25570)))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let server = json_body(res).await;
    let id = server["id"].as_str().expect("id").to_string();
    assert_eq!(server["status"], "creating");

    // Visible everywhere as "creating"; no container yet.
    let rows = live(&env, &admin).await;
    assert_eq!(rows[0]["status"], "creating");
    let res = Req::get("/api/v1/servers")
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(json_body(res).await[0]["status"], "creating");
    assert!(env.docker.calls().is_empty());

    // Lifecycle actions need a container; deleting waits for the creation.
    let res = Req::post(format!("/api/v1/servers/{id}/start"), None)
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let res = super::servers::delete_req(
        format!("/api/v1/servers/{id}"),
        json!({ "confirm": true, "keep_data": false }),
    )
    .cookie(&admin)
    .send(&env.app)
    .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(error_code(res).await, "server_creating");

    gate.notify_one();
    wait_for_status(&env, &admin, &id, "stopped").await;
    assert_eq!(env.docker.pulled(), [crate::docker::IMAGE]);
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn failed_creation_is_reported_and_can_be_deleted() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    env.docker.fail_pulls();

    let res = Req::post("/api/v1/servers", Some(create_body("broken", 25570)))
        .cookie(&admin)
        .send(&env.app)
        .await;
    let id = json_body(res).await["id"].as_str().expect("id").to_string();
    wait_for_status(&env, &admin, &id, "failed").await;

    let res = super::servers::delete_req(
        format!("/api/v1/servers/{id}"),
        json!({ "confirm": true, "keep_data": false }),
    )
    .cookie(&admin)
    .send(&env.app)
    .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(live(&env, &admin).await.is_empty());
    // The port is free again.
    env.docker.gate_pulls().notify_one();
    let res = Req::post("/api/v1/servers", Some(create_body("again", 25570)))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn live_status_covers_states_players_and_resources() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;

    // A fake Minecraft server on the port the panel publishes.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let connections = serve_status(listener, r#"{"players":{"max":20,"online":3}}"#);

    let server = create_server(&env, &admin, "live", port).await;
    let id = server["id"].as_str().expect("id").to_string();
    let uuid = uuid::Uuid::parse_str(&id).expect("uuid");
    let container = server_container(&env, &id).await;
    env.docker.set_stats(
        &container,
        ContainerStats {
            cpu_total_ns: 5_000_000_000,
            memory_used_bytes: 1500 * 1024 * 1024,
            memory_limit_bytes: 2560 * 1024 * 1024,
            ..Default::default()
        },
    );

    // Stopped: no players, no resources.
    let rows = live(&env, &admin).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], id);
    assert_eq!(rows[0]["status"], "stopped");
    assert!(rows[0]["players_online"].is_null());
    assert!(rows[0]["memory_used_mb"].is_null());
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 0);

    // Still starting (health check pending): resources, but no ping yet.
    env.docker
        .set_container_state(&container, ContainerState::Running, Health::Starting);
    let rows = live(&env, &admin).await;
    assert_eq!(rows[0]["status"], "starting");
    assert_eq!(rows[0]["memory_used_mb"], 1500);
    assert!(rows[0]["players_online"].is_null());
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 0);

    // Running: players from the server list ping, memory from stats. The CPU
    // value needs a second sample.
    env.docker
        .set_container_state(&container, ContainerState::Running, Health::Healthy);
    let rows = live(&env, &admin).await;
    assert_eq!(rows[0]["status"], "running");
    assert_eq!(rows[0]["players_online"], 3);
    assert_eq!(rows[0]["players_max"], 20);
    assert_eq!(rows[0]["memory_used_mb"], 1500);
    assert_eq!(rows[0]["memory_limit_mb"], 2560);
    assert!(rows[0]["cpu_percent"].is_null());
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 1);
    let res = Req::get(format!("/api/v1/servers/{id}/status"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["players_online"], 3);
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 2);

    // Sleeping (autopause): detected from the marker file, and the server is
    // never contacted, because that would wake it up.
    let marker = env.paths.server_dir(uuid).join(crate::docker::SLEEP_MARKER);
    std::fs::write(&marker, b"").expect("marker");
    let rows = live(&env, &admin).await;
    assert_eq!(rows[0]["status"], "sleeping");
    assert!(rows[0]["players_online"].is_null());
    assert!(rows[0]["cpu_percent"].is_null());
    assert_eq!(rows[0]["memory_used_mb"], 1500);
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 2);
    let res = Req::get(format!("/api/v1/servers/{id}"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(json_body(res).await["status"], "sleeping");

    // A stale marker does not matter once the container is stopped.
    env.docker
        .set_container_state(&container, ContainerState::Exited, Health::None);
    assert_eq!(live(&env, &admin).await[0]["status"], "stopped");

    // Docker failing to deliver stats leaves the other fields intact.
    env.docker
        .set_container_state(&container, ContainerState::Running, Health::Healthy);
    std::fs::remove_file(&marker).expect("remove marker");
    let other = create_server(&env, &admin, "nostats", port + 1).await;
    let other_container = server_container(&env, other["id"].as_str().expect("id")).await;
    env.docker
        .set_container_state(&other_container, ContainerState::Running, Health::Healthy);
    let rows = live(&env, &admin).await;
    let row = rows
        .iter()
        .find(|r| r["id"] == other["id"])
        .expect("second server");
    assert_eq!(row["status"], "running");
    assert!(row["memory_used_mb"].is_null());
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn live_status_and_permissions_respect_visibility() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let shared = create_server(&env, &admin, "shared", 25570).await;
    let hidden = create_server(&env, &admin, "hidden", 25571).await;
    let shared_id = shared["id"].as_str().expect("id").to_string();
    let hidden_id = hidden["id"].as_str().expect("id").to_string();

    create_user(&env.app, &admin, "stranger", "moderator").await;
    let viewer = create_user(&env.app, &admin, "viewer", "viewer").await;
    let operator = create_user(&env.app, &admin, "operator", "moderator").await;
    grant(&env, viewer, &shared_id, &[Permission::View]).await;
    grant(
        &env,
        operator,
        &shared_id,
        &[Permission::Control, Permission::Console],
    )
    .await;

    // Nothing without a session.
    let res = Req::get("/api/v1/servers/status").send(&env.app).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let stranger = login_cookie(&env.app, "stranger").await;
    let viewer = login_cookie(&env.app, "viewer").await;
    let operator = login_cookie(&env.app, "operator").await;
    assert_eq!(live(&env, &admin).await.len(), 2);
    assert!(live(&env, &stranger).await.is_empty());
    for cookie in [&viewer, &operator] {
        let rows = live(&env, cookie).await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], shared_id);
    }
    // Single status: no access looks like a missing server.
    for (cookie, id, status) in [
        (&stranger, &shared_id, StatusCode::NOT_FOUND),
        (&viewer, &hidden_id, StatusCode::NOT_FOUND),
        (&viewer, &shared_id, StatusCode::OK),
    ] {
        let res = Req::get(format!("/api/v1/servers/{id}/status"))
            .cookie(cookie)
            .send(&env.app)
            .await;
        assert_eq!(res.status(), status);
    }

    // Effective permissions are part of the server data.
    let permissions_of = |cookie: String| {
        let app = env.app.clone();
        let id = shared_id.clone();
        async move {
            let res = Req::get(format!("/api/v1/servers/{id}"))
                .cookie(&cookie)
                .send(&app)
                .await;
            let body = json_body(res).await;
            (body["permissions"].clone(), body["can_delete"].clone())
        }
    };
    assert_eq!(
        permissions_of(viewer.clone()).await,
        (json!(["view"]), json!(false))
    );
    assert_eq!(
        permissions_of(operator.clone()).await,
        (json!(["view", "console", "control"]), json!(false))
    );
    let (all, deletable) = permissions_of(admin.clone()).await;
    assert_eq!(all.as_array().expect("list").len(), 7);
    assert_eq!(deletable, true);
    let res = Req::get("/api/v1/servers")
        .cookie(&operator)
        .send(&env.app)
        .await;
    assert_eq!(
        json_body(res).await[0]["permissions"],
        json!(["view", "console", "control"])
    );
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn minecraft_versions_are_filtered_and_cached() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let fetches = || {
        env.manifest
            .fetches
            .load(std::sync::atomic::Ordering::SeqCst)
    };

    let res = Req::get("/api/v1/minecraft/versions").send(&env.app).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(fetches(), 0);

    let ids = |body: &Value| -> Vec<String> {
        body["versions"]
            .as_array()
            .expect("versions")
            .iter()
            .map(|v| v["id"].as_str().expect("id").to_string())
            .collect()
    };
    let res = Req::get("/api/v1/minecraft/versions")
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = json_body(res).await;
    assert_eq!(body["latest_release"], "1.21.4");
    assert_eq!(ids(&body), ["1.21.4", "1.20.1"]);
    assert_eq!(body["versions"][0]["type"], "release");

    // Snapshots on request; ids a server cannot be created with are left
    // out, and so are old alpha/beta versions.
    let res = Req::get("/api/v1/minecraft/versions?snapshots=true")
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(ids(&json_body(res).await), ["25w02a", "1.21.4", "1.20.1"]);
    // The manifest was fetched once for all requests.
    assert_eq!(fetches(), 1);

    let res = Req::get("/api/v1/minecraft/versions?snapshots=maybe")
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn minecraft_versions_report_unavailable_upstream() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    *env.manifest.body.lock().expect("lock") = None;
    let res = Req::get("/api/v1/minecraft/versions")
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(error_code(res).await, "versions_unavailable");
}
