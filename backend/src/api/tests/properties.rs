//! Integration tests for the `server.properties` endpoints.

use super::servers::{create_server, grant};
use super::*;
use crate::auth::permissions::Permission;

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
    let base = format!("/api/v1/servers/{id}/properties");
    Setup {
        env,
        id,
        admin,
        base,
    }
}

fn file(s: &Setup) -> std::path::PathBuf {
    let dir = s.env.paths.server_dir(s.id.parse().expect("uuid"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir.join("server.properties")
}

async fn put(s: &Setup, body: Value) -> Response {
    Req::put(&s.base, Some(body))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await
}

const FILE: &str = "#Minecraft server properties\nserver-port=25565\nrcon.password=hunter2-secret\nenable-rcon=true\nrcon.port=25575\nquery.port=25565\nmotd=Hello\npvp=true\ncustom-key=1\n";

#[tokio::test]
async fn view_hides_managed_keys_and_lists_unknown_ones() {
    let s = setup().await;
    // No file yet: defaults, nothing exists.
    let res = Req::get(&s.base).cookie(&s.admin).send(&s.env.app).await;
    assert_eq!(res.status(), StatusCode::OK);
    let view = json_body(res).await;
    assert_eq!(view["exists"], false);
    assert!(view["fields"].as_array().expect("fields").len() > 10);

    std::fs::write(file(&s), FILE).expect("write");
    let res = Req::get(&s.base).cookie(&s.admin).send(&s.env.app).await;
    let text = serde_json::to_string(&json_body(res).await).expect("json");
    assert!(!text.contains("hunter2-secret"), "{text}");
    let view: Value = serde_json::from_str(&text).expect("json");
    assert_eq!(view["exists"], true);
    let motd = view["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|f| f["key"] == "motd")
        .expect("motd");
    assert_eq!(motd["value"], "Hello");
    assert_eq!(motd["kind"]["type"], "text");
    assert_eq!(
        view["extra"],
        json!([{ "key": "custom-key", "value": "1" }])
    );
    let managed = view["managed"].as_array().expect("managed");
    assert!(managed.contains(&json!("rcon.password")));
    // Managed keys are in neither list.
    for key in [
        "server-port",
        "rcon.port",
        "rcon.password",
        "enable-rcon",
        "query.port",
    ] {
        assert!(!view["extra"].to_string().contains(key));
        assert!(!view["fields"].to_string().contains(&format!("\"{key}\"")));
    }
}

#[tokio::test]
async fn saving_changes_only_what_changed_and_audits_key_names() {
    let s = setup().await;
    std::fs::write(file(&s), FILE).expect("write");
    let res = put(
        &s,
        json!({
            "fields": { "motd": "Secret-motd-text", "pvp": "true", "difficulty": "hard" },
            "extra": [{ "key": "other", "value": "x" }]
        }),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        json_body(res).await["changed"],
        json!(["custom-key", "difficulty", "motd", "other"])
    );
    assert_eq!(
        std::fs::read_to_string(file(&s)).expect("read"),
        "#Minecraft server properties\nserver-port=25565\nrcon.password=hunter2-secret\nenable-rcon=true\nrcon.port=25575\nquery.port=25565\nmotd=Secret-motd-text\npvp=true\ndifficulty=hard\nother=x\n"
    );

    let entries = audit_actions(&s.env.app, &s.admin).await;
    let entry = entries
        .iter()
        .find(|e| e["action"] == "server.properties_update")
        .expect("audit entry");
    let details = entry["details"].as_str().expect("details");
    assert!(details.contains("motd") && details.contains("difficulty"));
    assert!(!details.contains("Secret-motd-text"));

    // Nothing to change: no new audit entry.
    let again =
        json!({ "fields": { "difficulty": "hard" }, "extra": [{ "key": "other", "value": "x" }] });
    let res = put(&s, again).await;
    assert_eq!(json_body(res).await["changed"], json!([]));
    let count = audit_actions(&s.env.app, &s.admin)
        .await
        .iter()
        .filter(|e| e["action"] == "server.properties_update")
        .count();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn missing_file_is_created() {
    let s = setup().await;
    let res = put(&s, json!({ "fields": { "gamemode": "creative" } })).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        std::fs::read_to_string(file(&s)).expect("read"),
        "gamemode=creative\n"
    );
}

#[tokio::test]
async fn managed_and_invalid_input_is_rejected_without_writing() {
    let s = setup().await;
    std::fs::write(file(&s), FILE).expect("write");
    let cases = [
        (
            json!({ "fields": { "rcon.password": "x" } }),
            "managed_property",
        ),
        (
            json!({ "fields": { "server-port": "1" } }),
            "managed_property",
        ),
        (
            json!({ "extra": [{ "key": "enable-rcon", "value": "false" }] }),
            "managed_property",
        ),
        (
            json!({ "fields": { "difficulty": "nope" } }),
            "invalid_property",
        ),
        (
            json!({ "fields": { "view-distance": "99" } }),
            "invalid_property",
        ),
        (
            json!({ "fields": { "level-name": "../x" } }),
            "invalid_property",
        ),
        (
            json!({ "fields": { "bogus": "1" } }),
            "invalid_property_key",
        ),
        (
            json!({ "extra": [{ "key": "bad key", "value": "x" }] }),
            "invalid_property_key",
        ),
        (
            json!({ "extra": [{ "key": "a", "value": "x\ny=z" }] }),
            "invalid_property",
        ),
    ];
    for (body, code) in cases {
        let res = put(&s, body.clone()).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(error_code(res).await, code, "{body}");
    }
    assert_eq!(std::fs::read_to_string(file(&s)).expect("read"), FILE);
}

#[tokio::test]
async fn symlinked_file_is_refused() {
    let s = setup().await;
    let outside = s.env.paths.server_dir(uuid::Uuid::from_u128(77)).join("x");
    std::fs::create_dir_all(outside.parent().expect("parent")).expect("mkdir");
    std::fs::write(&outside, "a=b\n").expect("write");
    std::os::unix::fs::symlink(&outside, file(&s)).expect("link");
    let res = Req::get(&s.base).cookie(&s.admin).send(&s.env.app).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let res = put(&s, json!({ "fields": { "pvp": "false" } })).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(std::fs::read_to_string(&outside).expect("read"), "a=b\n");
}

#[tokio::test]
async fn settings_permission_is_required() {
    let s = setup().await;
    let app = &s.env.app;
    let uid = create_user(app, &s.admin, "mod", "moderator").await;
    let cookie = login_cookie(app, "mod").await;
    grant(&s.env, uid, &s.id, &[Permission::View, Permission::Players]).await;
    std::fs::write(file(&s), FILE).expect("write");

    for req in [
        Req::get(&s.base),
        Req::put(&s.base, Some(json!({ "fields": { "pvp": "false" } }))),
    ] {
        let res = req.cookie(&cookie).send(app).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(std::fs::read_to_string(file(&s)).expect("read"), FILE);
    assert_eq!(
        Req::get(&s.base).send(app).await.status(),
        StatusCode::UNAUTHORIZED
    );

    grant(
        &s.env,
        create_user(app, &s.admin, "mod2", "moderator").await,
        &s.id,
        &[Permission::Settings],
    )
    .await;
    let cookie2 = login_cookie(app, "mod2").await;
    let res = Req::get(&s.base).cookie(&cookie2).send(app).await;
    assert_eq!(res.status(), StatusCode::OK);
}
