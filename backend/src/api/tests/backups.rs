//! Integration tests for backups: the full flow against a fake Docker
//! daemon, permissions, schedules, the scheduler and the backup directory.

use std::path::PathBuf;

use super::servers::{create_server, grant};
use super::*;
use crate::{
    auth::permissions::Permission,
    docker::{ContainerState, Health},
};

struct Setup {
    env: TestEnv,
    admin: String,
    id: String,
    dir: PathBuf,
}

async fn setup() -> Setup {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Survival", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    let dir = env.paths.server_dir(id.parse().expect("uuid"));
    std::fs::create_dir_all(dir.join("world")).expect("mkdir");
    std::fs::write(dir.join("world/level.dat"), "v1").expect("write");
    std::fs::write(dir.join("server.properties"), "motd=hello\n").expect("write");
    Setup {
        env,
        admin,
        id,
        dir,
    }
}

impl Setup {
    fn path(&self, suffix: &str) -> String {
        format!("/api/v1/servers/{}/backups{suffix}", self.id)
    }

    async fn get(&self, path: &str) -> Response {
        Req::get(path).cookie(&self.admin).send(&self.env.app).await
    }

    async fn post(&self, path: &str, body: Option<Value>) -> Response {
        Req::post(path, body)
            .cookie(&self.admin)
            .send(&self.env.app)
            .await
    }

    /// Starts a manual backup and waits for it to finish.
    async fn backup(&self) -> Value {
        let res = self.post(&self.path(""), None).await;
        assert_eq!(res.status(), StatusCode::ACCEPTED);
        let item = json_body(res).await;
        assert_eq!(item["status"], "running");
        let listing = self.wait_idle().await;
        listing["backups"]
            .as_array()
            .expect("backups")
            .iter()
            .find(|b| b["id"] == item["id"])
            .expect("backup is listed")
            .clone()
    }

    /// Polls until no job runs on the server (at most ~10 s).
    async fn wait_idle(&self) -> Value {
        for _ in 0..500 {
            let listing = json_body(self.get(&self.path("")).await).await;
            if listing["job"].is_null() {
                return listing;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the job did not finish");
    }

    async fn db_path(&self, backup_id: &str) -> PathBuf {
        let path: String = sqlx::query_scalar("SELECT path FROM backups WHERE id = ?1")
            .bind(backup_id)
            .fetch_one(&self.env.db)
            .await
            .expect("path");
        PathBuf::from(path)
    }

    async fn audit(&self) -> Vec<String> {
        audit_actions(&self.env.app, &self.admin)
            .await
            .iter()
            .map(|e| e["action"].as_str().expect("action").to_string())
            .collect()
    }

    async fn container(&self) -> String {
        super::servers::container_id(&self.env, &self.id).await
    }

    fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.env.paths.data_dir);
    }
}

fn archive_names(bytes: &[u8]) -> Vec<String> {
    let decoder = zstd::stream::read::Decoder::new(bytes).expect("zstd");
    tar::Archive::new(decoder)
        .entries()
        .expect("entries")
        .map(|e| {
            e.expect("entry")
                .path()
                .expect("path")
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

async fn bytes(res: Response) -> Vec<u8> {
    axum::body::to_bytes(res.into_body(), 64 << 20)
        .await
        .expect("body")
        .to_vec()
}

#[tokio::test]
async fn manual_backup_download_restore_delete() {
    let s = setup().await;
    let backup = s.backup().await;
    let backup_id = backup["id"].as_str().expect("id").to_string();
    assert_eq!(backup["status"], "complete");
    assert_eq!(backup["kind"], "manual");
    assert_eq!(backup["created_by"], ADMIN);
    assert!(backup["size_bytes"].as_u64().expect("size") > 0);
    // The archive's location is not exposed.
    let data_dir = s.env.paths.data_dir.to_string_lossy().into_owned();
    assert!(!backup.to_string().contains(&data_dir));

    // The archive sits outside the server's data and per server.
    let file = s.db_path(&backup_id).await;
    assert!(file.is_file());
    assert!(file.starts_with(s.env.paths.backup_dir.join(&s.id)));
    assert!(!file.starts_with(&s.dir));

    // The global list shows it with the server's name.
    let all = json_body(s.get("/api/v1/backups").await).await;
    assert_eq!(all["backups"][0]["id"], backup_id);
    assert_eq!(all["backups"][0]["server_name"], "Survival");

    // Not reachable through the file manager.
    let files = json_body(s.get(&format!("/api/v1/servers/{}/files", s.id)).await).await;
    let names: Vec<_> = files["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|e| e["name"].as_str().expect("name").to_string())
        .collect();
    assert_eq!(names, ["world", "server.properties"]);
    for path in ["../../backups", "../backups", "/backups"] {
        let res = s
            .get(&format!("/api/v1/servers/{}/files?path={path}", s.id))
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{path}");
    }

    // Download is streamed and holds the server's files.
    let res = s.get(&s.path(&format!("/{backup_id}/download"))).await;
    assert_eq!(res.status(), StatusCode::OK);
    let disposition = res.headers()[header::CONTENT_DISPOSITION]
        .to_str()
        .expect("header")
        .to_string();
    assert!(disposition.starts_with("attachment;"), "{disposition}");
    assert!(disposition.contains(".tar.zst"), "{disposition}");
    let names = archive_names(&bytes(res).await);
    assert!(names.contains(&"world/level.dat".to_string()), "{names:?}");
    assert!(names.contains(&"server.properties".to_string()));

    // Change the world, start the server, restore with a restart.
    std::fs::write(s.dir.join("world/level.dat"), "v2").expect("write");
    std::fs::write(s.dir.join("extra.txt"), "new").expect("write");
    let res = s
        .post(&format!("/api/v1/servers/{}/start", s.id), None)
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let restore = s.path(&format!("/{backup_id}/restore"));
    let res = s
        .post(
            &restore,
            Some(json!({ "confirm": false, "start_after": false })),
        )
        .await;
    assert_eq!(error_code(res).await, "confirmation_required");
    assert_eq!(
        std::fs::read_to_string(s.dir.join("world/level.dat")).expect("read"),
        "v2",
        "nothing changed without confirmation"
    );

    let res = s
        .post(
            &restore,
            Some(json!({ "confirm": true, "start_after": true })),
        )
        .await;
    assert_eq!(res.status(), StatusCode::ACCEPTED);
    let listing = s.wait_idle().await;
    assert_eq!(listing["last_job"]["kind"], "restore");
    assert_eq!(listing["last_job"]["ok"], true, "{listing}");

    assert_eq!(
        std::fs::read_to_string(s.dir.join("world/level.dat")).expect("read"),
        "v1"
    );
    assert!(!s.dir.join("extra.txt").exists());
    // The previous data and temporary folders are gone.
    let servers = s.env.paths.data_dir.join("servers");
    let leftovers: Vec<_> = std::fs::read_dir(&servers)
        .expect("read")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    // The server was stopped for the swap, then started again.
    let container = s.container().await;
    let calls = s.env.docker.calls();
    let ops: Vec<&str> = calls
        .iter()
        .filter(|c| c.ends_with(&container))
        .map(|c| c.split(' ').next().expect("op"))
        .collect();
    assert_eq!(ops, ["create", "start", "stop", "start"]);

    // Delete.
    let res = Req::delete(s.path(&format!("/{backup_id}")))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(!file.exists());
    assert!(json_body(s.get(&s.path("")).await).await["backups"]
        .as_array()
        .expect("backups")
        .is_empty());
    let res = Req::delete(s.path(&format!("/{backup_id}")))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let audit = s.audit().await;
    for action in [
        "server.backup_create",
        "server.backup_download",
        "server.backup_restore",
        "server.backup_delete",
    ] {
        assert!(audit.iter().any(|a| a == action), "missing {action}");
    }
    s.cleanup();
}

#[tokio::test]
async fn backup_of_a_running_server_without_rcon_fails_cleanly() {
    let s = setup().await;
    // Running and awake, but craftd has no address to reach RCON at.
    s.post(&format!("/api/v1/servers/{}/start", s.id), None)
        .await;
    let backup = s.backup().await;
    assert_eq!(backup["status"], "failed");
    assert_eq!(backup["error"], "rcon_failed");
    let backup_dir = s.env.paths.backup_dir.join(&s.id);
    let files: Vec<_> = std::fs::read_dir(&backup_dir)
        .expect("dir")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert!(files.is_empty(), "no archive left behind: {files:?}");
    assert!(s.audit().await.iter().any(|a| a == "server.backup_failed"));
    s.cleanup();
}

#[tokio::test]
async fn sleeping_server_is_archived_without_waking_it() {
    let s = setup().await;
    s.post(&format!("/api/v1/servers/{}/start", s.id), None)
        .await;
    std::fs::write(s.dir.join(crate::docker::SLEEP_MARKER), "").expect("marker");
    let status = json_body(s.get(&format!("/api/v1/servers/{}", s.id)).await).await;
    assert_eq!(status["status"], "sleeping");
    let calls_before = s.env.docker.calls();

    let backup = s.backup().await;
    assert_eq!(backup["status"], "complete", "{backup}");
    assert!(backup["error"].is_null());
    assert_eq!(s.env.docker.calls(), calls_before, "docker untouched");
    let res = s
        .get(&s.path(&format!("/{}/download", backup["id"].as_str().expect("id"))))
        .await;
    let names = archive_names(&bytes(res).await);
    assert!(names.contains(&"world/level.dat".to_string()));
    assert!(!names.contains(&crate::docker::SLEEP_MARKER.to_string()));
    s.cleanup();
}

#[tokio::test]
async fn busy_server_states_refuse_a_backup() {
    let s = setup().await;
    let container = s.container().await;
    for state in [ContainerState::Restarting, ContainerState::Paused] {
        s.env
            .docker
            .set_container_state(&container, state, Health::None);
        let res = s.post(&s.path(""), None).await;
        assert_eq!(res.status(), StatusCode::CONFLICT, "{state:?}");
        assert_eq!(error_code(res).await, "server_not_ready");
    }
    s.env
        .docker
        .set_container_state(&container, ContainerState::Running, Health::Starting);
    let res = s.post(&s.path(""), None).await;
    assert_eq!(error_code(res).await, "server_not_ready");
    // Nothing was recorded.
    assert!(json_body(s.get(&s.path("")).await).await["backups"]
        .as_array()
        .expect("backups")
        .is_empty());
    s.cleanup();
}

#[tokio::test]
async fn tampered_archive_is_refused_and_the_server_keeps_its_data() {
    let s = setup().await;
    let backup = s.backup().await;
    let backup_id = backup["id"].as_str().expect("id").to_string();
    // Swap the archive for one with a path traversal entry.
    let file = s.db_path(&backup_id).await;
    let mut builder = tar::Builder::new(Vec::new());
    let mut h = tar::Header::new_gnu();
    h.set_size(4);
    h.set_mode(0o644);
    h.as_old_mut().name[..16].copy_from_slice(b"../../escape.txt");
    h.set_cksum();
    builder.append(&h, &b"evil"[..]).expect("append");
    let tar = builder.into_inner().expect("tar");
    std::fs::write(&file, zstd::encode_all(&tar[..], 3).expect("zstd")).expect("write");

    std::fs::write(s.dir.join("world/level.dat"), "v2").expect("write");
    let res = s
        .post(
            &s.path(&format!("/{backup_id}/restore")),
            Some(json!({ "confirm": true, "start_after": false })),
        )
        .await;
    assert_eq!(res.status(), StatusCode::ACCEPTED);
    let listing = s.wait_idle().await;
    assert_eq!(listing["last_job"]["ok"], false);
    assert_eq!(listing["last_job"]["error"], "archive_refused");
    // The live data is untouched, nothing escaped, nothing is left over.
    assert_eq!(
        std::fs::read_to_string(s.dir.join("world/level.dat")).expect("read"),
        "v2"
    );
    assert!(!s.env.paths.data_dir.join("escape.txt").exists());
    assert!(!s
        .env
        .paths
        .data_dir
        .parent()
        .expect("parent")
        .join("escape.txt")
        .exists());
    let servers = s.env.paths.data_dir.join("servers");
    assert!(std::fs::read_dir(&servers).expect("read").all(|e| !e
        .expect("entry")
        .file_name()
        .to_string_lossy()
        .starts_with('.')));
    assert!(s.audit().await.iter().any(|a| a == "server.backup_failed"));
    s.cleanup();
}

#[tokio::test]
async fn missing_or_unfinished_backups_cannot_be_restored_or_downloaded() {
    let s = setup().await;
    let backup = s.backup().await;
    let backup_id = backup["id"].as_str().expect("id").to_string();
    std::fs::remove_file(s.db_path(&backup_id).await).expect("rm");
    let body = Some(json!({ "confirm": true, "start_after": false }));
    let res = s
        .post(&s.path(&format!("/{backup_id}/restore")), body.clone())
        .await;
    assert_eq!(error_code(res).await, "backup_file_missing");
    let res = s.get(&s.path(&format!("/{backup_id}/download"))).await;
    assert_eq!(error_code(res).await, "backup_file_missing");
    // A failed backup is not restorable either.
    sqlx::query("UPDATE backups SET status = 'failed' WHERE id = ?1")
        .bind(&backup_id)
        .execute(&s.env.db)
        .await
        .expect("update");
    let res = s
        .post(&s.path(&format!("/{backup_id}/restore")), body)
        .await;
    assert_eq!(error_code(res).await, "backup_not_ready");
    let res = s.get(&s.path(&format!("/{backup_id}/download"))).await;
    assert_eq!(error_code(res).await, "backup_not_ready");
    // It can still be deleted (the file is gone already).
    let res = Req::delete(s.path(&format!("/{backup_id}")))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    s.cleanup();
}

#[tokio::test]
async fn backups_need_the_backups_permission() {
    let s = setup().await;
    let backup = s.backup().await;
    let backup_id = backup["id"].as_str().expect("id").to_string();
    let other = create_server(&s.env, &s.admin, "Other", 25571).await;
    let other_id = other["id"].as_str().expect("id").to_string();

    let viewer_id = create_user(&s.env.app, &s.admin, "viewer", "viewer").await;
    let files_id = create_user(&s.env.app, &s.admin, "files", "moderator").await;
    let nogrant_id = create_user(&s.env.app, &s.admin, "nogrant", "moderator").await;
    let backups_id = create_user(&s.env.app, &s.admin, "backups", "moderator").await;
    let _ = nogrant_id;
    grant(&s.env, viewer_id, &s.id, &[Permission::View]).await;
    grant(
        &s.env,
        files_id,
        &s.id,
        &[Permission::Files, Permission::Console],
    )
    .await;
    grant(&s.env, backups_id, &s.id, &[Permission::Backups]).await;
    let viewer = login_cookie(&s.env.app, "viewer").await;
    let files = login_cookie(&s.env.app, "files").await;
    let nogrant = login_cookie(&s.env.app, "nogrant").await;
    let allowed = login_cookie(&s.env.app, "backups").await;

    let schedule = json!({
        "enabled": true, "frequency": "daily", "minute_of_day": 180, "weekday": 0,
        "interval_hours": 24, "utc_offset_min": 0, "keep_last": 3
    });
    let restore = json!({ "confirm": true, "start_after": false });
    let requests = |id: &str| {
        vec![
            Req::get(format!("/api/v1/servers/{id}/backups")),
            Req::post(format!("/api/v1/servers/{id}/backups"), None),
            Req::get(format!("/api/v1/servers/{id}/backups/{backup_id}/download")),
            Req::delete(format!("/api/v1/servers/{id}/backups/{backup_id}")),
            Req::post(
                format!("/api/v1/servers/{id}/backups/{backup_id}/restore"),
                Some(restore.clone()),
            ),
            Req::get(format!("/api/v1/servers/{id}/backups/schedule")),
            Req::put(
                format!("/api/v1/servers/{id}/backups/schedule"),
                Some(schedule.clone()),
            ),
        ]
    };
    // Visible but without the permission: 403.
    for cookie in [&viewer, &files] {
        for req in requests(&s.id) {
            let (method, path) = (req.method, req.path.clone());
            let res = req.cookie(cookie).send(&s.env.app).await;
            assert_eq!(res.status(), StatusCode::FORBIDDEN, "{method} {path}");
        }
    }
    // Not visible at all: 404, like a server that does not exist.
    for req in requests(&s.id) {
        let (method, path) = (req.method, req.path.clone());
        let res = req.cookie(&nogrant).send(&s.env.app).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{method} {path}");
    }
    // Without a session.
    for req in requests(&s.id) {
        let res = req.send(&s.env.app).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
    // Nothing happened.
    let list = json_body(s.get(&s.path("")).await).await;
    assert_eq!(list["backups"].as_array().expect("backups").len(), 1);
    assert_eq!(list["schedule"]["enabled"], false);

    // With the permission: allowed, on this server only.
    let res = Req::get(s.path("")).cookie(&allowed).send(&s.env.app).await;
    assert_eq!(res.status(), StatusCode::OK);
    let res = Req::get(format!("/api/v1/servers/{other_id}/backups"))
        .cookie(&allowed)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    // A backup is only reachable through its own server.
    grant(&s.env, backups_id, &other_id, &[Permission::Backups]).await;
    for req in [
        Req::get(format!(
            "/api/v1/servers/{other_id}/backups/{backup_id}/download"
        )),
        Req::delete(format!("/api/v1/servers/{other_id}/backups/{backup_id}")),
        Req::post(
            format!("/api/v1/servers/{other_id}/backups/{backup_id}/restore"),
            Some(restore.clone()),
        ),
    ] {
        let res = req.cookie(&allowed).send(&s.env.app).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
    // The global list only has what the user may manage.
    let all = json_body(
        Req::get("/api/v1/backups")
            .cookie(&allowed)
            .send(&s.env.app)
            .await,
    )
    .await;
    assert_eq!(all["backups"].as_array().expect("backups").len(), 1);
    let all = json_body(
        Req::get("/api/v1/backups")
            .cookie(&files)
            .send(&s.env.app)
            .await,
    )
    .await;
    assert!(all["backups"].as_array().expect("backups").is_empty());
    let res = Req::put(
        "/api/v1/backups/settings",
        Some(json!({ "backup_dir": null })),
    )
    .cookie(&allowed)
    .send(&s.env.app)
    .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = Req::get("/api/v1/backups/settings")
        .cookie(&allowed)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    s.cleanup();
}

#[tokio::test]
async fn schedule_is_validated_and_persisted() {
    let s = setup().await;
    let default = json_body(s.get(&s.path("/schedule")).await).await;
    assert_eq!(default["enabled"], false);
    assert!(default["next_run_at"].is_null());

    let put = |body: Value| {
        Req::put(s.path("/schedule"), Some(body))
            .cookie(&s.admin)
            .send(&s.env.app)
    };
    let valid = json!({
        "enabled": true, "frequency": "weekly", "minute_of_day": 270, "weekday": 6,
        "interval_hours": 24, "utc_offset_min": 120, "keep_last": 5
    });
    let res = put(valid.clone()).await;
    assert_eq!(res.status(), StatusCode::OK);
    let saved = json_body(res).await;
    assert_eq!(saved["frequency"], "weekly");
    assert_eq!(saved["keep_last"], 5);
    let next = saved["next_run_at"].as_i64().expect("next run");
    let now = crate::db::now();
    assert!(next > now && next <= now + 7 * 86_400);
    // Sunday 04:30 at UTC+2.
    assert_eq!((next + 120 * 60).rem_euclid(86_400), 270 * 60);

    // Read back (it is stored, not kept in memory).
    let again = json_body(s.get(&s.path("/schedule")).await).await;
    assert_eq!(again, saved);
    assert_eq!(json_body(s.get(&s.path("")).await).await["schedule"], saved);

    for patch in [
        json!({ "minute_of_day": 1440 }),
        json!({ "minute_of_day": -1 }),
        json!({ "weekday": 7 }),
        json!({ "interval_hours": 0 }),
        json!({ "interval_hours": 721 }),
        json!({ "utc_offset_min": 841 }),
        json!({ "keep_last": 0 }),
        json!({ "keep_last": 1001 }),
    ] {
        let mut body = valid.clone();
        for (k, v) in patch.as_object().expect("object") {
            body[k] = v.clone();
        }
        let res = put(body).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{patch}");
        assert_eq!(error_code(res).await, "invalid_schedule");
    }
    let res = put(json!({ "enabled": true, "frequency": "yearly" })).await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        s.get(&s.path("/schedule")).await.status(),
        StatusCode::OK,
        "invalid requests changed nothing"
    );
    assert_eq!(json_body(s.get(&s.path("/schedule")).await).await, saved);

    // Off: kept, but not scheduled.
    let mut off = valid;
    off["enabled"] = json!(false);
    let saved = json_body(put(off).await).await;
    assert_eq!(saved["enabled"], false);
    assert!(saved["next_run_at"].is_null());
    assert_eq!(saved["keep_last"], 5);
    assert!(s
        .audit()
        .await
        .iter()
        .any(|a| a == "server.backup_schedule"));
    s.cleanup();
}

async fn make_due(s: &Setup) {
    sqlx::query("UPDATE schedules SET next_run_at = 1 WHERE server_id = ?1")
        .bind(&s.id)
        .execute(&s.env.db)
        .await
        .expect("update");
}

#[tokio::test]
async fn scheduler_runs_due_schedules_and_applies_retention() {
    let s = setup().await;
    let manual = s.backup().await;
    let res = Req::put(
        s.path("/schedule"),
        Some(json!({
            "enabled": true, "frequency": "interval", "minute_of_day": 0, "weekday": 0,
            "interval_hours": 1, "utc_offset_min": 0, "keep_last": 2
        })),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    // Nothing is due yet.
    assert_eq!(
        crate::scheduler::tick(&s.env.state, crate::db::now())
            .await
            .expect("tick"),
        0
    );

    for _ in 0..4 {
        make_due(&s).await;
        let now = crate::db::now();
        assert_eq!(
            crate::scheduler::tick(&s.env.state, now)
                .await
                .expect("tick"),
            1
        );
        s.wait_idle().await;
        // Pushed to the next interval right away, so it cannot fire twice.
        let schedule = json_body(s.get(&s.path("/schedule")).await).await;
        assert_eq!(schedule["next_run_at"], now + 3600);
        assert_eq!(schedule["last_run_at"], now);
        assert_eq!(
            crate::scheduler::tick(&s.env.state, now)
                .await
                .expect("tick"),
            0
        );
    }

    let list = json_body(s.get(&s.path("")).await).await;
    let backups = list["backups"].as_array().expect("backups");
    let scheduled: Vec<_> = backups
        .iter()
        .filter(|b| b["kind"] == "scheduled")
        .collect();
    let manuals: Vec<_> = backups.iter().filter(|b| b["kind"] == "manual").collect();
    assert_eq!(scheduled.len(), 2, "keep_last = 2");
    assert!(scheduled
        .iter()
        .all(|b| b["status"] == "complete" && b["created_by"].is_null()));
    assert_eq!(manuals.len(), 1, "manual backups are never removed");
    assert_eq!(manuals[0]["id"], manual["id"]);
    // Files of removed backups are gone.
    let on_disk = std::fs::read_dir(s.env.paths.backup_dir.join(&s.id))
        .expect("dir")
        .count();
    assert_eq!(on_disk, 3);
    let audit = s.audit().await;
    assert_eq!(
        audit
            .iter()
            .filter(|a| *a == "server.backup_delete")
            .count(),
        2
    );
    s.cleanup();
}

#[tokio::test]
async fn scheduler_retries_later_when_the_server_is_not_ready() {
    let s = setup().await;
    Req::put(
        s.path("/schedule"),
        Some(json!({
            "enabled": true, "frequency": "daily", "minute_of_day": 60, "weekday": 0,
            "interval_hours": 24, "utc_offset_min": 0, "keep_last": 7
        })),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    let container = s.container().await;
    s.env
        .docker
        .set_container_state(&container, ContainerState::Restarting, Health::None);
    make_due(&s).await;
    let now = crate::db::now();
    assert_eq!(
        crate::scheduler::tick(&s.env.state, now)
            .await
            .expect("tick"),
        1
    );
    let schedule = json_body(s.get(&s.path("/schedule")).await).await;
    assert_eq!(schedule["next_run_at"], now + crate::scheduler::RETRY_SECS);
    assert!(schedule["last_run_at"].is_null(), "it did not run");
    assert!(json_body(s.get(&s.path("")).await).await["backups"]
        .as_array()
        .expect("backups")
        .is_empty());
    s.cleanup();
}

#[tokio::test]
async fn backup_directory_setting() {
    let s = setup().await;
    let first = s.backup().await;
    let first_id = first["id"].as_str().expect("id").to_string();

    let settings = json_body(s.get("/api/v1/backups/settings").await).await;
    assert_eq!(settings["source"], "default");
    assert_eq!(
        settings["dir"],
        s.env.paths.backup_dir.to_string_lossy().as_ref()
    );

    let put = |dir: Value| {
        Req::put(
            "/api/v1/backups/settings",
            Some(json!({ "backup_dir": dir })),
        )
        .cookie(&s.admin)
        .send(&s.env.app)
    };
    // Rules: absolute, writable, and never inside the servers' data.
    let servers = s.env.paths.data_dir.join("servers");
    for (dir, code) in [
        ("relative/path".to_string(), "invalid_backup_dir"),
        ("/tmp/../etc".to_string(), "invalid_backup_dir"),
        (
            servers.to_string_lossy().into_owned(),
            "backup_dir_inside_servers",
        ),
        (
            s.dir.join("sub").to_string_lossy().into_owned(),
            "backup_dir_inside_servers",
        ),
        (
            "/proc/craftd-backups".to_string(),
            "backup_dir_not_writable",
        ),
    ] {
        let res = put(json!(dir)).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{dir}");
        assert_eq!(error_code(res).await, code, "{dir}");
    }
    assert_eq!(
        json_body(s.get("/api/v1/backups/settings").await).await["source"],
        "default",
        "rejected values changed nothing"
    );
    assert!(!s.dir.join("sub").exists());

    // A valid directory is created and used for new backups.
    let elsewhere = s.env.paths.data_dir.join("elsewhere/backups");
    let res = put(json!(elsewhere.to_string_lossy())).await;
    assert_eq!(res.status(), StatusCode::OK);
    let settings = json_body(res).await;
    assert_eq!(settings["source"], "setting");
    let second = s.backup().await;
    let second_id = second["id"].as_str().expect("id").to_string();
    let canonical = std::fs::canonicalize(&elsewhere).expect("canonical");
    assert!(s.db_path(&second_id).await.starts_with(&canonical));
    // The old backup stays where it was and keeps working.
    assert!(s
        .db_path(&first_id)
        .await
        .starts_with(&s.env.paths.backup_dir));
    let res = s.get(&s.path(&format!("/{first_id}/download"))).await;
    assert_eq!(res.status(), StatusCode::OK);

    // Back to the default.
    let settings = json_body(put(Value::Null).await).await;
    assert_eq!(settings["source"], "default");
    assert!(s
        .audit()
        .await
        .iter()
        .any(|a| a == "backup.settings_update"));
    s.cleanup();
}

#[tokio::test]
async fn deleting_a_server_deletes_its_backups_unless_data_is_kept() {
    let s = setup().await;
    let backup = s.backup().await;
    let file = s.db_path(backup["id"].as_str().expect("id")).await;
    assert!(file.is_file());
    let res = Req::delete(format!("/api/v1/servers/{}", s.id))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    // Deleting needs a body with confirmation.
    assert!(res.status().is_client_error());
    assert!(file.is_file());
    let res = super::servers::delete_req(
        format!("/api/v1/servers/{}", s.id),
        json!({ "confirm": true, "keep_data": false }),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(!file.exists());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM backups")
        .fetch_one(&s.env.db)
        .await
        .expect("count");
    assert_eq!(count, 0);
    s.cleanup();
}
