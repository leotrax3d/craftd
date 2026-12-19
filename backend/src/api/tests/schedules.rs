//! Integration tests for schedules: the API (validation, permissions), the
//! scheduler loop (backups, restarts, commands, skipped and missed runs) and
//! crash handling, against a fake Docker daemon.

use std::{collections::HashMap, path::PathBuf};

use super::servers::{container_id, create_server, grant};
use super::*;
use crate::{
    auth::permissions::Permission,
    docker::{ContainerEvent, ContainerState, EventKind, Health},
    scheduler::{announce::Progress, crash},
};

struct Setup {
    env: TestEnv,
    admin: String,
    id: String,
    container: String,
}

async fn setup() -> Setup {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Survival", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    let dir = env.paths.server_dir(id.parse().expect("uuid"));
    std::fs::create_dir_all(dir.join("world")).expect("mkdir");
    std::fs::write(dir.join("world/level.dat"), "v1").expect("write");
    let container = container_id(&env, &id).await;
    Setup {
        env,
        admin,
        id,
        container,
    }
}

fn restart_body() -> Value {
    json!({
        "kind": "restart", "enabled": true, "frequency": "daily", "minute_of_day": 240,
        "weekday": 0, "interval_hours": 24, "timezone": "Europe/Berlin", "keep_last": 7,
        "announce": true,
        "messages": { "ten_min": "Neustart in 10 Minuten", "one_min": null, "ten_sec": null }
    })
}

fn backup_body() -> Value {
    json!({
        "kind": "backup", "enabled": true, "frequency": "interval", "minute_of_day": 0,
        "weekday": 0, "interval_hours": 1, "timezone": "UTC", "keep_last": 2, "announce": false
    })
}

fn command_body(command: &str) -> Value {
    json!({
        "kind": "command", "enabled": true, "frequency": "cron", "cron": "0 6 * * *",
        "minute_of_day": 0, "weekday": 0, "interval_hours": 24, "timezone": "UTC",
        "keep_last": 7, "announce": false, "command": command
    })
}

impl Setup {
    fn path(&self, suffix: &str) -> String {
        format!("/api/v1/servers/{}{suffix}", self.id)
    }

    async fn get(&self, path: &str) -> Response {
        Req::get(path).cookie(&self.admin).send(&self.env.app).await
    }

    async fn create(&self, body: Value) -> Value {
        let res = Req::post(self.path("/schedules"), Some(body))
            .cookie(&self.admin)
            .send(&self.env.app)
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
        json_body(res).await
    }

    async fn list(&self) -> Value {
        let res = self.get(&self.path("/schedules")).await;
        assert_eq!(res.status(), StatusCode::OK);
        json_body(res).await
    }

    async fn schedule(&self, id: i64) -> Value {
        self.list().await["schedules"]
            .as_array()
            .expect("schedules")
            .iter()
            .find(|s| s["id"] == id)
            .expect("schedule")
            .clone()
    }

    async fn make_due(&self, id: i64, late_secs: i64) {
        sqlx::query("UPDATE schedules SET next_run_at = ?2 WHERE id = ?1")
            .bind(id)
            .bind(crate::db::now() - late_secs)
            .execute(&self.env.db)
            .await
            .expect("update");
    }

    async fn tick(&self, now: i64) -> std::time::Duration {
        self.tick_since(now, 0).await
    }

    async fn tick_since(&self, now: i64, started_at: i64) -> std::time::Duration {
        crate::scheduler::tick(&self.env.state, now, started_at, &mut HashMap::new())
            .await
            .expect("tick")
    }

    fn run(&self) {
        self.env.docker.set_container_state(
            &self.container,
            ContainerState::Running,
            Health::Healthy,
        );
    }

    fn sleep_marker(&self) -> PathBuf {
        self.env
            .paths
            .server_dir(self.id.parse().expect("uuid"))
            .join(crate::docker::SLEEP_MARKER)
    }

    /// Waits for the runs of a schedule (they are recorded in the background).
    async fn runs(&self, id: i64, count: usize) -> Vec<Value> {
        for _ in 0..500 {
            let runs = self.schedule(id).await["runs"]
                .as_array()
                .expect("runs")
                .clone();
            if runs.len() >= count {
                return runs;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the schedule did not record {count} runs");
    }

    async fn audit(&self) -> Vec<String> {
        audit_actions(&self.env.app, &self.admin)
            .await
            .iter()
            .map(|e| e["action"].as_str().expect("action").to_string())
            .collect()
    }

    fn calls(&self) -> Vec<String> {
        self.env.docker.calls()
    }

    fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.env.paths.data_dir);
    }
}

// --- API ----------------------------------------------------------------------------

#[tokio::test]
async fn schedule_is_validated_and_persisted() {
    let s = setup().await;
    let empty = s.list().await;
    assert_eq!(empty["schedules"], json!([]));
    assert_eq!(empty["manageable"], json!(["backup", "restart", "command"]));
    assert_eq!(empty["crash"]["enabled"], true);
    assert_eq!(empty["crash"]["max_attempts"], 3);
    assert_eq!(empty["crash"]["window_min"], 10);
    assert_eq!(empty["crash"]["crashed"], false);

    let created = s.create(restart_body()).await;
    let id = created["id"].as_i64().expect("id");
    assert_eq!(created["kind"], "restart");
    assert_eq!(created["timezone"], "Europe/Berlin");
    assert_eq!(created["messages"]["ten_min"], "Neustart in 10 Minuten");
    assert!(created["messages"]["one_min"].is_null());
    let next = created["next_run_at"].as_i64().expect("next run");
    let now = crate::db::now();
    assert!(next > now && next <= now + 86_400 + 3600);
    // 04:00 in Berlin is 03:00 UTC in winter and 02:00 UTC in summer.
    let hour = (next / 3600) % 24;
    assert!(hour == 2 || hour == 3, "{hour}");
    // Read back (stored, not kept in memory).
    assert_eq!(s.schedule(id).await, created);

    // Update. The kind cannot change.
    let mut body = restart_body();
    body["frequency"] = json!("cron");
    body["cron"] = json!("30 5 * * 1");
    body["timezone"] = json!("America/New_York");
    let res = Req::put(s.path(&format!("/schedules/{id}")), Some(body.clone()))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let updated = json_body(res).await;
    assert_eq!(updated["cron"], "30 5 * * 1");
    assert_eq!(updated["timezone"], "America/New_York");
    body["kind"] = json!("backup");
    let res = Req::put(s.path(&format!("/schedules/{id}")), Some(body))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error_code(res).await, "schedule_kind_immutable");

    // Invalid requests are refused and change nothing.
    for (patch, code) in [
        (json!({ "minute_of_day": 1440 }), "invalid_schedule"),
        (json!({ "weekday": 7 }), "invalid_schedule"),
        (json!({ "interval_hours": 0 }), "invalid_schedule"),
        (json!({ "interval_hours": 721 }), "invalid_schedule"),
        (json!({ "keep_last": 0 }), "invalid_schedule"),
        (json!({ "timezone": "Mars/Base" }), "invalid_timezone"),
        (
            json!({ "timezone": "../../etc/passwd" }),
            "invalid_timezone",
        ),
        (json!({ "frequency": "cron" }), "invalid_cron"),
        (
            json!({ "frequency": "cron", "cron": "* * * * * *" }),
            "invalid_cron",
        ),
        (
            json!({ "frequency": "cron", "cron": "*/10 * * * *" }),
            "schedule_too_frequent",
        ),
        (
            json!({ "messages": { "ten_min": "a\nb" } }),
            "invalid_message",
        ),
        (
            json!({ "messages": { "ten_min": "x".repeat(201) } }),
            "invalid_message",
        ),
    ] {
        let mut body = restart_body();
        for (k, v) in patch.as_object().expect("object") {
            body[k] = v.clone();
        }
        let res = Req::post(s.path("/schedules"), Some(body))
            .cookie(&s.admin)
            .send(&s.env.app)
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{patch}");
        assert_eq!(error_code(res).await, code, "{patch}");
    }
    let res = Req::post(
        s.path("/schedules"),
        Some(json!({ "kind": "reboot", "enabled": true })),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        s.list().await["schedules"].as_array().expect("list").len(),
        1
    );

    // Commands are validated like console commands.
    for bad in ["", "   ", "say a\nstop"] {
        let res = Req::post(s.path("/schedules"), Some(command_body(bad)))
            .cookie(&s.admin)
            .send(&s.env.app)
            .await;
        assert_eq!(error_code(res).await, "invalid_command", "{bad:?}");
    }
    let command = s.create(command_body("/say hello")).await;
    assert_eq!(command["command"], "say hello");

    let first = s.create(backup_body()).await;
    let mut second = backup_body();
    second["keep_last"] = json!(1);
    let second = s.create(second).await;
    assert_ne!(first["id"], second["id"]);
    assert_eq!(second["keep_last"], 1);

    // Off: kept, but not scheduled.
    let mut off = restart_body();
    off["enabled"] = json!(false);
    let res = Req::put(s.path(&format!("/schedules/{id}")), Some(off))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    let off = json_body(res).await;
    assert_eq!(off["enabled"], false);
    assert!(off["next_run_at"].is_null());

    // Delete.
    let res = Req::delete(s.path(&format!("/schedules/{id}")))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = Req::delete(s.path(&format!("/schedules/{id}")))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(error_code(res).await, "schedule_not_found");

    let audit = s.audit().await;
    for action in [
        "server.schedule_create",
        "server.schedule_update",
        "server.schedule_delete",
    ] {
        assert!(audit.iter().any(|a| a == action), "{action}");
    }
    s.cleanup();
}

#[tokio::test]
async fn schedules_are_limited_per_server() {
    let s = setup().await;
    for _ in 0..crate::db::schedules::MAX_PER_SERVER {
        s.create(restart_body()).await;
    }
    let res = Req::post(s.path("/schedules"), Some(restart_body()))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(error_code(res).await, "too_many_schedules");
    s.cleanup();
}

#[tokio::test]
async fn permissions_depend_on_the_kind() {
    let s = setup().await;
    let restart = s.create(restart_body()).await["id"].as_i64().expect("id");
    let backup = s.create(backup_body()).await["id"].as_i64().expect("id");

    let viewer_id = create_user(&s.env.app, &s.admin, "viewer", "moderator").await;
    let backups_id = create_user(&s.env.app, &s.admin, "backups", "moderator").await;
    let settings_id = create_user(&s.env.app, &s.admin, "settings", "moderator").await;
    create_user(&s.env.app, &s.admin, "nogrant", "moderator").await;
    grant(&s.env, viewer_id, &s.id, &[Permission::View]).await;
    grant(&s.env, backups_id, &s.id, &[Permission::Backups]).await;
    grant(&s.env, settings_id, &s.id, &[Permission::Settings]).await;
    let viewer = login_cookie(&s.env.app, "viewer").await;
    let backups = login_cookie(&s.env.app, "backups").await;
    let settings = login_cookie(&s.env.app, "settings").await;
    let nogrant = login_cookie(&s.env.app, "nogrant").await;

    let kinds = |cookie: &str| {
        let req = Req::get(s.path("/schedules")).cookie(cookie);
        let app = s.env.app.clone();
        async move {
            let res = req.send(&app).await;
            assert_eq!(res.status(), StatusCode::OK);
            let body = json_body(res).await;
            let list = body["schedules"]
                .as_array()
                .expect("list")
                .iter()
                .map(|s| s["kind"].as_str().expect("kind").to_string())
                .collect::<Vec<_>>();
            (
                list,
                body["manageable"].clone(),
                body["crash"]["can_edit"].clone(),
            )
        }
    };
    // A viewer sees nothing and may not change anything.
    assert_eq!(kinds(&viewer).await, (vec![], json!([]), json!(false)));
    // Backups: backup schedules only.
    assert_eq!(
        kinds(&backups).await,
        (vec!["backup".to_string()], json!(["backup"]), json!(false))
    );
    // Settings: restarts and commands, not backups.
    assert_eq!(
        kinds(&settings).await,
        (
            vec!["restart".to_string()],
            json!(["restart", "command"]),
            json!(true)
        )
    );

    let crash = json!({ "enabled": true, "max_attempts": 5, "window_min": 30 });
    // (user, method, path, body, expected status)
    let schedule_path = |id: i64| s.path(&format!("/schedules/{id}"));
    let cases: Vec<(&str, Req, StatusCode)> = vec![
        // Viewer: visible server, no permission.
        (
            "viewer create restart",
            Req::post(s.path("/schedules"), Some(restart_body())).cookie(&viewer),
            StatusCode::FORBIDDEN,
        ),
        (
            "viewer create backup",
            Req::post(s.path("/schedules"), Some(backup_body())).cookie(&viewer),
            StatusCode::FORBIDDEN,
        ),
        (
            "viewer crash",
            Req::put(s.path("/crash-policy"), Some(crash.clone())).cookie(&viewer),
            StatusCode::FORBIDDEN,
        ),
        // Backups permission: restarts and commands are forbidden.
        (
            "backups create restart",
            Req::post(s.path("/schedules"), Some(restart_body())).cookie(&backups),
            StatusCode::FORBIDDEN,
        ),
        (
            "backups create command",
            Req::post(s.path("/schedules"), Some(command_body("list"))).cookie(&backups),
            StatusCode::FORBIDDEN,
        ),
        (
            "backups crash",
            Req::put(s.path("/crash-policy"), Some(crash.clone())).cookie(&backups),
            StatusCode::FORBIDDEN,
        ),
        // ... and the restart schedule is not even visible.
        (
            "backups update restart",
            Req::put(schedule_path(restart), Some(restart_body())).cookie(&backups),
            StatusCode::NOT_FOUND,
        ),
        (
            "backups delete restart",
            Req::delete(schedule_path(restart)).cookie(&backups),
            StatusCode::NOT_FOUND,
        ),
        // Settings permission: backups are forbidden (and invisible).
        (
            "settings create backup",
            Req::post(s.path("/schedules"), Some(backup_body())).cookie(&settings),
            StatusCode::FORBIDDEN,
        ),
        (
            "settings update backup",
            Req::put(schedule_path(backup), Some(backup_body())).cookie(&settings),
            StatusCode::NOT_FOUND,
        ),
        (
            "settings delete backup",
            Req::delete(schedule_path(backup)).cookie(&settings),
            StatusCode::NOT_FOUND,
        ),
        // Not visible at all: like a server that does not exist.
        (
            "nogrant list",
            Req::get(s.path("/schedules")).cookie(&nogrant),
            StatusCode::NOT_FOUND,
        ),
        (
            "nogrant create",
            Req::post(s.path("/schedules"), Some(restart_body())).cookie(&nogrant),
            StatusCode::NOT_FOUND,
        ),
        (
            "nogrant update",
            Req::put(schedule_path(restart), Some(restart_body())).cookie(&nogrant),
            StatusCode::NOT_FOUND,
        ),
        (
            "nogrant delete",
            Req::delete(schedule_path(restart)).cookie(&nogrant),
            StatusCode::NOT_FOUND,
        ),
        (
            "nogrant crash",
            Req::put(s.path("/crash-policy"), Some(crash.clone())).cookie(&nogrant),
            StatusCode::NOT_FOUND,
        ),
        // No session.
        (
            "anonymous list",
            Req::get(s.path("/schedules")),
            StatusCode::UNAUTHORIZED,
        ),
        (
            "anonymous create",
            Req::post(s.path("/schedules"), Some(restart_body())),
            StatusCode::UNAUTHORIZED,
        ),
        (
            "anonymous delete",
            Req::delete(schedule_path(restart)),
            StatusCode::UNAUTHORIZED,
        ),
    ];
    for (name, req, expected) in cases {
        let res = req.send(&s.env.app).await;
        assert_eq!(res.status(), expected, "{name}");
    }
    // Nothing changed.
    assert_eq!(
        s.list().await["schedules"].as_array().expect("list").len(),
        2
    );

    // With the right permission: allowed, and audited with the user's name.
    let res = Req::post(s.path("/schedules"), Some(command_body("list")))
        .cookie(&settings)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let res = Req::put(s.path("/crash-policy"), Some(crash))
        .cookie(&settings)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let res = Req::put(schedule_path(backup), Some(backup_body()))
        .cookie(&backups)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let entries = audit_actions(&s.env.app, &s.admin).await;
    assert!(entries
        .iter()
        .any(|e| e["action"] == "server.schedule_create" && e["actor_username"] == "settings"));
    assert!(entries
        .iter()
        .any(|e| e["action"] == "server.crash_policy" && e["actor_username"] == "settings"));
    s.cleanup();
}

#[tokio::test]
async fn crash_policy_is_validated_and_persisted() {
    let s = setup().await;
    for body in [
        json!({ "enabled": true, "max_attempts": 0, "window_min": 10 }),
        json!({ "enabled": true, "max_attempts": 21, "window_min": 10 }),
        json!({ "enabled": true, "max_attempts": 3, "window_min": 0 }),
        json!({ "enabled": true, "max_attempts": 3, "window_min": 1441 }),
    ] {
        let res = Req::put(s.path("/crash-policy"), Some(body.clone()))
            .cookie(&s.admin)
            .send(&s.env.app)
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(error_code(res).await, "invalid_crash_policy");
    }
    let res = Req::put(
        s.path("/crash-policy"),
        Some(json!({ "enabled": false, "max_attempts": 5, "window_min": 60 })),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let crash = s.list().await["crash"].clone();
    assert_eq!(crash["enabled"], false);
    assert_eq!(crash["max_attempts"], 5);
    assert_eq!(crash["window_min"], 60);
    s.cleanup();
}

// --- Scheduler ----------------------------------------------------------------------

#[tokio::test]
async fn scheduler_runs_due_backups_and_applies_retention() {
    let s = setup().await;
    let backup_id = s.create(backup_body()).await["id"].as_i64().expect("id");

    let mut second = backup_body();
    second["keep_last"] = json!(1);
    let second_id = s.create(second).await["id"].as_i64().expect("id");
    s.make_due(second_id, 5).await;
    s.tick(crate::db::now()).await;
    s.runs(second_id, 1).await;

    // Nothing is due yet.
    let now = crate::db::now();
    s.tick(now).await;
    assert!(s.schedule(backup_id).await["runs"]
        .as_array()
        .expect("runs")
        .is_empty());

    for round in 1..=4 {
        s.make_due(backup_id, 5).await;
        let now = crate::db::now();
        s.tick(now).await;
        s.runs(backup_id, round).await;
        // Pushed to the next interval right away, so it cannot fire twice.
        let schedule = s.schedule(backup_id).await;
        assert_eq!(schedule["next_run_at"], now + 3600);
        assert_eq!(schedule["last_run_at"], now);
        assert_eq!(schedule["runs"].as_array().expect("runs").len(), round);
        s.tick(now).await;
        assert_eq!(
            s.schedule(backup_id).await["runs"]
                .as_array()
                .expect("runs")
                .len(),
            round,
            "not run twice"
        );
    }
    let runs = s.schedule(backup_id).await["runs"].clone();
    assert_eq!(runs[0]["status"], "success");
    assert_eq!(runs[0]["message"], "backup_saved");

    let list = json_body(s.get(&s.path("/backups")).await).await;
    let scheduled: Vec<_> = list["backups"]
        .as_array()
        .expect("backups")
        .iter()
        .filter(|b| b["kind"] == "scheduled")
        .collect();
    assert_eq!(
        scheduled.len(),
        3,
        "the second schedule retains its own archive"
    );
    assert!(scheduled
        .iter()
        .all(|b| b["status"] == "complete" && b["created_by"].is_null()));
    let audit = s.audit().await;
    assert_eq!(
        audit
            .iter()
            .filter(|a| *a == "server.backup_delete")
            .count(),
        2
    );
    assert!(audit.iter().any(|a| a == "server.schedule_run"));
    s.cleanup();
}

#[tokio::test]
async fn scheduled_backup_retries_later_when_the_server_is_not_ready() {
    let s = setup().await;
    let id = s.create(backup_body()).await["id"].as_i64().expect("id");
    s.env
        .docker
        .set_container_state(&s.container, ContainerState::Restarting, Health::None);
    s.make_due(id, 5).await;
    let now = crate::db::now();
    s.tick(now).await;
    let schedule = s.schedule(id).await;
    assert_eq!(schedule["next_run_at"], now + crate::scheduler::RETRY_SECS);
    assert!(schedule["last_run_at"].is_null(), "it did not run");
    assert!(schedule["runs"].as_array().expect("runs").is_empty());
    s.cleanup();
}

#[tokio::test]
async fn scheduled_restart_restarts_a_running_server() {
    let s = setup().await;
    let id = s.create(restart_body()).await["id"].as_i64().expect("id");
    s.run();
    s.make_due(id, 5).await;
    let now = crate::db::now();
    s.tick(now).await;
    let runs = s.runs(id, 1).await;
    assert_eq!(runs[0]["status"], "success");
    assert_eq!(runs[0]["message"], "restarted");
    assert!(s.calls().contains(&format!("restart {}", s.container)));
    // Moved on to the next day's run.
    let next = s.schedule(id).await["next_run_at"].as_i64().expect("next");
    assert!(next > now);
    assert!(s.audit().await.iter().any(|a| a == "server.schedule_run"));
    s.cleanup();
}

#[tokio::test]
async fn scheduled_restart_skips_sleeping_stopped_and_busy_servers() {
    let s = setup().await;
    let id = s.create(restart_body()).await["id"].as_i64().expect("id");

    // Stopped.
    s.make_due(id, 5).await;
    s.tick(crate::db::now()).await;
    let runs = s.runs(id, 1).await;
    assert_eq!(
        (runs[0]["status"].clone(), runs[0]["message"].clone()),
        (json!("skipped"), json!("server_not_running"))
    );

    // Sleeping (autopause): not woken up.
    s.run();
    std::fs::write(s.sleep_marker(), "").expect("marker");
    s.make_due(id, 5).await;
    s.tick(crate::db::now()).await;
    let runs = s.runs(id, 2).await;
    assert_eq!(runs[0]["status"], "skipped");
    assert_eq!(runs[0]["message"], "server_sleeping");

    // Starting.
    std::fs::remove_file(s.sleep_marker()).expect("marker");
    s.env
        .docker
        .set_container_state(&s.container, ContainerState::Running, Health::Starting);
    s.make_due(id, 5).await;
    s.tick(crate::db::now()).await;
    let runs = s.runs(id, 3).await;
    assert_eq!(runs[0]["message"], "server_busy");

    assert!(
        !s.calls().iter().any(|c| c.starts_with("restart")),
        "{:?}",
        s.calls()
    );
    // Skips are not audited as executions.
    assert!(!s.audit().await.iter().any(|a| a == "server.schedule_run"));
    s.cleanup();
}

#[tokio::test]
async fn scheduled_command_needs_an_awake_server() {
    let s = setup().await;
    let id = s.create(command_body("say hi")).await["id"]
        .as_i64()
        .expect("id");
    // Sleeping: skipped, never woken.
    s.run();
    std::fs::write(s.sleep_marker(), "").expect("marker");
    s.make_due(id, 5).await;
    s.tick(crate::db::now()).await;
    let runs = s.runs(id, 1).await;
    assert_eq!(
        (runs[0]["status"].clone(), runs[0]["message"].clone()),
        (json!("skipped"), json!("server_sleeping"))
    );
    // Awake, but RCON cannot be reached (the fake container has no address):
    // the failure is recorded and audited with the command.
    std::fs::remove_file(s.sleep_marker()).expect("marker");
    s.make_due(id, 5).await;
    s.tick(crate::db::now()).await;
    let runs = s.runs(id, 2).await;
    assert_eq!(
        (runs[0]["status"].clone(), runs[0]["message"].clone()),
        (json!("failed"), json!("rcon_unavailable"))
    );
    let entries = audit_actions(&s.env.app, &s.admin).await;
    assert!(entries.iter().any(|e| e["action"] == "server.schedule_run"
        && e["details"]
            .as_str()
            .is_some_and(|d| d.contains("say hi") && d.contains("failed"))));
    s.cleanup();
}

#[tokio::test]
async fn missed_runs_are_not_made_up() {
    let s = setup().await;
    let id = s.create(restart_body()).await["id"].as_i64().expect("id");
    s.run();

    // Due long before craftd got to it (the host was suspended).
    s.make_due(id, 3600).await;
    let now = crate::db::now();
    s.tick(now).await;
    let runs = s.runs(id, 1).await;
    assert_eq!(runs[0]["status"], "missed");
    assert!(!s.calls().iter().any(|c| c.starts_with("restart")));
    let schedule = s.schedule(id).await;
    assert!(schedule["next_run_at"].as_i64().expect("next") > now);
    assert!(schedule["last_run_at"].is_null());

    // Due only seconds ago, but before this craftd process started.
    s.make_due(id, 10).await;
    let now = crate::db::now();
    s.tick_since(now, now - 5).await;
    let runs = s.runs(id, 2).await;
    assert_eq!(runs[0]["status"], "missed");
    assert!(!s.calls().iter().any(|c| c.starts_with("restart")));

    // Missed runs are not executions: nothing in the audit log.
    assert!(!s.audit().await.iter().any(|a| a == "server.schedule_run"));
    s.cleanup();
}

#[tokio::test]
async fn schedules_survive_a_restart_of_craftd() {
    let s = setup().await;
    let id = s.create(restart_body()).await["id"].as_i64().expect("id");
    let before = s.schedule(id).await;
    // A new scheduler (fresh in-memory state) finds the same schedule and
    // does not touch it before it is due.
    s.tick(crate::db::now()).await;
    assert_eq!(s.schedule(id).await, before);
    s.cleanup();
}

#[tokio::test]
async fn restarts_are_announced_ahead_of_time() {
    let s = setup().await;
    let id = s.create(restart_body()).await["id"].as_i64().expect("id");
    s.run();
    let secs = std::time::Duration::from_secs;
    // Ticks at `now` with a restart in `run_in` seconds; returns how long the
    // scheduler sleeps and which announcements it handled.
    let check = |run_in: i64, mut progress: HashMap<i64, Progress>| {
        let s = &s;
        async move {
            let now = crate::db::now();
            sqlx::query("UPDATE schedules SET next_run_at = ?2 WHERE id = ?1")
                .bind(id)
                .bind(now + run_in)
                .execute(&s.env.db)
                .await
                .expect("update");
            let sleep = crate::scheduler::tick(&s.env.state, now, 0, &mut progress)
                .await
                .expect("tick");
            (sleep, progress.get(&id).copied(), now + run_in)
        }
    };

    // More than ten minutes away: nothing to announce, it only polls.
    let (sleep, progress, _) = check(3600, HashMap::new()).await;
    assert_eq!((sleep, progress), (crate::scheduler::TICK, None));
    let (sleep, progress, _) = check(700, HashMap::new()).await;
    assert_eq!((sleep, progress), (crate::scheduler::TICK, None));

    // The 10-minute mark just passed: announced, and the scheduler wakes up
    // for the next one (the 1-minute mark is 530 s away, so it polls).
    let (sleep, progress, run_at) = check(595, HashMap::new()).await;
    assert_eq!(
        progress,
        Some(Progress {
            run_at,
            handled: 0b001
        })
    );
    assert_eq!(sleep, crate::scheduler::TICK);

    // Seconds before the 1-minute mark: it wakes up exactly then.
    let handled = HashMap::new();
    let (sleep, progress, run_at) = check(70, handled).await;
    // The 10-minute announcement is long past: dropped, not sent.
    assert_eq!(
        progress,
        Some(Progress {
            run_at,
            handled: 0b001
        })
    );
    assert_eq!(sleep, secs(10));
    // Just before the 10-second mark.
    let (sleep, progress, _) = check(15, HashMap::new()).await;
    assert_eq!(progress.map(|p| p.handled), Some(0b011));
    assert_eq!(sleep, secs(5));
    // Right before the restart: nothing left but the restart itself.
    let (sleep, progress, _) = check(4, HashMap::new()).await;
    assert_eq!(progress.map(|p| p.handled), Some(0b111));
    assert_eq!(sleep, secs(4));

    // Disabled announcements and other kinds are not tracked.
    let mut body = restart_body();
    body["announce"] = json!(false);
    let res = Req::put(s.path(&format!("/schedules/{id}")), Some(body))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let (_, progress, _) = check(595, HashMap::new()).await;
    assert_eq!(progress, None);
    s.cleanup();
}

// --- Crash handling -----------------------------------------------------------------

fn die(s: &Setup, code: Option<i64>) -> ContainerEvent {
    ContainerEvent {
        container_id: s.container.clone(),
        server_id: s.id.parse().expect("uuid"),
        kind: EventKind::Die { exit_code: code },
    }
}

async fn status(s: &Setup) -> String {
    let res = s.get(&s.path("")).await;
    json_body(res).await["status"]
        .as_str()
        .expect("status")
        .to_string()
}

fn exited(s: &Setup) {
    s.env
        .docker
        .set_container_state(&s.container, ContainerState::Exited, Health::None);
}

fn starts(s: &Setup) -> usize {
    s.calls()
        .iter()
        .filter(|c| **c == format!("start {}", s.container))
        .count()
}

#[tokio::test]
async fn crashed_servers_are_restarted_up_to_the_limit() {
    let s = setup().await;
    s.env
        .state
        .crash
        .set_restart_delay(std::time::Duration::ZERO);
    s.run();
    for attempt in 1..=3 {
        exited(&s);
        crash::handle(&s.env.state, die(&s, Some(137))).await;
        assert_eq!(starts(&s), attempt, "restart {attempt}");
        assert_eq!(status(&s).await, "running");
    }
    // The fourth crash within the window: craftd gives up.
    exited(&s);
    crash::handle(&s.env.state, die(&s, Some(137))).await;
    assert_eq!(starts(&s), 3);
    assert_eq!(status(&s).await, "crashed");
    assert_eq!(s.list().await["crash"]["crashed"], true);
    let audit = s.audit().await;
    assert_eq!(
        audit
            .iter()
            .filter(|a| *a == "server.crash_restart")
            .count(),
        3
    );
    assert_eq!(audit.iter().filter(|a| *a == "server.crashed").count(), 1);

    // Starting it again clears the mark.
    let res = Req::post(s.path("/start"), None)
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(status(&s).await, "running");
    assert_eq!(s.list().await["crash"]["crashed"], false);
    s.cleanup();
}

#[tokio::test]
async fn crash_restart_replaces_an_outdated_container_first() {
    let s = setup().await;
    s.env
        .state
        .crash
        .set_restart_delay(std::time::Duration::ZERO);
    s.run();
    // Created by an older craftd (e.g. without NET_RAW for autopause).
    s.env.docker.make_outdated(&s.container);
    exited(&s);
    crash::handle(&s.env.state, die(&s, Some(137))).await;
    let calls = s.calls();
    let created: Vec<&String> = calls.iter().filter(|c| c.starts_with("create ")).collect();
    assert_eq!(created.len(), 2, "initial and replacement: {calls:?}");
    let new = created[1].trim_start_matches("create ");
    assert!(calls.contains(&format!("start {new}")), "{calls:?}");
    assert_eq!(starts(&s), 0, "the outdated container is not started");
    s.cleanup();
}

const FABRIC_LOG: [&str; 8] = [
    "[init] Starting the Minecraft server...",
    "[17:52:39] [main/INFO]: Loading Minecraft 26.4 with Fabric Loader 0.20.1",
    "[17:52:39] [main/WARN]: Mod resolution failed",
    "[17:52:39] [main/ERROR]: Incompatible mods found!",
    "net.fabricmc.loader.impl.FormattedException: Some of your mods are incompatible with the game or each other!",
    "         - Install almanac, version 1.26.11.1 or later.",
    "         at net.fabricmc.loader.impl.FormattedException.ofLocalized(FormattedException.java:51)",
    "2026-12-18T17:52:39.738Z\tWARN\tmc-server-runner\tMinecraft server failed. {\"exitCode\": 1}",
];

#[tokio::test]
async fn the_limit_holds_when_docker_restarts_the_container_itself() {
    let s = setup().await;
    s.env
        .state
        .crash
        .set_restart_delay(std::time::Duration::ZERO);
    // A container from an old craftd: Docker restarts it on every exit.
    s.env.docker.set_auto_restart(&s.container);
    for line in FABRIC_LOG {
        // Real Docker chunks end with the newline.
        s.env.docker.append_log(&s.container, &format!("{line}\n"));
    }
    s.run();
    for attempt in 1..=3 {
        exited(&s);
        crash::handle(&s.env.state, die(&s, Some(1))).await;
        assert_eq!(starts(&s), attempt);
    }
    assert!(s
        .calls()
        .contains(&format!("disable_auto_restart {}", s.container)));
    // Over the limit while Docker has already brought the container back:
    // it is stopped and marked as crashed.
    s.env.docker.set_auto_restart(&s.container);
    s.env
        .docker
        .set_container_state(&s.container, ContainerState::Running, Health::None);
    crash::handle(&s.env.state, die(&s, Some(1))).await;
    assert_eq!(starts(&s), 3);
    assert!(s.calls().contains(&format!("stop {}", s.container)));
    assert_eq!(status(&s).await, "crashed");
    let server = json_body(s.get(&s.path("")).await).await;
    let reason = server["crash_reason"].as_str().expect("reason");
    assert!(reason.contains("Incompatible mods found!"), "{reason}");
    assert!(reason.contains("Install almanac"), "{reason}");
    assert!(!reason.contains("mc-server-runner"), "{reason}");

    // Starting it again clears the mark and the reason.
    let res = Req::post(s.path("/start"), None)
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let server = json_body(s.get(&s.path("")).await).await;
    assert_eq!(server["crash_reason"], Value::Null);
    s.cleanup();
}

#[tokio::test]
async fn clean_exits_and_stops_by_craftd_are_not_crashes() {
    let s = setup().await;
    s.env
        .state
        .crash
        .set_restart_delay(std::time::Duration::ZERO);
    s.run();
    // Exit code 0 (e.g. /stop in the console) and unknown codes.
    exited(&s);
    crash::handle(&s.env.state, die(&s, Some(0))).await;
    crash::handle(&s.env.state, die(&s, None)).await;
    // Another container's event.
    let mut foreign = die(&s, Some(1));
    foreign.container_id = "somebody-else".to_string();
    crash::handle(&s.env.state, foreign).await;
    assert_eq!(starts(&s), 0);
    assert_eq!(status(&s).await, "stopped");

    // Stopped through craftd: exit code 137 after the timeout is expected.
    s.run();
    let res = Req::post(s.path("/stop"), None)
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    crash::handle(&s.env.state, die(&s, Some(137))).await;
    assert_eq!(starts(&s), 0);
    assert_eq!(status(&s).await, "stopped");

    // But once it was started again, a crash counts.
    crash::handle(
        &s.env.state,
        ContainerEvent {
            kind: EventKind::Start,
            ..die(&s, None)
        },
    )
    .await;
    s.run();
    exited(&s);
    crash::handle(&s.env.state, die(&s, Some(1))).await;
    assert_eq!(starts(&s), 1);
    s.cleanup();
}

#[tokio::test]
async fn crash_restart_can_be_turned_off_and_tuned() {
    let s = setup().await;
    s.env
        .state
        .crash
        .set_restart_delay(std::time::Duration::ZERO);
    // Off: the server is marked as crashed right away.
    Req::put(
        s.path("/crash-policy"),
        Some(json!({ "enabled": false, "max_attempts": 3, "window_min": 10 })),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    s.run();
    exited(&s);
    crash::handle(&s.env.state, die(&s, Some(1))).await;
    assert_eq!(starts(&s), 0);
    assert_eq!(status(&s).await, "crashed");

    // One attempt allowed.
    Req::put(
        s.path("/crash-policy"),
        Some(json!({ "enabled": true, "max_attempts": 1, "window_min": 10 })),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    crash::handle(
        &s.env.state,
        ContainerEvent {
            kind: EventKind::Start,
            ..die(&s, None)
        },
    )
    .await;
    assert_eq!(status(&s).await, "stopped");
    s.run();
    exited(&s);
    crash::handle(&s.env.state, die(&s, Some(1))).await;
    assert_eq!(starts(&s), 1);
    exited(&s);
    crash::handle(&s.env.state, die(&s, Some(1))).await;
    assert_eq!(starts(&s), 1);
    assert_eq!(status(&s).await, "crashed");
    s.cleanup();
}

#[tokio::test]
async fn the_watcher_reacts_to_docker_events_and_turns_off_restart_policies() {
    let s = setup().await;
    s.env
        .state
        .crash
        .set_restart_delay(std::time::Duration::ZERO);
    s.env.docker.set_auto_restart(&s.container);
    s.run();
    crash::spawn(s.env.state.clone());
    // Docker's own restart policy is switched off first ...
    for _ in 0..250 {
        if s.calls()
            .contains(&format!("disable_auto_restart {}", s.container))
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(s
        .calls()
        .contains(&format!("disable_auto_restart {}", s.container)));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    // ... then crashes arrive as events.
    exited(&s);
    s.env.docker.emit(die(&s, Some(137)));
    for _ in 0..250 {
        if starts(&s) == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(starts(&s), 1);

    // After the connection to Docker was lost, the watcher connects again.
    s.env.docker.close_events();
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    exited(&s);
    s.env.docker.emit(die(&s, Some(137)));
    for _ in 0..250 {
        if starts(&s) == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(starts(&s), 2);
    s.cleanup();
}

#[tokio::test]
async fn backup_restarts_only_after_archive_and_saving_are_complete() {
    use crate::rcon::{read_packet, Packet};
    use tokio::io::AsyncWriteExt;

    let s = setup().await;
    s.run();
    let endpoint = ([127, 0, 0, 21], crate::rcon::PORT);
    let listener = tokio::net::TcpListener::bind(std::net::SocketAddr::from(endpoint))
        .await
        .expect("RCON listener");
    s.env.docker.set_ip(&s.container, endpoint.0.into());
    let rcon = tokio::spawn(async move {
        let (mut client, _) = listener.accept().await.expect("connect");
        let login = read_packet(&mut client).await.expect("login");
        client
            .write_all(
                &Packet {
                    id: login.id,
                    kind: 2,
                    body: vec![],
                }
                .encode()
                .unwrap(),
            )
            .await
            .unwrap();
        for (command, reply) in [
            ("save-off", "Automatic saving is now disabled"),
            ("save-all flush", "Saved the game"),
            ("save-on", "Automatic saving is now enabled"),
        ] {
            let packet = read_packet(&mut client).await.expect("command");
            assert_eq!(packet.body, command.as_bytes());
            client
                .write_all(
                    &Packet {
                        id: packet.id,
                        kind: 0,
                        body: reply.as_bytes().to_vec(),
                    }
                    .encode()
                    .unwrap(),
                )
                .await
                .unwrap();
        }
    });
    let mut body = backup_body();
    body["restart_after_backup"] = json!(true);
    let id = s.create(body).await["id"].as_i64().unwrap();
    s.make_due(id, 1).await;
    s.tick(crate::db::now()).await;
    let runs = s.runs(id, 1).await;
    rcon.await.unwrap();
    assert_eq!(runs[0]["message"], "backup_restarted");
    assert!(s.calls().contains(&format!("restart {}", s.container)));
    let listing = json_body(s.get(&s.path("/backups")).await).await;
    assert_eq!(listing["backups"][0]["status"], "complete");
    s.cleanup();
}

#[tokio::test]
async fn unsuccessful_backup_never_restarts_the_server() {
    let s = setup().await;
    s.run(); // Fake Docker without an IP: the RCON flush will fail.
    let mut body = backup_body();
    body["restart_after_backup"] = json!(true);
    let id = s.create(body).await["id"].as_i64().unwrap();
    s.make_due(id, 1).await;
    s.tick(crate::db::now()).await;
    assert_eq!(s.runs(id, 1).await[0]["status"], "failed");
    assert!(!s.calls().contains(&format!("restart {}", s.container)));
    s.cleanup();
}
