//! Downsampling, retention, sessions in the database, and the RCON probe.

use sqlx::SqlitePool;
use std::{net::SocketAddr, sync::Arc};

use tokio::io::{duplex, AsyncWriteExt, DuplexStream};
use uuid::Uuid;

use super::*;
use crate::{
    db::stats::{self as store, Res, Sample, UpState},
    rcon::{read_packet, Packet},
};

const HOUR: i64 = 3600;
/// An hour boundary, so the buckets of every resolution line up.
const BASE: i64 = 100 * HOUR;

async fn db_with_server() -> (SqlitePool, Uuid) {
    let db = db::connect_memory().await.expect("db");
    let id = Uuid::from_u128(7);
    sqlx::query(
        "INSERT INTO servers (id, name, server_type, version, port, memory_mb,
                              eula_accepted_at, rcon_password, created_at, updated_at)
         VALUES (?1, 'test', 'PAPER', '1.21.4', 25565, 1024, 0, 'pw', 0, 0)",
    )
    .bind(id.to_string())
    .execute(&db)
    .await
    .expect("server");
    (db, id)
}

fn sample(id: Uuid, ts: i64, players: f64) -> Sample {
    let mut s = Sample::new(id, ts, UpState::Run);
    s.players = Some(players);
    s
}

async fn rows(db: &SqlitePool, id: Uuid, res: Res, step: i64, to: i64) -> Vec<store::Bucket> {
    store::series(db, id, res, step, 0, to)
        .await
        .expect("series")
}

#[tokio::test]
async fn raw_samples_become_five_minute_and_hourly_rows() {
    let (db, id) = db_with_server().await;
    // 20 samples over ten minutes: players 0..20, TPS only in some.
    let samples: Vec<Sample> = (0..20)
        .map(|i| {
            let mut s = sample(id, BASE + i * 30, i as f64);
            s.cpu = Some(10.0 + i as f64);
            if i % 2 == 0 {
                s.tps = Some(if i == 4 { 12.0 } else { 20.0 });
            }
            s
        })
        .collect();
    store::insert_raw(&db, &samples).await.expect("insert");

    // Only buckets that have ended are built: at BASE + 650 the buckets
    // starting at BASE and BASE + 300 are complete.
    store::compact(&db, BASE + 650).await.expect("compact");
    let five = rows(&db, id, Res::Min5, 300, BASE + HOUR).await;
    assert_eq!(five.len(), 2);
    let first = &five[0];
    assert_eq!(first.ts, BASE);
    assert_eq!(first.players_avg, Some(4.5));
    assert_eq!(first.players_max, Some(9.0));
    assert_eq!(first.cpu_avg, Some(14.5));
    assert_eq!(first.cpu_max, Some(19.0));
    // Averages skip samples without a value; the minimum is the worst.
    assert_eq!(first.tps_min, Some(12.0));
    assert_eq!(first.tps_avg, Some((20.0 * 4.0 + 12.0) / 5.0));
    assert_eq!(first.n_run, 10);
    assert_eq!(five[1].players_avg, Some(14.5));

    // The hour has not ended yet.
    assert!(rows(&db, id, Res::Hour, HOUR, BASE + 2 * HOUR)
        .await
        .is_empty());
    store::compact(&db, BASE + HOUR + 10)
        .await
        .expect("compact");
    let hourly = rows(&db, id, Res::Hour, HOUR, BASE + 2 * HOUR).await;
    assert_eq!(hourly.len(), 1);
    assert_eq!(hourly[0].ts, BASE);
    assert_eq!(hourly[0].players_avg, Some((4.5 + 14.5) / 2.0));
    assert_eq!(hourly[0].players_max, Some(19.0));
    assert_eq!(hourly[0].n_run, 20);

    // Running it again changes nothing.
    store::compact(&db, BASE + HOUR + 20)
        .await
        .expect("compact");
    assert_eq!(rows(&db, id, Res::Min5, 300, BASE + HOUR).await.len(), 2);
    assert_eq!(
        rows(&db, id, Res::Hour, HOUR, BASE + 2 * HOUR).await,
        hourly
    );
}

#[tokio::test]
async fn a_late_sample_reaches_the_latest_bucket() {
    let (db, id) = db_with_server().await;
    store::insert_raw(&db, &[sample(id, BASE, 2.0), sample(id, BASE + 300, 2.0)])
        .await
        .expect("insert");
    store::compact(&db, BASE + 601).await.expect("compact");
    // Stored just after the compaction that closed its bucket.
    store::insert_raw(&db, &[sample(id, BASE + 590, 8.0)])
        .await
        .expect("late");
    store::compact(&db, BASE + 650).await.expect("compact");
    let five = rows(&db, id, Res::Min5, 300, BASE + HOUR).await;
    assert_eq!(five[1].players_avg, Some(5.0));
    assert_eq!(five[1].players_max, Some(8.0));
}

#[tokio::test]
async fn states_are_counted_per_bucket() {
    let (db, id) = db_with_server().await;
    let state = |i: i64, s| Sample::new(id, BASE + i * 30, s);
    store::insert_raw(
        &db,
        &[
            state(0, UpState::Run),
            state(1, UpState::Sleep),
            state(2, UpState::Sleep),
            state(3, UpState::Stop),
            state(4, UpState::Crash),
        ],
    )
    .await
    .expect("insert");
    store::compact(&db, BASE + 400).await.expect("compact");
    let b = &rows(&db, id, Res::Min5, 300, BASE + 300).await[0];
    assert_eq!((b.n_run, b.n_sleep, b.n_stop, b.n_crash), (1, 2, 1, 1));
    assert_eq!(b.players_avg, None);
}

#[tokio::test]
async fn coarser_queries_regroup_rows() {
    let (db, id) = db_with_server().await;
    let samples: Vec<Sample> = (0..4)
        .map(|i| sample(id, BASE + i * 30, i as f64))
        .collect();
    store::insert_raw(&db, &samples).await.expect("insert");
    let two = store::series(&db, id, Res::Raw, 60, 0, BASE + 300)
        .await
        .expect("series");
    assert_eq!(two.len(), 2);
    assert_eq!(
        (two[0].players_avg, two[0].players_max),
        (Some(0.5), Some(1.0))
    );
    assert_eq!(
        (two[1].players_avg, two[1].players_max),
        (Some(2.5), Some(3.0))
    );
}

#[tokio::test]
async fn expired_rows_are_deleted() {
    let (db, id) = db_with_server().await;
    let now = 1_000 * 86_400;
    let put = |res: i64, ts: i64| {
        sqlx::query("INSERT INTO server_stats (server_id, res, ts) VALUES (?1, ?2, ?3)")
            .bind(id.to_string())
            .bind(res)
            .bind(ts)
    };
    for (res, keep) in [
        (0, store::RAW_KEEP_SECS),
        (1, store::M5_KEEP_SECS),
        (2, store::H1_KEEP_SECS),
    ] {
        put(res, now - keep - 1).execute(&db).await.expect("old");
        put(res, now - keep).execute(&db).await.expect("edge");
        put(res, now - 10).execute(&db).await.expect("new");
    }
    for (joined, left) in [
        (now - 400 * 86_400, Some(now - 399 * 86_400)),
        (now - 100, Some(now - 50)),
        (now - 400 * 86_400, None),
    ] {
        sqlx::query(
            "INSERT INTO player_sessions (server_id, name, joined_at, left_at) VALUES (?1, 'Alex', ?2, ?3)",
        )
        .bind(id.to_string())
        .bind(joined)
        .bind(left)
        .execute(&db)
        .await
        .expect("session");
    }

    // Three old stats rows and one old session.
    assert_eq!(store::delete_expired(&db, now).await.expect("delete"), 4);
    for res in [Res::Raw, Res::Min5, Res::Hour] {
        assert_eq!(rows(&db, id, res, 1, now + 1).await.len(), 2, "{res:?}");
    }
    let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM player_sessions")
        .fetch_one(&db)
        .await
        .expect("count");
    assert_eq!(sessions, 2);
}

#[tokio::test]
async fn deleting_a_server_deletes_its_statistics() {
    let (db, id) = db_with_server().await;
    store::insert_raw(&db, &[sample(id, BASE, 1.0)])
        .await
        .expect("insert");
    store::apply_sessions(&db, id, BASE, &["Alex".to_string()], &[])
        .await
        .expect("session");
    sqlx::query("DELETE FROM servers WHERE id = ?1")
        .bind(id.to_string())
        .execute(&db)
        .await
        .expect("delete");
    assert!(rows(&db, id, Res::Raw, 1, BASE + 1).await.is_empty());
    assert!(store::open_sessions(&db, id)
        .await
        .expect("open")
        .is_empty());
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

#[tokio::test]
async fn sessions_follow_the_online_list() {
    let (db, id) = db_with_server().await;
    let mut online: Vec<&str> = Vec::new();
    // (time, online players): Alex 0..120, Zoe 60..240 and again 300..330.
    let rounds: [(i64, &[&str]); 7] = [
        (0, &["Alex"]),
        (60, &["Alex", "Zoe"]),
        (120, &["Zoe"]),
        (180, &["Zoe"]),
        (240, &[]),
        (300, &["Zoe"]),
        (330, &[]),
    ];
    for (t, now) in rounds {
        let open = store::open_sessions(&db, id).await.expect("open");
        let d = sessions::diff(&open, &names(now));
        store::apply_sessions(&db, id, BASE + t, &d.joined, &d.left)
            .await
            .expect("apply");
        online = now.to_vec();
    }
    assert!(online.is_empty());
    assert!(store::open_sessions(&db, id)
        .await
        .expect("open")
        .is_empty());

    let top = store::top_players(&db, id, 0, BASE + 1000, 10)
        .await
        .expect("top");
    let zoe = &top[0];
    assert_eq!(
        (zoe.name.as_str(), zoe.seconds, zoe.sessions),
        ("Zoe", 180 + 30, 2)
    );
    assert_eq!(zoe.last_seen, BASE + 330);
    let alex = &top[1];
    assert_eq!(
        (alex.name.as_str(), alex.seconds, alex.sessions),
        ("Alex", 120, 1)
    );

    // Only the part inside the window counts; the limit applies.
    let top = store::top_players(&db, id, BASE + 90, BASE + 1000, 1)
        .await
        .expect("top");
    assert_eq!(top.len(), 1);
    assert_eq!((top[0].name.as_str(), top[0].seconds), ("Zoe", 150 + 30));
}

#[tokio::test]
async fn open_sessions_count_until_now_and_close_with_the_server() {
    let (db, id) = db_with_server().await;
    store::apply_sessions(&db, id, BASE, &names(&["Alex", "Zoe"]), &[])
        .await
        .expect("join");
    let top = store::top_players(&db, id, 0, BASE + 500, 10)
        .await
        .expect("top");
    assert_eq!(top[0].seconds, 500);
    assert_eq!(top[0].last_seen, BASE + 500);

    store::close_all(&db, id, BASE + 100).await.expect("close");
    assert!(store::open_sessions(&db, id)
        .await
        .expect("open")
        .is_empty());
    let top = store::top_players(&db, id, 0, BASE + 500, 10)
        .await
        .expect("top");
    assert_eq!(top[0].seconds, 100);
}

#[tokio::test]
async fn sessions_open_at_startup_end_at_the_last_sample() {
    let (db, id) = db_with_server().await;
    store::apply_sessions(&db, id, BASE, &names(&["Alex"]), &[])
        .await
        .expect("join");
    store::insert_raw(
        &db,
        &[sample(id, BASE + 60, 1.0), sample(id, BASE + 90, 1.0)],
    )
    .await
    .expect("insert");
    store::close_stale(&db).await.expect("stale");
    let top = store::top_players(&db, id, 0, BASE + 10_000, 10)
        .await
        .expect("top");
    assert_eq!(top[0].seconds, 90);

    // Without any sample the session is empty rather than endless.
    let other = Uuid::from_u128(8);
    sqlx::query(
        "INSERT INTO servers (id, name, server_type, version, port, memory_mb,
                              eula_accepted_at, rcon_password, created_at, updated_at)
         VALUES (?1, 'other', 'PAPER', '1.21.4', 25566, 1024, 0, 'pw', 0, 0)",
    )
    .bind(other.to_string())
    .execute(&db)
    .await
    .expect("server");
    store::apply_sessions(&db, other, BASE, &names(&["Bob"]), &[])
        .await
        .expect("join");
    store::close_stale(&db).await.expect("stale");
    let top = store::top_players(&db, other, 0, BASE + 10_000, 10)
        .await
        .expect("top");
    assert!(top.is_empty() || top[0].seconds == 0);
}

#[tokio::test]
async fn heatmap_groups_by_weekday_and_hour_in_the_given_zone() {
    let (db, id) = db_with_server().await;
    // 1970-01-05 was a Monday. Monday 10:00 UTC: 4 players, 12:00: 2.
    let monday = 4 * 86_400;
    for (hour, players) in [(10, 4.0), (12, 2.0)] {
        let mut s = sample(id, monday + hour * HOUR, players);
        s.players = Some(players);
        store::insert_raw(&db, &[s]).await.expect("insert");
    }
    store::compact(&db, monday + 86_400).await.expect("compact");

    let cells = store::heatmap(&db, id, 0, 0).await.expect("heatmap");
    let mut cells: Vec<(i64, i64, f64)> =
        cells.iter().map(|c| (c.weekday, c.hour, c.avg)).collect();
    cells.sort_by_key(|c| c.1);
    assert_eq!(cells, vec![(0, 10, 4.0), (0, 12, 2.0)]);

    // Two hours east of UTC, and 11 hours east: past midnight into Tuesday.
    let cells = store::heatmap(&db, id, 0, 120).await.expect("heatmap");
    assert!(cells.iter().any(|c| (c.weekday, c.hour) == (0, 12)));
    let cells = store::heatmap(&db, id, 0, 14 * 60).await.expect("heatmap");
    assert!(cells.iter().any(|c| (c.weekday, c.hour) == (1, 0)));
    // Sleeping servers have no player value (stopped ones) or zero.
    assert!(store::heatmap(&db, id, monday + 86_400, 0)
        .await
        .expect("heatmap")
        .is_empty());
}

// --- RCON probe against an in-memory server ----------------------------------

/// Answers `commands` (command to reply) after a successful login.
async fn serve_rcon(mut s: DuplexStream, commands: Vec<(&'static str, &'static str)>) {
    let login = read_packet(&mut s).await.expect("login");
    let ok = Packet {
        id: login.id,
        kind: 2,
        body: Vec::new(),
    };
    s.write_all(&ok.encode().expect("encode"))
        .await
        .expect("write");
    while let Ok(command) = read_packet(&mut s).await {
        let Ok(sentinel) = read_packet(&mut s).await else {
            return;
        };
        let text = String::from_utf8_lossy(&command.body).into_owned();
        let reply = commands.iter().find(|(c, _)| *c == text).map_or(
            "Unknown or incomplete command, see below for error",
            |(_, r)| *r,
        );
        for (id, body) in [(command.id, reply), (sentinel.id, "")] {
            let packet = Packet {
                id,
                kind: 0,
                body: body.as_bytes().to_vec(),
            };
            s.write_all(&packet.encode().expect("encode"))
                .await
                .expect("write");
        }
    }
}

/// Opens in-memory servers that answer `commands`; counts connections.
struct ServeDial {
    commands: Vec<(&'static str, &'static str)>,
    connects: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl rcon::pool::Dial for ServeDial {
    async fn dial(&self, _: SocketAddr) -> std::io::Result<rcon::pool::BoxStream> {
        self.connects
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (client, server) = duplex(8192);
        tokio::spawn(serve_rcon(server, self.commands.clone()));
        Ok(Box::new(client))
    }
}

fn serve_dial(commands: Vec<(&'static str, &'static str)>) -> Arc<ServeDial> {
    Arc::new(ServeDial {
        commands,
        connects: 0.into(),
    })
}

const ADDR: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 25575);

async fn probe_on(
    pool: &rcon::RconPool,
    kind: ServerType,
    skip: &[&'static str],
) -> (Probe, Vec<&'static str>) {
    let target = Target {
        pool,
        id: Uuid::from_u128(1),
        addr: ADDR,
        password: "pw",
    };
    probe_client(&target, kind, skip).await
}

async fn probe_with(
    kind: ServerType,
    skip: &[&'static str],
    commands: Vec<(&'static str, &'static str)>,
) -> (Probe, Vec<&'static str>) {
    let pool = rcon::RconPool::with_dial(serve_dial(commands));
    probe_on(&pool, kind, skip).await
}

#[tokio::test]
async fn consecutive_samples_share_one_connection() {
    let dial = serve_dial(vec![LIST]);
    let pool = rcon::RconPool::with_dial(dial.clone());
    for _ in 0..3 {
        let (probe, _) = probe_on(&pool, ServerType::Vanilla, &["tick query"]).await;
        assert_eq!(probe.players, Some(2));
    }
    assert_eq!(dial.connects.load(std::sync::atomic::Ordering::SeqCst), 1);
    // The server stopped: the next sample opens a new connection.
    pool.close(Uuid::from_u128(1));
    probe_on(&pool, ServerType::Vanilla, &["tick query"]).await;
    assert_eq!(dial.connects.load(std::sync::atomic::Ordering::SeqCst), 2);
}

const LIST: (&str, &str) = (
    "list",
    "There are 2 of a max of 20 players online: Alex, Zoe",
);

#[tokio::test]
async fn paper_probe_reads_tps_and_mspt() {
    let (probe, unsupported) = probe_with(
        ServerType::Paper,
        &[],
        vec![
            LIST,
            ("tps", "TPS from last 5s, 1m, 5m, 15m: 19.5, 20.0, 20.0, 20.0"),
            (
                "mspt",
                "Server tick times (avg/min/max) from last 5s, 10s, 1m:\n◴ 3.3/2.1/12.3, 3.1/2.0/12.3, 2.9/2.0/14.0",
            ),
        ],
    )
    .await;
    assert!(unsupported.is_empty());
    assert_eq!(
        probe,
        Probe {
            players: Some(2),
            names: Some(names(&["Alex", "Zoe"])),
            tps: Some(19.5),
            mspt: Some(3.3),
        }
    );
}

const QUERY: &str = "The game is running normally\nTarget tick rate: 20.0 per second.\nAverage time per tick: 25.0ms (Target: 50.0ms)";

#[tokio::test]
async fn vanilla_probe_uses_tick_query() {
    let (probe, unsupported) =
        probe_with(ServerType::Fabric, &[], vec![LIST, ("tick query", QUERY)]).await;
    assert!(unsupported.is_empty());
    assert_eq!(probe.tps, Some(20.0));
    assert_eq!(probe.mspt, Some(25.0));

    // Paper without `tps` (not Paper-based after all) falls back to it too,
    // and remembers that `tps` and `mspt` are unknown.
    let (probe, unsupported) =
        probe_with(ServerType::Paper, &[], vec![LIST, ("tick query", QUERY)]).await;
    assert_eq!(probe.mspt, Some(25.0));
    assert_eq!(unsupported, vec!["tps", "mspt"]);
}

#[tokio::test]
async fn unsupported_or_skipped_tick_commands_give_nothing() {
    let (probe, unsupported) = probe_with(ServerType::Forge, &[], vec![LIST]).await;
    assert_eq!(unsupported, vec!["tick query"]);
    assert_eq!((probe.tps, probe.mspt), (None, None));
    assert_eq!(probe.players, Some(2));

    let (probe, unsupported) = probe_with(ServerType::Forge, &["tick query"], vec![LIST]).await;
    assert!(unsupported.is_empty());
    assert_eq!(probe.names, Some(names(&["Alex", "Zoe"])));

    // An unreadable `list` reply leaves the players unknown.
    let (probe, _) = probe_with(
        ServerType::Vanilla,
        &["tick query"],
        vec![("list", "Players: Alex")],
    )
    .await;
    assert_eq!((probe.players, probe.names), (None, None));
}

#[tokio::test]
async fn unknown_commands_neither_close_the_connection_nor_get_resent() {
    // A Paper-typed server that knows `tick query` only (like Fabric).
    let dial = serve_dial(vec![LIST, ("tick query", QUERY)]);
    let pool = rcon::RconPool::with_dial(dial.clone());
    let id = Uuid::from_u128(1);
    let (_, unsupported) = probe_on(&pool, ServerType::Paper, &[]).await;
    assert_eq!(unsupported, vec!["tps", "mspt"]);
    assert!(
        pool.is_open(id),
        "an unknown command is an answer, not an error"
    );
    // The next sample leaves them out and still uses the same connection.
    let (probe, unsupported) = probe_on(&pool, ServerType::Paper, &["tps", "mspt"]).await;
    assert!(unsupported.is_empty());
    assert_eq!(probe.tps, Some(20.0));
    assert_eq!(dial.connects.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn sampling_moments_stay_on_the_interval() {
    // The next sample is at :05 and :35 of each minute.
    assert_eq!(delay_secs(0), 5);
    assert_eq!(delay_secs(4), 1);
    assert_eq!(delay_secs(5), 30);
    assert_eq!(delay_secs(12), 23);
    assert_eq!(delay_secs(34), 1);
    assert_eq!(delay_secs(65), 30);
}

#[test]
fn disk_size_counts_files_and_skips_links() {
    let root = std::env::temp_dir().join(format!(
        "craftd-disk-{}",
        crate::auth::random_hex(8).expect("rnd")
    ));
    let dir = root.join("server");
    std::fs::create_dir_all(dir.join("a/b")).expect("dirs");
    std::fs::write(dir.join("one"), [0u8; 100]).expect("file");
    std::fs::write(dir.join("a/b/two"), [0u8; 50]).expect("file");
    std::fs::write(root.join("outside"), [0u8; 1000]).expect("outside");
    std::os::unix::fs::symlink(root.join("outside"), dir.join("link")).expect("symlink");
    std::os::unix::fs::symlink(&root, dir.join("a/dirlink")).expect("symlink");
    assert_eq!(disk::dir_size(&dir), 150);
    assert_eq!(disk::dir_size(&dir.join("missing")), 0);
    std::fs::remove_dir_all(&root).expect("cleanup");
}

#[test]
fn network_rates_need_two_samples_and_survive_restarts() {
    let sampler = Sampler::default();
    let id = Uuid::from_u128(1);
    let t0 = Instant::now();
    assert_eq!(sampler.net_rates(id, 1000, 500, t0), (None, None));
    let t1 = t0 + Duration::from_secs(10);
    assert_eq!(
        sampler.net_rates(id, 6000, 1500, t1),
        (Some(500.0), Some(100.0))
    );
    // The counters restarted with the container.
    let t2 = t1 + Duration::from_secs(10);
    assert_eq!(sampler.net_rates(id, 10, 10, t2), (None, None));
    let t3 = t2 + Duration::from_secs(10);
    assert_eq!(sampler.net_rates(id, 110, 10, t3), (Some(10.0), Some(0.0)));
}
