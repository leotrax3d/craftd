use std::io::{Cursor, Write};

use super::{
    servers::{create_server, grant},
    *,
};
use crate::{
    auth::permissions::Permission,
    docker::{ContainerState, Health},
};

#[tokio::test]
async fn role_caps_grants_and_deletion_restores_viewer() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Survival", 25570).await;
    let id = server["id"].as_str().unwrap();
    let user_id = create_user(&env.app, &admin, "builder", "moderator").await;
    grant(&env, user_id, id, &[Permission::Files, Permission::Players]).await;
    let role = Req::post(
        "/api/v1/roles",
        Some(json!({"name":"Builder","permissions":["players"]})),
    )
    .cookie(&admin)
    .send(&env.app)
    .await;
    assert_eq!(role.status(), StatusCode::CREATED);
    let role_id = json_body(role).await["id"].as_i64().unwrap();
    let assigned = Req::put(
        format!("/api/v1/users/{user_id}/role"),
        Some(json!({
            "role":"viewer","custom_role_id":role_id,
        })),
    )
    .cookie(&admin)
    .send(&env.app)
    .await;
    assert_eq!(assigned.status(), StatusCode::OK);
    let builder = login_cookie(&env.app, "builder").await;
    let endpoint = format!("/api/v1/servers/{id}");
    let visible = json_body(Req::get(&endpoint).cookie(&builder).send(&env.app).await).await;
    assert_eq!(visible["permissions"], json!(["view", "players"]));
    assert_eq!(
        Req::get(format!("{endpoint}/files"))
            .cookie(&builder)
            .send(&env.app)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        Req::delete(format!("/api/v1/roles/{role_id}"))
            .cookie(&admin)
            .send(&env.app)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    let visible = json_body(Req::get(&endpoint).cookie(&builder).send(&env.app).await).await;
    assert_eq!(visible["permissions"], json!(["view"]));
}

#[tokio::test]
async fn complete_zip_import_keeps_settings_world_and_mod_files() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        (
            "export/server.properties",
            "level-name=overworld\nmotd=Imported\nrcon.password=old",
        ),
        ("export/overworld/level.dat", "level"),
        ("export/plugins/example/config.yml", "enabled: true"),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    let body = zip.finish().unwrap().into_inner();
    let req = Request::post("/api/v1/servers/import?name=Imported&type=PAPER&version=1.21.4&port=25567&memory_mb=2048&accept_eula=true")
        .header(header::HOST, HOST).header(header::ORIGIN, ORIGIN).header(header::COOKIE, admin)
        .body(Body::from(body)).unwrap();
    let res = env.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let created = json_body(res).await;
    let id = created["id"].as_str().unwrap();
    let dir = env.paths.server_dir(id.parse().unwrap());
    assert_eq!(
        std::fs::read_to_string(dir.join("overworld/level.dat")).unwrap(),
        "level"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("plugins/example/config.yml")).unwrap(),
        "enabled: true"
    );
    let props = crate::properties::read(&dir).unwrap().unwrap();
    assert_eq!(props.get("motd"), Some("Imported"));
    assert_ne!(props.get("rcon.password"), Some("old"));
    assert_eq!(props.get("server-port"), Some("25565"));
    assert!(!db::autostart::autostart(&env.db, id.parse().unwrap())
        .await
        .unwrap());
    let container = super::servers::container_id(&env, id).await;
    assert!(!env.docker.calls().contains(&format!("start {container}")));
}

#[tokio::test]
async fn offline_inventory_preserves_other_tags_and_rejects_stale_or_running_writes() {
    use fastnbt::Value as Nbt;
    use flate2::{write::GzEncoder, Compression};

    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Offline", 25570).await;
    let id = server["id"].as_str().unwrap();
    let dir = env.paths.server_dir(id.parse().unwrap());
    let player = crate::players::offline_uuid("Alex");
    let inventory = dir.join(format!("world/playerdata/{player}.dat"));
    std::fs::create_dir_all(inventory.parent().unwrap()).unwrap();
    std::fs::write(dir.join("server.properties"), "online-mode=false\n").unwrap();
    let data = std::collections::HashMap::from([
        ("DataVersion", Nbt::Int(4189)),
        ("XpLevel", Nbt::Int(19)),
        ("Inventory", Nbt::List(vec![])),
    ]);
    let mut compressed = GzEncoder::new(
        std::fs::File::create(&inventory).unwrap(),
        Compression::default(),
    );
    compressed
        .write_all(&fastnbt::to_bytes(&data).unwrap())
        .unwrap();
    compressed.finish().unwrap();
    let path = format!("/api/v1/servers/{id}/offline-inventory/Alex");
    let edit = json!({"slot": 0, "expected": null, "item": "minecraft:stone", "count": 3});
    let res = Req::post(&path, Some(edit.clone()))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await[0]["count"], 3);
    let (_, decoded) = crate::minecraft::nbt::decode(
        std::fs::File::open(&inventory).unwrap(),
        crate::minecraft::nbt::Compression::Gzip,
    )
    .unwrap();
    assert_eq!(decoded["XpLevel"], Nbt::Int(19));
    assert_eq!(
        Req::post(&path, Some(edit.clone()))
            .cookie(&admin)
            .send(&env.app)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let container = super::servers::container_id(&env, id).await;
    env.docker
        .set_container_state(&container, ContainerState::Running, Health::Healthy);
    assert_ne!(
        Req::post(&path, Some(edit))
            .cookie(&admin)
            .send(&env.app)
            .await
            .status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn statistics_display_adjacent_sleep_transitions() {
    use crate::db::stats::{insert_raw, Sample, UpState};
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Sleeper", 25570).await;
    let uuid = server["id"].as_str().unwrap().parse().unwrap();
    let start = db::now() - 300;
    insert_raw(
        &env.db,
        &[
            Sample::new(uuid, start, UpState::Run),
            Sample::new(uuid, start + 30, UpState::Sleep),
            Sample::new(uuid, start + 60, UpState::Run),
            Sample::new(uuid, start + 180, UpState::Sleep), // missing intermediate samples
            Sample::new(uuid, start + 210, UpState::Stop),
        ],
    )
    .await
    .unwrap();
    let response = Req::get(format!("/api/v1/servers/{uuid}/stats"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        json_body(response).await["sleep_events"],
        json!([
            {"ts": start + 60, "sleeping": false},
            {"ts": start + 30, "sleeping": true},
        ])
    );
}
