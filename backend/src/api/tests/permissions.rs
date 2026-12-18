//! Integration tests for the per-server permission endpoints.

use super::servers::create_server;
use super::*;

fn grants_path(server: &str) -> String {
    format!("/api/v1/servers/{server}/permissions")
}

fn grant_path(server: &str, user: i64) -> String {
    format!("/api/v1/servers/{server}/permissions/{user}")
}

#[tokio::test]
async fn only_admins_manage_grants_and_they_take_effect() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "shared", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    let moderator_id = create_user(&env.app, &admin, "moderator", "moderator").await;
    let viewer_id = create_user(&env.app, &admin, "viewer", "viewer").await;
    let moderator = login_cookie(&env.app, "moderator").await;
    let viewer = login_cookie(&env.app, "viewer").await;
    let body = Some(json!({ "permissions": ["control"] }));

    // Not logged in, or not an admin.
    let res = Req::get(grants_path(&id)).send(&env.app).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    for cookie in [&moderator, &viewer] {
        for req in [
            Req::get(grants_path(&id)),
            Req::put(grant_path(&id, moderator_id), body.clone()),
            Req::delete(grant_path(&id, moderator_id)),
        ] {
            let res = req.cookie(cookie).send(&env.app).await;
            assert_eq!(res.status(), StatusCode::FORBIDDEN);
        }
    }

    // Without a grant the moderator does not even see the server.
    let start = |cookie: &str| {
        Req::post(format!("/api/v1/servers/{id}/start"), None)
            .cookie(cookie)
            .send(&env.app)
    };
    assert_eq!(start(&moderator).await.status(), StatusCode::NOT_FOUND);

    let res = Req::get(grants_path(&id))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(json_body(res).await, json!([]));

    // Granting `control` implies `view`.
    let res = Req::put(grant_path(&id, moderator_id), body.clone())
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let grant = json_body(res).await;
    assert_eq!(grant["username"], "moderator");
    assert_eq!(grant["role"], "moderator");
    assert_eq!(grant["permissions"], json!(["view", "control"]));
    assert_eq!(start(&moderator).await.status(), StatusCode::OK);

    // Grants can be replaced.
    let res = Req::put(
        grant_path(&id, moderator_id),
        Some(json!({ "permissions": ["files", "files"] })),
    )
    .cookie(&admin)
    .send(&env.app)
    .await;
    assert_eq!(
        json_body(res).await["permissions"],
        json!(["view", "files"])
    );
    assert_eq!(start(&moderator).await.status(), StatusCode::FORBIDDEN);

    // Viewers stay read-only whatever they are granted.
    let res = Req::put(grant_path(&id, viewer_id), body.clone())
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(start(&viewer).await.status(), StatusCode::FORBIDDEN);

    let res = Req::get(grants_path(&id))
        .cookie(&admin)
        .send(&env.app)
        .await;
    let list = json_body(res).await;
    let names: Vec<&str> = list
        .as_array()
        .expect("list")
        .iter()
        .map(|g| g["username"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["moderator", "viewer"]);

    // Revoking removes all access again.
    let res = Req::delete(grant_path(&id, moderator_id))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert_eq!(start(&moderator).await.status(), StatusCode::NOT_FOUND);
    let res = Req::delete(grant_path(&id, moderator_id))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(error_code(res).await, "grant_not_found");

    // Changes are audit-logged.
    let entries = audit_actions(&env.app, &admin).await;
    let find = |action: &str| -> Vec<&Value> {
        entries.iter().filter(|e| e["action"] == action).collect()
    };
    let sets = find("server.permission_set");
    assert_eq!(sets.len(), 3);
    // Newest first.
    assert_eq!(sets[2]["details"], "moderator: view,control");
    assert_eq!(sets[2]["target_type"], "server");
    assert_eq!(sets[2]["target_id"], id);
    assert_eq!(sets[2]["actor_username"], "admin");
    let revokes = find("server.permission_revoke");
    assert_eq!(revokes.len(), 1);
    assert_eq!(revokes[0]["details"], "moderator");
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn invalid_grants_are_rejected() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "shared", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    let user = create_user(&env.app, &admin, "moderator", "moderator").await;
    let other_admin = create_user(&env.app, &admin, "boss", "admin").await;
    let missing_server = "00000000-0000-4000-8000-000000000000";

    let put = |path: String, body: Value| Req::put(path, Some(body)).cookie(&admin).send(&env.app);
    let valid = json!({ "permissions": ["view"] });

    let res = put(grant_path(&id, user), json!({ "permissions": [] })).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error_code(res).await, "permissions_empty");

    // Names outside the allowlist do not parse.
    let res = put(grant_path(&id, user), json!({ "permissions": ["root"] })).await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let res = put(grant_path(&id, other_admin), valid.clone()).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error_code(res).await, "admin_has_all_permissions");

    let res = put(grant_path(&id, 9999), valid.clone()).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(error_code(res).await, "user_not_found");

    for res in [
        put(grant_path(missing_server, user), valid.clone()).await,
        Req::get(grants_path(missing_server))
            .cookie(&admin)
            .send(&env.app)
            .await,
        Req::delete(grant_path(missing_server, user))
            .cookie(&admin)
            .send(&env.app)
            .await,
    ] {
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        assert_eq!(error_code(res).await, "server_not_found");
    }

    // Nothing was stored and nothing was logged by the rejected requests.
    let res = Req::get(grants_path(&id))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(json_body(res).await, json!([]));
    let entries = audit_actions(&env.app, &admin).await;
    assert!(!entries.iter().any(|e| e["action"]
        .as_str()
        .is_some_and(|a| a.starts_with("server.permission"))));
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}
