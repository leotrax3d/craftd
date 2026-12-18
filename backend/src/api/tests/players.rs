//! Integration tests for the player list endpoints.

use super::servers::{container_id, create_server, grant};
use super::*;
use crate::{
    auth::permissions::Permission,
    docker::{ContainerState, Health},
};

struct Setup {
    env: TestEnv,
    id: String,
    admin: String,
    base: String,
}

async fn setup() -> Setup {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Survival", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    let base = format!("/api/v1/servers/{id}/players");
    Setup {
        env,
        id,
        admin,
        base,
    }
}

fn server_dir(s: &Setup) -> std::path::PathBuf {
    s.env.paths.server_dir(s.id.parse().expect("uuid"))
}

async fn add(s: &Setup, list: &str, body: Value) -> Response {
    Req::post(format!("{}/{list}", s.base), Some(body))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await
}

#[tokio::test]
async fn stopped_server_is_edited_through_files() {
    let s = setup().await;
    std::fs::create_dir_all(server_dir(&s)).expect("mkdir");
    std::fs::write(
        server_dir(&s).join("ops.json"),
        r#"[{"uuid":"00000000-0000-0000-0000-000000000001","name":"Old","level":2,"extra":true}]"#,
    )
    .expect("write");

    let res = add(&s, "whitelist", json!({ "name": "Alice" })).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["method"], "files");
    let res = add(&s, "bans", json!({ "name": "Eve", "reason": "griefing" })).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        add(&s, "ops", json!({ "name": "Bob" })).await.status(),
        StatusCode::OK
    );

    let res = Req::get(&s.base).cookie(&s.admin).send(&s.env.app).await;
    assert_eq!(res.status(), StatusCode::OK);
    let view = json_body(res).await;
    assert_eq!(view["method"], "files");
    assert_eq!(view["online"], Value::Null);
    assert_eq!(view["whitelist"][0]["name"], "Alice");
    assert_eq!(view["bans"][0]["reason"], "griefing");
    assert_eq!(view["ops"].as_array().expect("ops").len(), 2);

    // The unknown field of the existing entry is still in the file.
    let raw = std::fs::read_to_string(server_dir(&s).join("ops.json")).expect("read");
    assert!(raw.contains("\"extra\": true"), "{raw}");

    let res = Req::delete(format!("{}/ops/old", s.base))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let res = Req::delete(format!("{}/ops/old", s.base))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let actions: Vec<String> = audit_actions(&s.env.app, &s.admin)
        .await
        .iter()
        .map(|e| e["action"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(actions.contains(&"server.player_add".to_string()));
    assert!(actions.contains(&"server.player_remove".to_string()));
}

#[tokio::test]
async fn recently_seen_players_are_suggested_newest_first() {
    let s = setup().await;
    for (name, joined, left) in [("Old", 100, 200), ("New", 300, 400), ("Open", 500, 0)] {
        sqlx::query(
            "INSERT INTO player_sessions (server_id, name, joined_at, left_at)
             VALUES (?1, ?2, ?3, NULLIF(?4, 0))",
        )
        .bind(&s.id)
        .bind(name)
        .bind(joined)
        .bind(left)
        .execute(&s.env.db)
        .await
        .expect("session");
    }
    let res = Req::get(&s.base).cookie(&s.admin).send(&s.env.app).await;
    assert_eq!(
        json_body(res).await["recent"],
        json!(["Open", "New", "Old"])
    );

    // Same permission as the lists: a viewer without `players` is refused.
    let viewer_id = create_user(&s.env.app, &s.admin, "viewer", "viewer").await;
    grant(&s.env, viewer_id, &s.id, &[Permission::View]).await;
    let viewer = login_cookie(&s.env.app, "viewer").await;
    let res = Req::get(&s.base).cookie(&viewer).send(&s.env.app).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn running_server_uses_rcon() {
    let s = setup().await;
    let container = container_id(&s.env, &s.id).await;
    s.env
        .docker
        .set_container_state(&container, ContainerState::Running, Health::Healthy);
    // The fake container has no IP, so RCON is unreachable: that proves the
    // RCON path was chosen, and nothing was written to the files.
    let res = add(&s, "whitelist", json!({ "name": "Alice" })).await;
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(error_code(res).await, "rcon_unavailable");
    assert!(!server_dir(&s).join("whitelist.json").exists());

    let res = Req::post(format!("{}/kick", s.base), Some(json!({ "name": "Alice" })))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(error_code(res).await, "rcon_unavailable");
}

#[tokio::test]
async fn busy_server_refuses_changes_and_kick_needs_running() {
    let s = setup().await;
    let container = container_id(&s.env, &s.id).await;
    s.env
        .docker
        .set_container_state(&container, ContainerState::Running, Health::Starting);
    let res = add(&s, "whitelist", json!({ "name": "Alice" })).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(error_code(res).await, "server_busy");

    s.env
        .docker
        .set_container_state(&container, ContainerState::Exited, Health::None);
    let res = Req::post(format!("{}/kick", s.base), Some(json!({ "name": "Alice" })))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(error_code(res).await, "server_not_running");
}

#[tokio::test]
async fn invalid_input_is_rejected() {
    let s = setup().await;
    for name in [
        "ab",
        "has space",
        "semi;colon",
        "waytoolongplayername",
        "a\nb",
    ] {
        let res = add(&s, "whitelist", json!({ "name": name })).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{name:?}");
        assert_eq!(error_code(res).await, "invalid_player_name");
    }
    let res = add(&s, "bans", json!({ "name": "Eve", "reason": "a\nop Eve" })).await;
    assert_eq!(error_code(res).await, "invalid_reason");
    let res = Req::delete(format!("{}/ops/bad;name", s.base))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(error_code(res).await, "invalid_player_name");
    let res = add(&s, "motd", json!({ "name": "Alice" })).await;
    assert!(res.status().is_client_error());
    // Unknown Mojang account.
    let res = add(&s, "whitelist", json!({ "name": "Nobody" })).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(error_code(res).await, "player_not_found");
}

#[tokio::test]
async fn players_permission_is_required() {
    let s = setup().await;
    let app = &s.env.app;
    let uid = create_user(app, &s.admin, "mod", "moderator").await;
    let cookie = login_cookie(app, "mod").await;
    grant(&s.env, uid, &s.id, &[Permission::View, Permission::Console]).await;

    let denied = [
        Req::get(&s.base),
        Req::post(
            format!("{}/whitelist", s.base),
            Some(json!({ "name": "Alice" })),
        ),
        Req::delete(format!("{}/whitelist/Alice", s.base)),
        Req::post(format!("{}/kick", s.base), Some(json!({ "name": "Alice" }))),
    ];
    for req in denied {
        let res = req.cookie(&cookie).send(app).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }
    assert!(!server_dir(&s).join("whitelist.json").exists());

    // Without a session: 401.
    let res = Req::get(&s.base).send(app).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    grant_players(&s, uid).await;
    let res = Req::get(&s.base).cookie(&cookie).send(app).await;
    assert_eq!(res.status(), StatusCode::OK);
}

async fn grant_players(s: &Setup, uid: i64) {
    sqlx::query("UPDATE server_permissions SET permissions = permissions | ?2 WHERE user_id = ?1")
        .bind(uid)
        .bind(Permission::Players as i64)
        .execute(&s.env.db)
        .await
        .expect("grant");
}

async fn online_source(s: &Setup) -> Value {
    let res = Req::get(&s.base).cookie(&s.admin).send(&s.env.app).await;
    assert_eq!(res.status(), StatusCode::OK);
    let view = json_body(res).await;
    assert_eq!(view["online"], Value::Null);
    view["online_source"].clone()
}

#[tokio::test]
async fn online_list_tells_not_running_from_not_answering() {
    let s = setup().await;
    let container = container_id(&s.env, &s.id).await;
    assert_eq!(online_source(&s).await, "not_running");

    // Up, but the fake container has no address, so neither RCON nor the
    // ping can answer: a failure of its own, not "not running".
    s.env
        .docker
        .set_container_state(&container, ContainerState::Running, Health::Healthy);
    assert_eq!(online_source(&s).await, "unavailable");

    // A server whose health check is still starting has players too.
    s.env
        .docker
        .set_container_state(&container, ContainerState::Running, Health::Starting);
    assert_eq!(online_source(&s).await, "unavailable");

    s.env
        .docker
        .set_container_state(&container, ContainerState::Exited, Health::None);
    assert_eq!(online_source(&s).await, "not_running");
}

#[tokio::test]
async fn inventory_requires_players_and_writes_also_need_console() {
    let s = setup().await;
    let app = &s.env.app;
    let path = format!("/api/v1/servers/{}/inventory/Alex", s.id);
    let uid = create_user(app, &s.admin, "helper", "moderator").await;
    let cookie = login_cookie(app, "helper").await;
    grant(&s.env, uid, &s.id, &[Permission::Players]).await;
    let read = Req::get(&path).cookie(&cookie).send(app).await;
    assert_eq!(error_code(read).await, "server_not_running");
    let edit = || {
        Req::post(
            &path,
            Some(json!({"slot":0,"count":0,"item":null,"expected":null})),
        )
        .cookie(&cookie)
    };
    assert_eq!(edit().send(app).await.status(), StatusCode::FORBIDDEN);
    let other = create_user(app, &s.admin, "other", "moderator").await;
    grant(&s.env, other, &s.id, &[Permission::Console]).await;
    let other_cookie = login_cookie(app, "other").await;
    let read = Req::get(&path).cookie(&other_cookie).send(app).await;
    assert_eq!(read.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn profile_and_chunk_map_read_local_world() {
    let s = setup().await;
    let dir = server_dir(&s);
    let uuid = uuid::Uuid::nil();
    std::fs::create_dir_all(dir.join("world/stats")).expect("mkdir");
    std::fs::create_dir_all(dir.join("world/region")).expect("mkdir");
    std::fs::write(
        dir.join("usercache.json"),
        json!([{"name":"Sam","uuid":uuid}]).to_string(),
    )
    .expect("write");
    std::fs::write(
        dir.join(format!("world/stats/{uuid}.json")),
        json!({"stats":{"minecraft:custom":{"minecraft:play_time":24000,"minecraft:deaths":4}}})
            .to_string(),
    )
    .expect("write");
    let mut header = [0; 4096];
    header[3] = 1;
    std::fs::write(dir.join("world/region/r.-1.0.mca"), header).expect("write");
    let get =
        |suffix: &str| Req::get(format!("/api/v1/servers/{}/{suffix}", s.id)).cookie(&s.admin);
    let profile = json_body(get("profile/Sam").send(&s.env.app).await).await;
    assert_eq!(
        profile,
        json!({"deaths":4,"seconds":1200,"mobKills":0,"playerKills":0,"walkedMeters":0,"jumps":0})
    );
    let map = json_body(get("map?x=-1&z=0").send(&s.env.app).await).await;
    assert_eq!(map["chunks"], json!([[-512, 0]]));
}
