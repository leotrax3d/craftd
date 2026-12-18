//! Starting servers again after craftd restarted: the flags, the boot run and
//! the setting, against a fake Docker daemon.

use std::time::Duration;

use super::servers::{container_id, create_server, grant};
use super::*;
use crate::{
    auth::permissions::Permission,
    docker::{ContainerEvent, ContainerState, EventKind, Health},
    scheduler::{
        autostart::{self, Pace},
        crash,
    },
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
    let container = container_id(&env, &id).await;
    Setup {
        env,
        admin,
        id,
        container,
    }
}

const NO_WAIT: Pace = Pace {
    settle: Duration::ZERO,
    stagger: Duration::ZERO,
    retry_pause: Duration::ZERO,
};

impl Setup {
    fn path(&self, suffix: &str) -> String {
        format!("/api/v1/servers/{}{suffix}", self.id)
    }

    async fn post(&self, suffix: &str) {
        let res = Req::post(self.path(suffix), None)
            .cookie(&self.admin)
            .send(&self.env.app)
            .await;
        assert_eq!(res.status(), StatusCode::OK, "{suffix}");
    }

    async fn desired(&self) -> bool {
        sqlx::query_scalar("SELECT desired_running FROM servers WHERE id = ?1")
            .bind(&self.id)
            .fetch_one(&self.env.db)
            .await
            .expect("flag")
    }

    async fn set_desired(&self, on: bool) {
        sqlx::query("UPDATE servers SET desired_running = ?2 WHERE id = ?1")
            .bind(&self.id)
            .bind(on)
            .execute(&self.env.db)
            .await
            .expect("update");
    }

    fn set_state(&self, state: ContainerState) {
        self.env
            .docker
            .set_container_state(&self.container, state, Health::Healthy);
    }

    fn starts(&self) -> usize {
        let call = format!("start {}", self.container);
        self.env
            .docker
            .calls()
            .iter()
            .filter(|c| **c == call)
            .count()
    }

    fn die(&self, code: Option<i64>) -> ContainerEvent {
        ContainerEvent {
            container_id: self.container.clone(),
            server_id: self.id.parse().expect("uuid"),
            kind: EventKind::Die { exit_code: code },
        }
    }

    async fn boot(&self) {
        autostart::run(&self.env.state, NO_WAIT).await.expect("run");
    }

    async fn audit(&self) -> Vec<Value> {
        audit_actions(&self.env.app, &self.admin).await
    }

    fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.env.paths.data_dir);
    }
}

#[tokio::test]
async fn start_and_stop_through_craftd_set_the_flag() {
    let s = setup().await;
    assert!(!s.desired().await, "a new server is not running");
    s.post("/start").await;
    assert!(s.desired().await);
    s.post("/stop").await;
    assert!(!s.desired().await);
    s.post("/start").await;
    s.post("/restart").await;
    assert!(s.desired().await);
    s.post("/kill").await;
    assert!(!s.desired().await);
    s.cleanup();
}

#[tokio::test]
async fn a_server_that_was_running_is_started_again_and_audited() {
    let s = setup().await;
    s.set_desired(true).await;
    s.boot().await;
    assert_eq!(s.starts(), 1);
    let entry = s
        .audit()
        .await
        .into_iter()
        .find(|e| e["action"] == "server.autostart")
        .expect("audit entry");
    assert!(entry["actor_username"].is_null(), "written as the system");
    assert_eq!(entry["target_name"], "Survival");
    s.cleanup();
}

#[tokio::test]
async fn servers_that_should_stay_down_are_left_alone() {
    let s = setup().await;
    // Stopped by a user (or never started).
    s.boot().await;
    assert_eq!(s.starts(), 0);

    // Setting off.
    s.set_desired(true).await;
    let res = Req::put(s.path("/autostart"), Some(json!({ "enabled": false })))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    s.boot().await;
    assert_eq!(s.starts(), 0);

    // Setting on again, but craftd gave up on it after crashes.
    let res = Req::put(s.path("/autostart"), Some(json!({ "enabled": true })))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    crate::db::servers::set_crashed(&s.env.db, s.id.parse().expect("uuid"), Some(1))
        .await
        .expect("crashed");
    s.boot().await;
    assert_eq!(s.starts(), 0);
    s.cleanup();
}

#[tokio::test]
async fn running_servers_are_marked_and_not_started_twice() {
    let s = setup().await;
    // Started while craftd was down (or before the upgrade).
    s.set_state(ContainerState::Running);
    assert!(!s.desired().await);
    s.boot().await;
    assert!(s.desired().await);
    assert_eq!(s.starts(), 0);
    s.cleanup();
}

#[tokio::test]
async fn several_servers_all_start() {
    let s = setup().await;
    let second = create_server(&s.env, &s.admin, "Creative", 25571).await;
    let second = second["id"].as_str().expect("id").to_string();
    let second_container = container_id(&s.env, &second).await;
    s.set_desired(true).await;
    sqlx::query("UPDATE servers SET desired_running = 1 WHERE id = ?1")
        .bind(&second)
        .execute(&s.env.db)
        .await
        .expect("flag");
    s.boot().await;
    let calls = s.env.docker.calls();
    assert!(calls.contains(&format!("start {}", s.container)));
    assert!(calls.contains(&format!("start {second_container}")));
    s.cleanup();
}

#[tokio::test]
async fn exits_update_the_flag() {
    let s = setup().await;
    s.env.state.crash.set_restart_delay(Duration::ZERO);
    s.post("/start").await;
    assert!(s.desired().await);

    // A crash that is restarted keeps the flag.
    s.set_state(ContainerState::Exited);
    crash::handle(&s.env.state, s.die(Some(137))).await;
    assert!(s.desired().await);

    // A clean exit (`/stop` in the console) clears it.
    s.set_state(ContainerState::Exited);
    crash::handle(&s.env.state, s.die(Some(0))).await;
    assert!(!s.desired().await);

    // The container starting again (however) sets it.
    crash::handle(
        &s.env.state,
        ContainerEvent {
            kind: EventKind::Start,
            ..s.die(None)
        },
    )
    .await;
    assert!(s.desired().await);

    // craftd shutting down: the containers stopping with the host change nothing.
    s.env.state.crash.set_shutting_down();
    crash::handle(&s.env.state, s.die(Some(0))).await;
    crash::handle(&s.env.state, s.die(Some(143))).await;
    assert!(s.desired().await);
    s.cleanup();
}

#[tokio::test]
async fn giving_up_after_crashes_clears_the_flag() {
    let s = setup().await;
    sqlx::query("UPDATE servers SET crash_restart = 0 WHERE id = ?1")
        .bind(&s.id)
        .execute(&s.env.db)
        .await
        .expect("policy");
    s.post("/start").await;
    s.set_state(ContainerState::Exited);
    crash::handle(&s.env.state, s.die(Some(1))).await;
    assert!(!s.desired().await);
    s.cleanup();
}

#[tokio::test]
async fn the_setting_is_listed_audited_and_needs_the_settings_permission() {
    let s = setup().await;
    let res = Req::get(s.path("/schedules"))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(json_body(res).await["autostart"], true, "on by default");

    let viewer_id = create_user(&s.env.app, &s.admin, "viewer", "viewer").await;
    grant(&s.env, viewer_id, &s.id, &[Permission::View]).await;
    let viewer = login_cookie(&s.env.app, "viewer").await;
    let res = Req::put(s.path("/autostart"), Some(json!({ "enabled": false })))
        .cookie(&viewer)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = Req::put(s.path("/autostart"), Some(json!({ "enabled": false })))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let res = Req::get(s.path("/schedules"))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(json_body(res).await["autostart"], false);
    let entry = s
        .audit()
        .await
        .into_iter()
        .find(|e| e["action"] == "server.autostart_set")
        .expect("audit entry");
    assert_eq!(entry["actor_username"], "admin");
    assert_eq!(entry["details"], "off");
    s.cleanup();
}
