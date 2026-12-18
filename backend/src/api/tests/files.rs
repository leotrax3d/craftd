//! Integration tests for the file manager endpoints: traversal attempts,
//! symlinks, uploads, archives, audit and permissions.

use std::{io::Write, os::unix::fs::symlink, path::PathBuf};

use super::servers::{create_server, grant};
use super::*;
use crate::auth::permissions::Permission;

struct Setup {
    env: TestEnv,
    admin: String,
    id: String,
    base: String,
    dir: PathBuf,
    outside: PathBuf,
}

async fn setup() -> Setup {
    let env = test_env().await;
    let admin = setup_admin(&env.app).await;
    let server = create_server(&env, &admin, "Survival", 25570).await;
    let id = server["id"].as_str().expect("id").to_string();
    let dir = env.paths.server_dir(id.parse().expect("uuid"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    // A sibling of the servers folder, reachable with `../../outside`.
    let outside = env.paths.data_dir.join("outside");
    std::fs::create_dir_all(&outside).expect("mkdir");
    std::fs::write(outside.join("secret.txt"), "top secret").expect("write");
    Setup {
        base: format!("/api/v1/servers/{id}/files"),
        env,
        admin,
        id,
        dir,
        outside,
    }
}

impl Setup {
    async fn get(&self, path: &str) -> Response {
        Req::get(format!("{}{path}", self.base))
            .cookie(&self.admin)
            .send(&self.env.app)
            .await
    }

    async fn post(&self, path: &str, body: Value) -> Response {
        Req::post(format!("{}{path}", self.base), Some(body))
            .cookie(&self.admin)
            .send(&self.env.app)
            .await
    }

    fn outside_untouched(&self) {
        let names: Vec<_> = std::fs::read_dir(&self.outside)
            .expect("read")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["secret.txt"]);
        assert_eq!(
            std::fs::read_to_string(self.outside.join("secret.txt")).expect("read"),
            "top secret"
        );
    }
}

/// A raw request (for multipart bodies).
async fn send_raw(app: &Router, uri: &str, cookie: &str, ctype: &str, body: Vec<u8>) -> Response {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, ctype)
        .extension(ConnectInfo(SocketAddr::from(([10, 0, 0, 1], 40000))))
        .body(Body::from(body))
        .expect("request");
    app.clone().oneshot(req).await.expect("response")
}

const BOUNDARY: &str = "craftdtestboundary";

fn multipart(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, data) in files {
        write!(
            body,
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .expect("write");
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    write!(body, "--{BOUNDARY}--\r\n").expect("write");
    body
}

async fn upload(s: &Setup, query: &str, files: &[(&str, &[u8])]) -> Response {
    send_raw(
        &s.env.app,
        &format!("{}/upload{query}", s.base),
        &s.admin,
        &format!("multipart/form-data; boundary={BOUNDARY}"),
        multipart(files),
    )
    .await
}

async fn body_text(res: Response) -> String {
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .expect("body");
    String::from_utf8_lossy(&bytes).to_string()
}

fn zip_with(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    for (name, data) in entries {
        w.start_file(*name, opts).expect("start");
        w.write_all(data).expect("write");
    }
    w.finish().expect("finish").into_inner()
}

#[tokio::test]
async fn traversal_attempts_in_query_are_rejected() {
    let s = setup().await;
    std::fs::write(s.dir.join("ok.txt"), "fine").expect("write");
    // Rejected outright (after the single percent-decoding by axum).
    let rejected = [
        "..",
        "../../outside/secret.txt",
        "..%2F..%2Foutside%2Fsecret.txt",
        "..%2f..%2foutside%2fsecret.txt",
        "%2e%2e%2f%2e%2e%2foutside%2fsecret.txt",
        "%2E%2E/%2E%2E/outside/secret.txt",
        "ok.txt/..",
        "./ok.txt",
        "/etc/passwd",
        "%2Fetc%2Fpasswd",
        "..%5C..%5Coutside%5Csecret.txt",
        "ok.txt%00",
        "ok.txt%00/../..",
        "a//b",
    ];
    for endpoint in ["", "/content", "/download"] {
        for path in rejected {
            let res = s.get(&format!("{endpoint}?path={path}")).await;
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{endpoint} {path}");
            let text = body_text(res).await;
            assert!(!text.contains("top secret"), "{endpoint} {path}");
        }
    }
    // Double-encoded: decoded once to a literal name with `%` in it, which
    // does not exist. Never decoded a second time.
    for path in [
        "%252e%252e%252f%252e%252e%252foutside%252fsecret.txt",
        "..%252f..%252foutside%252fsecret.txt",
        "%25252e%25252e",
    ] {
        for endpoint in ["", "/content", "/download"] {
            let res = s.get(&format!("{endpoint}?path={path}")).await;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{endpoint} {path}");
            assert!(!body_text(res).await.contains("top secret"));
        }
    }
    // A literal file with such a name is just a file.
    std::fs::write(s.dir.join("%2e%2e"), "literal").expect("write");
    let res = s.get("/content?path=%252e%252e").await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["content"], "literal");
}

#[tokio::test]
async fn traversal_attempts_in_bodies_are_rejected() {
    let s = setup().await;
    std::fs::write(s.dir.join("server.properties"), "motd=x\n").expect("write");
    std::fs::write(s.dir.join("pack.zip"), zip_with(&[("a.txt", b"a")])).expect("write");
    let app = &s.env.app;
    for bad in [
        "../../outside/pwned.txt",
        "/tmp/pwned.txt",
        "..\\..\\outside\\pwned.txt",
        "a\u{0}b",
        "sub/../../x",
    ] {
        let res = Req::put(
            format!("{}/content", s.base),
            Some(json!({ "path": bad, "content": "pwned" })),
        )
        .cookie(&s.admin)
        .send(app)
        .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "write {bad:?}");
        let res = s
            .post("/rename", json!({ "from": "server.properties", "to": bad }))
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "rename {bad:?}");
        let res = s.post("/rename", json!({ "from": bad, "to": "x" })).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "rename from {bad:?}");
        let res = s.post("/mkdir", json!({ "path": bad })).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "mkdir {bad:?}");
        let res = s.post("/unzip", json!({ "path": bad })).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "unzip {bad:?}");
        let res = s
            .post("/unzip", json!({ "path": "pack.zip", "destination": bad }))
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "unzip dest {bad:?}");
    }
    for bad in ["..%2F..%2Foutside", "%2Ftmp", "..", "server.properties%00"] {
        let res = Req::delete(format!("{}?path={bad}", s.base))
            .cookie(&s.admin)
            .send(app)
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "delete {bad}");
    }
    // Uploads: bad target folder or bad file name.
    let res = upload(&s, "?path=..%2F..%2Foutside", &[("x.txt", b"pwned")]).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    for name in ["../../outside/pwned.txt", "..", "a\\b", "/tmp/pwned"] {
        let res = upload(&s, "", &[(name, b"pwned")]).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "upload {name}");
    }
    // Deleting or renaming the server folder itself.
    let res = Req::delete(format!("{}?path=", s.base))
        .cookie(&s.admin)
        .send(app)
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(s.dir.join("server.properties").exists());
    assert!(!std::path::Path::new("/tmp/pwned.txt").exists());
    s.outside_untouched();
}

#[tokio::test]
async fn symlinks_are_listed_but_never_followed() {
    let s = setup().await;
    symlink(s.outside.join("secret.txt"), s.dir.join("link.txt")).expect("symlink");
    symlink(&s.outside, s.dir.join("linkdir")).expect("symlink");
    std::fs::create_dir(s.dir.join("world")).expect("mkdir");
    symlink(&s.outside, s.dir.join("world/escape")).expect("symlink");

    let res = s.get("").await;
    assert_eq!(res.status(), StatusCode::OK);
    let listing = json_body(res).await;
    let kinds: Vec<(String, String)> = listing["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|e| {
            (
                e["name"].as_str().expect("name").to_string(),
                e["kind"].as_str().expect("kind").to_string(),
            )
        })
        .collect();
    assert!(
        kinds.contains(&("link.txt".into(), "symlink".into())),
        "{kinds:?}"
    );
    assert!(
        kinds.contains(&("linkdir".into(), "symlink".into())),
        "{kinds:?}"
    );

    for path in [
        "/content?path=link.txt",
        "/download?path=link.txt",
        "?path=linkdir",
        "/content?path=linkdir/secret.txt",
        "/download?path=linkdir/secret.txt",
        "?path=world/escape",
        "/content?path=world/escape/secret.txt",
    ] {
        let res = s.get(path).await;
        assert_eq!(res.status(), StatusCode::CONFLICT, "{path}");
        let text = body_text(res).await;
        assert!(text.contains("symlink_refused"), "{path}: {text}");
        assert!(!text.contains("top secret"));
    }
    let res = Req::put(
        format!("{}/content", s.base),
        Some(json!({ "path": "linkdir/pwned.txt", "content": "x" })),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let res = Req::put(
        format!("{}/content", s.base),
        Some(json!({ "path": "link.txt", "content": "x" })),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let res = upload(&s, "?path=world%2Fescape", &[("pwned.jar", b"x")]).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let res = s.post("/mkdir", json!({ "path": "linkdir/new" })).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // Deleting a folder that contains a link removes the link only.
    let res = Req::delete(format!("{}?path=world", s.base))
        .cookie(&s.admin)
        .send(&s.env.app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(!s.dir.join("world").exists());
    s.outside_untouched();
}

#[tokio::test]
async fn file_operations_round_trip_and_are_audited() {
    let s = setup().await;
    let app = &s.env.app;
    let res = s.post("/mkdir", json!({ "path": "plugins" })).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let res = s.post("/mkdir", json!({ "path": "plugins" })).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);

    let res = Req::put(
        format!("{}/content", s.base),
        Some(json!({ "path": "plugins/config.yml", "content": "key: värde\n" })),
    )
    .cookie(&s.admin)
    .send(app)
    .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = s.get("/content?path=plugins%2Fconfig.yml").await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["content"], "key: värde\n");

    let res = s.get("?path=plugins").await;
    let listing = json_body(res).await;
    assert_eq!(listing["path"], "plugins");
    assert_eq!(listing["entries"][0]["name"], "config.yml");
    assert_eq!(listing["entries"][0]["kind"], "file");
    assert_eq!(listing["max_upload_bytes"], TEST_MAX_UPLOAD);

    let res = s
        .post(
            "/rename",
            json!({ "from": "plugins/config.yml", "to": "plugins/renamed.yml" }),
        )
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    let res = s.get("/download?path=plugins/renamed.yml").await;
    assert_eq!(res.status(), StatusCode::OK);
    let h = res.headers();
    assert_eq!(h[header::CONTENT_TYPE], "application/octet-stream");
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(h[header::CONTENT_DISPOSITION]
        .to_str()
        .expect("ascii")
        .starts_with("attachment;"));
    assert_eq!(body_text(res).await, "key: värde\n");

    // Upload, refuse to overwrite unless asked.
    let res = upload(&s, "?path=plugins", &[("mod.jar", b"jarbytes")]).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["uploaded"], json!(["plugins/mod.jar"]));
    let res = upload(&s, "?path=plugins", &[("mod.jar", b"other")]).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let res = upload(&s, "?path=plugins&overwrite=true", &[("mod.jar", b"newer")]).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        std::fs::read(s.dir.join("plugins/mod.jar")).expect("read"),
        b"newer"
    );

    // Unzip next to the archive.
    let zip = zip_with(&[("pack/a.txt", b"a"), ("pack/b/c.txt", b"c")]);
    let res = upload(&s, "", &[("pack.zip", &zip)]).await;
    assert_eq!(res.status(), StatusCode::OK);
    let res = s.post("/unzip", json!({ "path": "pack.zip" })).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_body(res).await["files"], 2);
    assert_eq!(
        std::fs::read_to_string(s.dir.join("pack/b/c.txt")).expect("read"),
        "c"
    );

    let res = Req::delete(format!("{}?path=plugins", s.base))
        .cookie(&s.admin)
        .send(app)
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(!s.dir.join("plugins").exists());

    let actions: Vec<String> = audit_actions(app, &s.admin)
        .await
        .iter()
        .filter(|e| e["target_id"] == s.id.as_str())
        .map(|e| e["action"].as_str().expect("action").to_string())
        .collect();
    for action in [
        "server.file_mkdir",
        "server.file_write",
        "server.file_rename",
        "server.file_upload",
        "server.file_unzip",
        "server.file_delete",
    ] {
        assert!(actions.iter().any(|a| a == action), "{action}: {actions:?}");
    }
    // Reads and downloads are not audited; file contents never are.
    let entries = audit_actions(app, &s.admin).await;
    assert!(!serde_json::to_string(&entries)
        .expect("json")
        .contains("värde"));
}

#[tokio::test]
async fn editor_limits() {
    let s = setup().await;
    std::fs::write(s.dir.join("world.dat"), [0x1f, 0x8b, 0x00, 0xff]).expect("write");
    let res = s.get("/content?path=world.dat").await;
    assert_eq!(res.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(error_code(res).await, "file_not_text");

    let big = "a".repeat(crate::files::MAX_EDIT_BYTES as usize + 1);
    let res = Req::put(
        format!("{}/content", s.base),
        Some(json!({ "path": "big.txt", "content": big })),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert!(!s.dir.join("big.txt").exists());

    // New files need a valid name; existing odd names stay editable.
    let res = Req::put(
        format!("{}/content", s.base),
        Some(json!({ "path": "bad:name.txt", "content": "x" })),
    )
    .cookie(&s.admin)
    .send(&s.env.app)
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn upload_over_limit_is_refused_and_leaves_nothing() {
    let s = setup().await;
    let data = vec![b'x'; TEST_MAX_UPLOAD as usize + 1];
    let res = upload(&s, "", &[("huge.jar", &data)]).await;
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(error_code(res).await, "file_too_large");
    // Way over the limit: the body limit stops it as well.
    let data = vec![b'x'; TEST_MAX_UPLOAD as usize * 40];
    let res = upload(&s, "", &[("huge.jar", &data)]).await;
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let left: Vec<_> = std::fs::read_dir(&s.dir)
        .expect("read")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // Exactly at the limit is fine.
    let data = vec![b'x'; TEST_MAX_UPLOAD as usize];
    let res = upload(&s, "", &[("ok.jar", &data)]).await;
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn malicious_archives_are_refused_over_http() {
    let s = setup().await;
    let slip = zip_with(&[("ok.txt", b"ok"), ("../../outside/pwned.txt", b"x")]);
    std::fs::write(s.dir.join("slip.zip"), slip).expect("write");
    let res = s.post("/unzip", json!({ "path": "slip.zip" })).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error_code(res).await, "archive_refused");
    assert!(!s.dir.join("ok.txt").exists());

    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    w.start_file("zeros.bin", opts).expect("start");
    w.write_all(&vec![0u8; 16 * 1024 * 1024]).expect("write");
    let bomb = w.finish().expect("finish").into_inner();
    assert!(bomb.len() < TEST_MAX_UPLOAD as usize);
    let res = upload(&s, "", &[("bomb.zip", &bomb)]).await;
    assert_eq!(res.status(), StatusCode::OK);
    let res = s.post("/unzip", json!({ "path": "bomb.zip" })).await;
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(error_code(res).await, "archive_too_large");
    assert!(!s.dir.join("zeros.bin").exists());
    s.outside_untouched();
}

#[tokio::test]
async fn files_permission_is_required() {
    let s = setup().await;
    let app = &s.env.app;
    std::fs::write(s.dir.join("server.properties"), "motd=x\n").expect("write");
    let uid = create_user(app, &s.admin, "mod", "moderator").await;
    grant(
        &s.env,
        uid,
        &s.id,
        &[Permission::View, Permission::Console, Permission::Settings],
    )
    .await;
    let cookie = login_cookie(app, "mod").await;
    // A viewer granted Files is still capped to View.
    let vid = create_user(app, &s.admin, "viewer", "viewer").await;
    grant(&s.env, vid, &s.id, &[Permission::Files]).await;
    let viewer = login_cookie(app, "viewer").await;

    let requests = || {
        let b = &s.base;
        vec![
            Req::get(b.clone()),
            Req::get(format!("{b}/content?path=server.properties")),
            Req::get(format!("{b}/download?path=server.properties")),
            Req::put(
                format!("{b}/content"),
                Some(json!({ "path": "server.properties", "content": "pwned" })),
            ),
            Req::post(
                format!("{b}/rename"),
                Some(json!({ "from": "server.properties", "to": "x" })),
            ),
            Req::post(format!("{b}/mkdir"), Some(json!({ "path": "x" }))),
            Req::post(format!("{b}/unzip"), Some(json!({ "path": "a.zip" }))),
            Req::delete(format!("{b}?path=server.properties")),
            // Even invalid paths: the permission check comes first.
            Req::get(format!("{b}/content?path=../../outside/secret.txt")),
        ]
    };
    for who in [&cookie, &viewer] {
        for req in requests() {
            let res = req.cookie(who).send(app).await;
            assert_eq!(res.status(), StatusCode::FORBIDDEN);
        }
        let res = send_raw(
            app,
            &format!("{}/upload", s.base),
            who,
            &format!("multipart/form-data; boundary={BOUNDARY}"),
            multipart(&[("x.jar", b"x")]),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }
    for req in requests() {
        assert_eq!(req.send(app).await.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(
        std::fs::read_to_string(s.dir.join("server.properties")).expect("read"),
        "motd=x\n"
    );
    assert!(!s.dir.join("x.jar").exists());

    // Servers without any grant are not even revealed.
    let other = format!("/api/v1/servers/{}/files", uuid::Uuid::from_u128(7));
    let res = Req::get(other).cookie(&cookie).send(app).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let mid = create_user(app, &s.admin, "filer", "moderator").await;
    grant(&s.env, mid, &s.id, &[Permission::Files]).await;
    let filer = login_cookie(app, "filer").await;
    let res = Req::get(s.base.clone()).cookie(&filer).send(app).await;
    assert_eq!(res.status(), StatusCode::OK);
}
