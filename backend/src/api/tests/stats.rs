//! Integration tests for the statistics sampler and endpoints.

use super::servers::{container_id, create_server, grant};
use super::*;
use crate::{
    auth::permissions::Permission,
    db::stats::{self as store, Res, UpState},
    docker::{ContainerState, ContainerStats, Health},
    minecraft::ping::testing::serve_status,
    stats::Sampler,
};

/// A sampling moment inside the last hour, on the 30-second grid.
fn recent(seconds_ago: i64) -> i64 {
    let now = db::now();
    now - now % 30 - seconds_ago
}

async fn raw(env: &TestEnv, id: &str, from: i64, to: i64) -> Vec<store::Bucket> {
    let id = uuid::Uuid::parse_str(id).expect("uuid");
    store::series(&env.db, id, Res::Raw, 30, from, to)
        .await
        .expect("series")
}

#[tokio::test]
async fn sampler_records_states_without_waking_sleeping_servers() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let connections = serve_status(listener, r#"{"players":{"max":20,"online":3}}"#);
    let server = create_server(&env, &admin, "sampled", port).await;
    let id = server["id"].as_str().expect("id").to_string();
    let uuid = uuid::Uuid::parse_str(&id).expect("uuid");
    let container = container_id(&env, &id).await;
    env.docker.set_stats(
        &container,
        ContainerStats {
            cpu_total_ns: 5_000_000_000,
            memory_used_bytes: 1500 * 1024 * 1024,
            memory_limit_bytes: 2560 * 1024 * 1024,
            net_rx_bytes: 1000,
            net_tx_bytes: 2000,
        },
    );
    let sampler = Sampler::default();
    let t = recent(600);
    let at = |i: i64| t + i * 30;

    // Stopped: only the state. The server directory is measured once.
    sampler.tick(&env.state, at(0)).await;
    sampler.tick(&env.state, at(1)).await;
    // Awake: resources and the player count from the ping (the fake
    // container has no address for RCON).
    env.docker
        .set_container_state(&container, ContainerState::Running, Health::Healthy);
    sampler.tick(&env.state, at(2)).await;
    // Still starting: resources, but nobody is asked.
    env.docker
        .set_container_state(&container, ContainerState::Running, Health::Starting);
    sampler.tick(&env.state, at(3)).await;
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 1);
    env.docker
        .set_container_state(&container, ContainerState::Running, Health::Healthy);
    // Sleeping: the marker means autopause; no ping, no stats, and open
    // sessions end.
    store::apply_sessions(&env.db, uuid, at(3), &["Alex".to_string()], &[])
        .await
        .expect("session");
    let marker = env.paths.server_dir(uuid).join(crate::docker::SLEEP_MARKER);
    std::fs::write(&marker, b"").expect("marker");
    sampler.tick(&env.state, at(4)).await;
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(store::open_sessions(&env.db, uuid)
        .await
        .expect("open")
        .is_empty());
    std::fs::remove_file(&marker).expect("remove marker");
    // Crashed: stopped after craftd gave up restarting.
    env.docker
        .set_container_state(&container, ContainerState::Exited, Health::None);
    crate::db::servers::set_crashed(&env.db, uuid, Some(at(5)))
        .await
        .expect("crashed");
    sampler.tick(&env.state, at(5)).await;
    // In between states (stopping): no row at all.
    env.docker
        .set_container_state(&container, ContainerState::Paused, Health::None);
    sampler.tick(&env.state, at(6)).await;

    let rows = raw(&env, &id, t, at(10)).await;
    let state = |b: &store::Bucket| (b.n_run, b.n_sleep, b.n_stop, b.n_crash);
    assert_eq!(
        rows.iter().map(state).collect::<Vec<_>>(),
        vec![
            (0, 0, 1, 0),
            (0, 0, 1, 0),
            (1, 0, 0, 0),
            (1, 0, 0, 0),
            (0, 1, 0, 0),
            (0, 0, 0, 1),
        ]
    );
    // Stopped: nothing measured, but the disk size once.
    assert_eq!(rows[0].players_avg, None);
    assert!(rows[0].disk_mb.is_some());
    assert_eq!(rows[1].disk_mb, None);
    // Awake.
    assert_eq!(rows[2].players_avg, Some(3.0));
    assert_eq!(rows[2].mem_avg, Some(1500.0));
    assert_eq!(rows[2].mem_limit_mb, Some(2560.0));
    assert_eq!(rows[2].cpu_avg, None, "CPU needs a second sample");
    assert_eq!(rows[2].tps_avg, None);
    // Starting: resources only.
    assert_eq!(rows[3].players_avg, None);
    assert_eq!(rows[3].mem_avg, Some(1500.0));
    // Sleeping: nobody is online, nothing else is known.
    assert_eq!(rows[4].players_avg, Some(0.0));
    assert_eq!(rows[4].mem_avg, None);
}

#[tokio::test]
async fn disk_is_measured_every_fifteen_minutes() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "disk", 25590).await;
    let uuid = uuid::Uuid::parse_str(server["id"].as_str().expect("id")).expect("uuid");
    std::fs::write(
        env.paths.server_dir(uuid).join("world.dat"),
        vec![0u8; 3 * 1024 * 1024],
    )
    .expect("file");
    let sampler = Sampler::default();
    let t = recent(3600);
    let mut measured = Vec::new();
    for i in 0..35 {
        sampler.tick(&env.state, t + i * 30).await;
        let rows = raw(&env, &uuid.to_string(), t + i * 30, t + i * 30 + 30).await;
        if let Some(mb) = rows[0].disk_mb {
            measured.push((i, mb));
        }
    }
    // Every 30th sample is 15 minutes apart.
    assert_eq!(
        measured.iter().map(|m| m.0).collect::<Vec<_>>(),
        vec![0, 30]
    );
    assert!(measured[0].1 >= 3.0 && measured[0].1 < 3.5, "{measured:?}");
}

#[tokio::test]
async fn series_and_player_endpoints() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "charts", 25591).await;
    let id = server["id"].as_str().expect("id").to_string();
    let uuid = uuid::Uuid::parse_str(&id).expect("uuid");
    let t = recent(300);
    let samples: Vec<_> = (0..4)
        .map(|i| {
            let mut s = store::Sample::new(uuid, t + i * 30, UpState::Run);
            s.players = Some(i as f64);
            s.tps = Some(20.0);
            s.cpu = Some(12.345);
            s
        })
        .collect();
    store::insert_raw(&env.db, &samples).await.expect("insert");
    store::apply_sessions(&env.db, uuid, t, &["Alex".to_string()], &[])
        .await
        .expect("join");
    store::apply_sessions(&env.db, uuid, t + 90, &[], &["Alex".to_string()])
        .await
        .expect("leave");

    let get = |path: String, cookie: String| {
        let app = env.app.clone();
        async move { Req::get(path).cookie(&cookie).send(&app).await }
    };

    let res = get(
        format!("/api/v1/servers/{id}/stats?range=1h"),
        admin.clone(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = json_body(res).await;
    assert_eq!(body["range"], "1h");
    assert_eq!(body["step"], 30);
    for key in [
        "ts", "players", "tps", "mspt", "cpu", "mem", "rx", "tx", "disk",
    ] {
        assert_eq!(body[key].as_array().expect(key).len(), 120, "{key}");
    }
    let at = body["ts"]
        .as_array()
        .expect("ts")
        .iter()
        .position(|v| *v == json!(t + 90))
        .expect("grid contains the sample");
    assert_eq!(body["players"][at], 3.0);
    assert_eq!(body["cpu"][at], 12.35, "rounded to two decimals");
    assert!(body["players"][at + 1].is_null(), "gaps are null");
    assert_eq!(body["uptime"][0]["state"], "running");
    assert_eq!(body["uptime"][0]["to"], t + 120);
    assert_eq!(body["uptime_percent"], 100.0);

    // Default range, and every named range answers.
    for range in ["24h", "7d", "30d", "1y"] {
        let res = get(
            format!("/api/v1/servers/{id}/stats?range={range}"),
            admin.clone(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK, "{range}");
        assert_eq!(json_body(res).await["range"], range);
    }
    let res = get(format!("/api/v1/servers/{id}/stats"), admin.clone()).await;
    assert_eq!(json_body(res).await["range"], "24h");
    let res = get(
        format!("/api/v1/servers/{id}/stats?range=2h"),
        admin.clone(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let res = get(format!("/api/v1/servers/{id}/stats/players"), admin.clone()).await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = json_body(res).await;
    assert_eq!(body["range"], "30d");
    assert_eq!(body["top"][0]["name"], "Alex");
    assert_eq!(body["top"][0]["seconds"], 90);
    assert_eq!(body["top"][0]["sessions"], 1);
    assert!(body["heatmap"].as_array().expect("heatmap").is_empty());

    // Heatmap from compacted rows, and an absurd offset is clamped.
    store::compact(&env.db, db::now() + 600)
        .await
        .expect("compact");
    let res = get(
        format!("/api/v1/servers/{id}/stats/players?range=7d&tz_offset=99999"),
        admin.clone(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = json_body(res).await;
    assert!(!body["heatmap"].as_array().expect("heatmap").is_empty());
    let cell = &body["heatmap"][0];
    assert!(cell["weekday"].as_u64().expect("weekday") < 7);
    assert!(cell["hour"].as_u64().expect("hour") < 24);
    let res = get(
        format!("/api/v1/servers/{id}/stats/players?tz_offset=abc"),
        admin.clone(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}

#[tokio::test]
async fn statistics_need_the_view_permission() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "private", 25592).await;
    let id = server["id"].as_str().expect("id").to_string();
    let viewer_id = create_user(&env.app, &admin, "viewer", "viewer").await;
    let viewer = login_cookie(&env.app, "viewer").await;
    let paths = [
        format!("/api/v1/servers/{id}/stats"),
        format!("/api/v1/servers/{id}/stats/players"),
    ];

    for path in &paths {
        // Not logged in.
        let res = Req::get(path).send(&env.app).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{path}");
        // Logged in without access: the server is not even revealed.
        let res = Req::get(path).cookie(&viewer).send(&env.app).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path}");
        assert_eq!(error_code(res).await, "server_not_found");
    }

    grant(&env, viewer_id, &id, &[Permission::View]).await;
    for path in &paths {
        let res = Req::get(path).cookie(&viewer).send(&env.app).await;
        assert_eq!(res.status(), StatusCode::OK, "{path}");
    }

    // An unknown server is not found either, even for an admin.
    let unknown = uuid::Uuid::from_u128(99);
    let res = Req::get(format!("/api/v1/servers/{unknown}/stats"))
        .cookie(&admin)
        .send(&env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let _ = std::fs::remove_dir_all(&env.paths.data_dir);
}
