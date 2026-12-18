//! The create wizard's backend: initial settings, icon and first players.

use std::io::Cursor;

use base64::Engine;
use image::{ImageFormat, Rgba, RgbaImage};

use super::servers::{create_body, grant, wait_for_status};
use super::*;
use crate::auth::permissions::Permission;

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    RgbaImage::from_pixel(w, h, Rgba([20, 120, 200, 255]))
        .write_to(&mut out, ImageFormat::Png)
        .expect("png");
    out.into_inner()
}

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn full_body(name: &str, port: u16) -> Value {
    let mut body = create_body(name, port);
    body["description"] = json!("&6Welcome &lhome");
    body["icon"] = json!(b64(&png(100, 80)));
    body["world"] = json!({
        "level_name": "survival",
        "seed": "4711",
        "world_type": "flat",
        "generate_structures": false,
    });
    body["gameplay"] = json!({
        "gamemode": "creative",
        "difficulty": "peaceful",
        "max_players": 10,
        "view_distance": 8,
        "command_blocks": true,
    });
    body["access"] = json!({
        "whitelist": true,
        "ops": ["Alice"],
        "whitelist_players": ["Bob", "alice"],
    });
    body
}

async fn create(env: &TestEnv, admin: &str, body: Value) -> Response {
    Req::post("/api/v1/servers", Some(body))
        .cookie(admin)
        .send(&env.app)
        .await
}

async fn server_count(env: &TestEnv, admin: &str) -> usize {
    let res = Req::get("/api/v1/servers")
        .cookie(admin)
        .send(&env.app)
        .await;
    json_body(res).await.as_array().expect("list").len()
}

fn read_json(path: std::path::PathBuf) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("json")
}

async fn send_bytes(
    env: &TestEnv,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Vec<u8>,
) -> Response {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .extension(ConnectInfo(SocketAddr::from(([10, 0, 0, 1], 40000))))
        .body(Body::from(body))
        .expect("request");
    env.app.clone().oneshot(req).await.expect("response")
}

#[tokio::test]
async fn wizard_settings_are_written_before_the_first_start() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let res = create(&env, &admin, full_body("Wizard", 25570)).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let server = json_body(res).await;
    let id = server["id"].as_str().expect("id").to_string();
    wait_for_status(&env, &admin, &id, "stopped").await;
    let dir = env.paths.server_dir(id.parse().expect("uuid"));

    let props = std::fs::read_to_string(dir.join("server.properties")).expect("properties");
    for line in [
        "motd=\\u00a76Welcome \\u00a7lhome",
        "level-name=survival",
        "level-seed=4711",
        "level-type=minecraft:flat",
        "generate-structures=false",
        "gamemode=creative",
        "difficulty=peaceful",
        "max-players=10",
        "view-distance=8",
        "enable-command-block=true",
        "white-list=true",
        "enforce-whitelist=true",
    ] {
        assert!(props.lines().any(|l| l == line), "missing {line}\n{props}");
    }
    // Managed keys are left to the container.
    assert!(!props.contains("rcon") && !props.contains("server-port"));

    let ops = read_json(dir.join("ops.json"));
    assert_eq!(ops.as_array().expect("ops").len(), 1);
    assert_eq!(ops[0]["name"], "Alice");
    // The whitelist has Bob and the operator, once each.
    let wl = read_json(dir.join("whitelist.json"));
    let mut names: Vec<&str> = wl
        .as_array()
        .expect("whitelist")
        .iter()
        .map(|e| e["name"].as_str().expect("name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Alice", "Bob"]);

    // The icon is a fresh 64x64 PNG, shown through the API.
    let icon = image::open(dir.join("server-icon.png")).expect("icon");
    assert_eq!((icon.width(), icon.height()), (64, 64));
    let res = Req::get(format!("/api/v1/servers/{id}"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert!(json_body(res).await["icon"].is_i64());
    let res = Req::get(format!("/api/v1/servers/{id}/icon"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(res.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");

    // The audit entry lists what was set, not the MOTD text or other values.
    let entries = audit_actions(&env.app, &admin).await;
    let created = entries
        .iter()
        .find(|e| e["action"] == "server.create")
        .expect("create entry");
    let details = created["details"].as_str().expect("details");
    assert!(
        details.contains("icon") && details.contains("ops: Alice"),
        "{details}"
    );
    assert!(
        !details.contains("Welcome") && !details.contains("4711"),
        "{details}"
    );
}

#[tokio::test]
async fn offline_servers_use_offline_uuids() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let mut body = create_body("Lan", 25571);
    // Not an account at Mojang, but fine without online mode.
    body["access"] = json!({ "online_mode": false, "ops": ["Nobody"] });
    let res = create(&env, &admin, body).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let id = json_body(res).await["id"].as_str().expect("id").to_string();
    let dir = env.paths.server_dir(id.parse().expect("uuid"));
    let ops = read_json(dir.join("ops.json"));
    assert_eq!(
        ops[0]["uuid"],
        crate::players::offline_uuid("Nobody").to_string()
    );
    let props = std::fs::read_to_string(dir.join("server.properties")).expect("properties");
    assert!(props.lines().any(|l| l == "online-mode=false"));
}

#[tokio::test]
async fn bad_wizard_input_creates_nothing() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let big_icon = b64(&vec![0u8; crate::icon::MAX_INPUT_BYTES + 1]);
    let cases: Vec<(&str, Value, StatusCode, &str)> = vec![
        (
            "unknown account",
            json!({"access": {"ops": ["Nobody"]}}),
            StatusCode::NOT_FOUND,
            "player_not_found",
        ),
        (
            "bad name",
            json!({"access": {"ops": ["a b;op"]}}),
            StatusCode::BAD_REQUEST,
            "invalid_player_name",
        ),
        (
            "too many",
            json!({"access": {"whitelist_players": (0..21).map(|i| format!("Player{i:02}")).collect::<Vec<_>>()}}),
            StatusCode::BAD_REQUEST,
            "too_many_players",
        ),
        (
            "view distance",
            json!({"gameplay": {"view_distance": 2}}),
            StatusCode::BAD_REQUEST,
            "invalid_property",
        ),
        (
            "level name",
            json!({"world": {"level_name": "../escape"}}),
            StatusCode::BAD_REQUEST,
            "invalid_property",
        ),
        (
            "seed",
            json!({"world": {"seed": "a\nb"}}),
            StatusCode::BAD_REQUEST,
            "invalid_property",
        ),
        (
            "motd",
            json!({"description": "x".repeat(201)}),
            StatusCode::BAD_REQUEST,
            "invalid_property",
        ),
        (
            "difficulty",
            json!({"gameplay": {"difficulty": "nightmare"}}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "",
        ),
        (
            "icon text",
            json!({"icon": b64(b"just text")}),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "icon_unsupported",
        ),
        (
            "icon base64",
            json!({"icon": "***"}),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "icon_unsupported",
        ),
        (
            "icon size",
            json!({"icon": big_icon}),
            StatusCode::PAYLOAD_TOO_LARGE,
            "icon_too_large",
        ),
        (
            "icon dims",
            json!({"icon": b64(&png(8, 8))}),
            StatusCode::BAD_REQUEST,
            "icon_dimensions",
        ),
    ];
    for (name, extra, status, code) in cases {
        let mut body = create_body("Nope", 25572);
        for (k, v) in extra.as_object().expect("object") {
            body[k] = v.clone();
        }
        let res = create(&env, &admin, body).await;
        assert_eq!(res.status(), status, "{name}");
        if !code.is_empty() {
            assert_eq!(error_code(res).await, code, "{name}");
        }
    }
    assert_eq!(server_count(&env, &admin).await, 0);
    let servers = env.paths.data_dir.join("servers");
    let leftovers = std::fs::read_dir(servers).map(|d| d.count()).unwrap_or(0);
    assert_eq!(leftovers, 0);
    // The port is still free.
    let res = create(&env, &admin, create_body("Fine", 25572)).await;
    assert_eq!(res.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn only_admins_create_servers_with_wizard_settings() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    create_user(&env.app, &admin, "mod", "moderator").await;
    let moderator = login_cookie(&env.app, "mod").await;
    let res = create(&env, &moderator, full_body("Wizard", 25573)).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = create(&env, "", full_body("Wizard", 25573)).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn first_start_happens_on_request() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let mut body = create_body("Auto", 25574);
    body["start_after_create"] = json!(true);
    let res = create(&env, &admin, body).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let id = json_body(res).await["id"].as_str().expect("id").to_string();
    wait_for_status(&env, &admin, &id, "running").await;
    let entries = audit_actions(&env.app, &admin).await;
    assert!(entries
        .iter()
        .any(|e| e["action"] == "server.start" && e["details"] == "after create"));

    // Without the flag the server stays stopped.
    let res = create(&env, &admin, create_body("Manual", 25575)).await;
    let id = json_body(res).await["id"].as_str().expect("id").to_string();
    wait_for_status(&env, &admin, &id, "stopped").await;
}

#[tokio::test]
async fn autostart_choice_is_stored() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let uuid = |v: &serde_json::Value| v["id"].as_str().expect("id").parse().expect("uuid");

    // On by default; a server started at creation is meant to keep running.
    let mut body = create_body("Boot", 25577);
    body["start_after_create"] = json!(true);
    let id: uuid::Uuid = uuid(&json_body(create(&env, &admin, body).await).await);
    wait_for_status(&env, &admin, &id.to_string(), "running").await;
    assert!(db::autostart::autostart(&env.state.db, id)
        .await
        .expect("read"));
    assert!(db::autostart::is_due(&env.state.db, id)
        .await
        .expect("read"));

    // The wizard can switch it off.
    let mut body = create_body("NoBoot", 25578);
    body["start_after_create"] = json!(true);
    body["autostart"] = json!(false);
    let id: uuid::Uuid = uuid(&json_body(create(&env, &admin, body).await).await);
    wait_for_status(&env, &admin, &id.to_string(), "running").await;
    assert!(!db::autostart::autostart(&env.state.db, id)
        .await
        .expect("read"));
    assert!(!db::autostart::is_due(&env.state.db, id)
        .await
        .expect("read"));
}

#[tokio::test]
async fn icon_can_be_changed_later() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let res = create(&env, &admin, create_body("Icons", 25576)).await;
    let id = json_body(res).await["id"].as_str().expect("id").to_string();
    wait_for_status(&env, &admin, &id, "stopped").await;
    let uri = format!("/api/v1/servers/{id}/icon");
    let dir = env.paths.server_dir(id.parse().expect("uuid"));

    // No icon yet.
    let res = Req::get(&uri).cookie(&admin).send(&env.app).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(error_code(res).await, "icon_not_found");

    // Anything but a PNG, JPEG or WebP is refused, whatever it calls itself.
    for (data, status, code) in [
        (
            b"GIF89a....".to_vec(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "icon_unsupported",
        ),
        (
            b"<svg/>".to_vec(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "icon_unsupported",
        ),
        (png(8, 8), StatusCode::BAD_REQUEST, "icon_dimensions"),
        (
            png(100, 100)[..200].to_vec(),
            StatusCode::BAD_REQUEST,
            "icon_invalid",
        ),
    ] {
        let res = send_bytes(&env, "PUT", &uri, &admin, data).await;
        assert_eq!(res.status(), status, "{code}");
        assert_eq!(error_code(res).await, code);
    }
    // Far over the limit: stopped by the body limit before it is read.
    let res = send_bytes(&env, "PUT", &uri, &admin, vec![0u8; 3 << 20]).await;
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert!(!dir.join("server-icon.png").exists());

    let res = send_bytes(&env, "PUT", &uri, &admin, png(256, 256)).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let icon = image::open(dir.join("server-icon.png")).expect("icon");
    assert_eq!((icon.width(), icon.height()), (64, 64));
    let res = Req::get(&uri).cookie(&admin).send(&env.app).await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = Req::delete(&uri).cookie(&admin).send(&env.app).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(!dir.join("server-icon.png").exists());

    let actions: Vec<_> = audit_actions(&env.app, &admin)
        .await
        .iter()
        .map(|e| e["action"].as_str().expect("action").to_string())
        .collect();
    assert!(actions.contains(&"server.icon_update".to_string()));
    assert!(actions.contains(&"server.icon_remove".to_string()));
}

#[tokio::test]
async fn icon_permissions() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let res = create(&env, &admin, full_body("Perms", 25577)).await;
    let id = json_body(res).await["id"].as_str().expect("id").to_string();
    wait_for_status(&env, &admin, &id, "stopped").await;
    let uri = format!("/api/v1/servers/{id}/icon");

    let anonymous = Req::get(&uri).send(&env.app).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

    let viewer_id = create_user(&env.app, &admin, "viewer", "viewer").await;
    let viewer = login_cookie(&env.app, "viewer").await;
    // No access at all: the server does not even show up.
    let res = Req::get(&uri).cookie(&viewer).send(&env.app).await;
    assert_ne!(res.status(), StatusCode::OK);
    grant(&env, viewer_id, &id, &[Permission::View]).await;
    let res = Req::get(&uri).cookie(&viewer).send(&env.app).await;
    assert_eq!(res.status(), StatusCode::OK);
    let res = send_bytes(&env, "PUT", &uri, &viewer, png(64, 64)).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = Req::delete(&uri).cookie(&viewer).send(&env.app).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn symlinked_icon_is_never_followed() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let res = create(&env, &admin, create_body("Link", 25578)).await;
    let id = json_body(res).await["id"].as_str().expect("id").to_string();
    wait_for_status(&env, &admin, &id, "stopped").await;
    let dir = env.paths.server_dir(id.parse().expect("uuid"));
    let secret = env.paths.data_dir.join("secret.txt");
    std::fs::write(&secret, "top secret").expect("write");
    std::os::unix::fs::symlink(&secret, dir.join("server-icon.png")).expect("link");
    let uri = format!("/api/v1/servers/{id}/icon");

    let res = Req::get(&uri).cookie(&admin).send(&env.app).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let res = send_bytes(&env, "PUT", &uri, &admin, png(64, 64)).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(
        std::fs::read_to_string(&secret).expect("read"),
        "top secret"
    );
    // The list does not claim an icon either.
    let res = Req::get(format!("/api/v1/servers/{id}"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert!(json_body(res).await["icon"].is_null());
}

#[tokio::test]
async fn player_lookup_for_the_wizard() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let res = Req::get("/api/v1/minecraft/players/Notch")
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = json_body(res).await;
    assert_eq!(body["name"], "Notch");
    assert_eq!(body["uuid"].as_str().expect("uuid").len(), 36);
    let res = Req::get("/api/v1/minecraft/players/Nobody")
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(error_code(res).await, "player_not_found");
    let res = Req::get("/api/v1/minecraft/players/a%20b")
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(error_code(res).await, "invalid_player_name");

    create_user(&env.app, &admin, "mod", "moderator").await;
    let moderator = login_cookie(&env.app, "mod").await;
    let res = Req::get("/api/v1/minecraft/players/Notch")
        .cookie(&moderator)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = Req::get("/api/v1/minecraft/players/Notch")
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}
