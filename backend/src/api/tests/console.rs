//! Integration tests for the console WebSocket, against a fake Docker daemon.
//! The app is served on a real local socket so a WebSocket client can connect.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    client_async,
    tungstenite::{client::IntoClientRequest, Error as WsError, Message},
    WebSocketStream,
};

use super::servers::{container_id, create_server, grant};
use super::*;
use crate::{
    auth::permissions::Permission,
    docker::{ContainerState, Health},
};

type Ws = WebSocketStream<TcpStream>;

async fn serve(env: &TestEnv) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = env
        .app
        .clone()
        .into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve");
    });
    addr
}

/// Connects to the console. `origin` of `Some("")` sends the panel's own.
async fn connect(
    addr: SocketAddr,
    server: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
) -> Result<Ws, WsError> {
    let mut req = format!("ws://{addr}/api/v1/ws/servers/{server}/console")
        .into_client_request()
        .expect("request");
    if let Some(cookie) = cookie {
        req.headers_mut()
            .insert(header::COOKIE, cookie.parse().expect("cookie"));
    }
    if let Some(origin) = origin {
        let origin = if origin.is_empty() {
            format!("http://{addr}")
        } else {
            origin.to_string()
        };
        req.headers_mut()
            .insert(header::ORIGIN, origin.parse().expect("origin"));
    }
    let tcp = TcpStream::connect(addr).await.expect("tcp");
    client_async(req, tcp).await.map(|(ws, _)| ws)
}

fn status_of(err: WsError) -> StatusCode {
    match err {
        WsError::Http(res) => res.status(),
        other => panic!("expected an HTTP rejection, got {other:?}"),
    }
}

async fn next_json(ws: &mut Ws) -> Value {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("timed out waiting for a message")
            .expect("socket closed")
            .expect("ws error");
        if let Message::Text(text) = msg {
            return serde_json::from_str(text.as_str()).expect("json");
        }
    }
}

async fn send_command(ws: &mut Ws, command: &str) {
    let msg = json!({ "type": "command", "command": command }).to_string();
    ws.send(Message::Text(msg.into())).await.expect("send");
}

/// A server whose container is running, plus users with different rights.
struct Setup {
    env: TestEnv,
    addr: SocketAddr,
    id: String,
    container: String,
    admin: String,
}

async fn setup() -> Setup {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Survival", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    let container = container_id(&env, &id).await;
    env.docker
        .set_container_state(&container, ContainerState::Running, Health::Healthy);
    let addr = serve(&env).await;
    Setup {
        env,
        addr,
        id,
        container,
        admin,
    }
}

#[tokio::test]
async fn upgrade_requires_session_and_matching_origin() {
    let s = setup().await;
    // No session.
    let err = connect(s.addr, &s.id, None, Some(""))
        .await
        .expect_err("rejected");
    assert_eq!(status_of(err), StatusCode::UNAUTHORIZED);
    // Cross-site and missing Origin are refused even with a valid session.
    for origin in [
        Some("http://evil.example"),
        Some("http://127.0.0.1:1"),
        None,
    ] {
        let err = connect(s.addr, &s.id, Some(&s.admin), origin)
            .await
            .expect_err("rejected");
        assert_eq!(status_of(err), StatusCode::FORBIDDEN, "{origin:?}");
    }
    // The panel's own origin works.
    let mut ws = connect(s.addr, &s.id, Some(&s.admin), Some(""))
        .await
        .expect("connect");
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "ready", "can_send": true})
    );
}

#[tokio::test]
async fn configured_public_origin_is_enforced() {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Survival", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    // Rebuild the app with a public URL that differs from the Host header.
    let state = crate::state::AppState::new(
        env.db.clone(),
        Some(&crate::config::PublicUrl {
            origin: "https://panel.example".to_string(),
            https: true,
        }),
        SecretBox::random(),
        env.docker.clone(),
        env.paths.clone(),
        env.manifest.clone(),
        std::sync::Arc::new(super::FakeProfiles),
        super::TEST_MAX_UPLOAD,
        Default::default(),
        env.modrinth.clone(),
        env.releases.clone(),
    )
    .expect("state");
    let store = HashedStore::new(env.db.clone()).expect("store");
    let env = TestEnv {
        app: crate::app(state, store),
        ..env
    };
    let addr = serve(&env).await;
    let err = connect(addr, &id, Some(&admin), Some(""))
        .await
        .expect_err("rejected");
    assert_eq!(status_of(err), StatusCode::FORBIDDEN);
    assert!(
        connect(addr, &id, Some(&admin), Some("https://panel.example"))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn visibility_follows_permissions() {
    let s = setup().await;
    create_user(&s.env.app, &s.admin, "viewer", "viewer").await;
    let viewer = login_cookie(&s.env.app, "viewer").await;
    // No grant: the server does not exist for them.
    let err = connect(s.addr, &s.id, Some(&viewer), Some(""))
        .await
        .expect_err("rejected");
    assert_eq!(status_of(err), StatusCode::NOT_FOUND);
    // Unknown server.
    let err = connect(
        s.addr,
        "00000000-0000-0000-0000-000000000000",
        Some(&s.admin),
        Some(""),
    )
    .await
    .expect_err("rejected");
    assert_eq!(status_of(err), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn viewer_reads_logs_but_cannot_send_commands() {
    let s = setup().await;
    let viewer_id = create_user(&s.env.app, &s.admin, "viewer", "viewer").await;
    let viewer = login_cookie(&s.env.app, "viewer").await;
    // Even a granted `console` bit does not lift the viewer role's cap.
    grant(
        &s.env,
        viewer_id,
        &s.id,
        &[Permission::View, Permission::Console],
    )
    .await;
    s.env
        .docker
        .append_log(&s.container, "[Server] Done (3.2s)!");

    let mut ws = connect(s.addr, &s.id, Some(&viewer), Some(""))
        .await
        .expect("connect");
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "ready", "can_send": false})
    );
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "log", "lines": ["[Server] Done (3.2s)!"]})
    );
    send_command(&mut ws, "stop").await;
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "error", "code": "forbidden"})
    );
    // Nothing was audited.
    let audit = audit_actions(&s.env.app, &s.admin).await;
    assert!(!audit
        .iter()
        .any(|e| e["action"] == "server.console_command"));
}

#[tokio::test]
async fn moderator_with_console_grant_can_send() {
    let s = setup().await;
    let mod_id = create_user(&s.env.app, &s.admin, "mod", "moderator").await;
    let moderator = login_cookie(&s.env.app, "mod").await;
    grant(&s.env, mod_id, &s.id, &[Permission::View]).await;
    let mut ws = connect(s.addr, &s.id, Some(&moderator), Some(""))
        .await
        .expect("connect");
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "ready", "can_send": false})
    );

    // Granting `console` takes effect on the open connection.
    grant_replace(
        &s.env,
        mod_id,
        &s.id,
        &[Permission::View, Permission::Console],
    )
    .await;
    send_command(&mut ws, "list").await;
    // The fake container has no network address, so RCON cannot connect;
    // what matters is that the command was accepted and audited.
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "error", "code": "rcon_unavailable"})
    );
    let audit = audit_actions(&s.env.app, &s.admin).await;
    let entry = audit
        .iter()
        .find(|e| e["action"] == "server.console_command")
        .expect("audit entry");
    assert_eq!(entry["actor_username"], "mod");
    assert_eq!(entry["details"], "list");
    assert_eq!(entry["target_id"], s.id.as_str());
}

async fn grant_replace(env: &TestEnv, user_id: i64, server_id: &str, perms: &[Permission]) {
    let bits: i64 = perms.iter().map(|p| *p as i64).sum();
    sqlx::query(
        "UPDATE server_permissions SET permissions = ?3 WHERE user_id = ?1 AND server_id = ?2",
    )
    .bind(user_id)
    .bind(server_id)
    .bind(bits)
    .execute(&env.db)
    .await
    .expect("update grant");
}

#[tokio::test]
async fn streams_history_then_live_lines_and_ends_on_stop() {
    let s = setup().await;
    for i in 0..5 {
        s.env.docker.append_log(&s.container, &format!("line {i}"));
    }
    let mut ws = connect(s.addr, &s.id, Some(&s.admin), Some(""))
        .await
        .expect("connect");
    assert_eq!(next_json(&mut ws).await["type"], "ready");
    for i in 0..5 {
        assert_eq!(
            next_json(&mut ws).await,
            json!({"type": "log", "lines": [format!("line {i}")]})
        );
    }
    s.env.docker.append_log(&s.container, "live line");
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "log", "lines": ["live line"]})
    );
    // The container stops: the log stream ends and the socket closes.
    s.env
        .docker
        .set_container_state(&s.container, ContainerState::Exited, Health::None);
    s.env.docker.close_logs(&s.container);
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "end", "reason": "stopped"})
    );
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(msg) = ws.next().await {
            if matches!(msg, Ok(Message::Close(_)) | Err(_)) {
                return;
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "socket was not closed");
}

#[tokio::test]
async fn opening_the_console_does_not_touch_a_sleeping_server() {
    let s = setup().await;
    // Sleeping: the autopause marker exists in the data dir.
    let dir = s.env.paths.server_dir(s.id.parse().expect("uuid"));
    tokio::fs::create_dir_all(&dir).await.expect("dir");
    tokio::fs::write(dir.join(crate::docker::SLEEP_MARKER), b"")
        .await
        .expect("marker");
    s.env
        .docker
        .append_log(&s.container, "last line before sleep");
    let mut ws = connect(s.addr, &s.id, Some(&s.admin), Some(""))
        .await
        .expect("connect");
    assert_eq!(next_json(&mut ws).await["type"], "ready");
    assert_eq!(next_json(&mut ws).await["type"], "log");
    // Only reading logs; no stop/start/exec, and the marker is untouched.
    let calls = s.env.docker.calls();
    assert!(
        calls
            .iter()
            .all(|c| c.starts_with("logs ") || c.starts_with("create ")),
        "{calls:?}"
    );
    assert!(dir.join(crate::docker::SLEEP_MARKER).exists());
}

#[tokio::test]
async fn validates_and_rate_limits_commands() {
    let s = setup().await;
    let mut ws = connect(s.addr, &s.id, Some(&s.admin), Some(""))
        .await
        .expect("connect");
    assert_eq!(next_json(&mut ws).await["type"], "ready");

    for bad in ["", "   ", "say hi\nop me", &"a".repeat(2000)] {
        send_command(&mut ws, bad).await;
        assert_eq!(
            next_json(&mut ws).await,
            json!({"type": "error", "code": "invalid_command"}),
            "{bad:?}"
        );
    }
    ws.send(Message::Text("not json".into()))
        .await
        .expect("send");
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "error", "code": "invalid_message"})
    );
    // Invalid commands are neither audited nor rate limited.
    assert!(!audit_actions(&s.env.app, &s.admin)
        .await
        .iter()
        .any(|e| e["action"] == "server.console_command"));

    // A stopped server cannot take commands.
    s.env
        .docker
        .set_container_state(&s.container, ContainerState::Exited, Health::None);
    send_command(&mut ws, "list").await;
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "error", "code": "not_running"})
    );
    s.env
        .docker
        .set_container_state(&s.container, ContainerState::Running, Health::Healthy);

    // Burst of five, then limited.
    let mut codes = Vec::new();
    for _ in 0..8 {
        send_command(&mut ws, "list").await;
        let msg = next_json(&mut ws).await;
        codes.push(msg["code"].as_str().expect("code").to_string());
    }
    assert!(codes.iter().any(|c| c == "rate_limited"), "{codes:?}");
    assert_eq!(codes[0], "rcon_unavailable");
}

#[tokio::test]
async fn oversized_frames_close_the_connection() {
    let s = setup().await;
    let mut ws = connect(s.addr, &s.id, Some(&s.admin), Some(""))
        .await
        .expect("connect");
    assert_eq!(next_json(&mut ws).await["type"], "ready");
    let huge = "x".repeat(64 * 1024);
    let _ = ws.send(Message::Text(huge.into())).await;
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(msg) = ws.next().await {
            if !matches!(msg, Ok(Message::Text(_))) {
                return;
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "connection stayed open");
}
