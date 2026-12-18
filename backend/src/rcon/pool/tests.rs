use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::{
    io::{duplex, AsyncWriteExt, DuplexStream},
    sync::watch,
};

use super::*;
use crate::rcon::{read_packet, Packet};

const ADDR: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 25575);

/// In-memory servers: counts connections and can kill all of them.
struct FakeDial {
    connects: AtomicUsize,
    kill: watch::Sender<u32>,
    /// Refuse this many connection attempts first.
    refuse: AtomicUsize,
}

impl FakeDial {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            connects: AtomicUsize::new(0),
            kill: watch::channel(0).0,
            refuse: AtomicUsize::new(0),
        })
    }

    fn connects(&self) -> usize {
        self.connects.load(Ordering::SeqCst)
    }

    /// Closes every open connection, like a server restart.
    fn kill_all(&self) {
        self.kill.send_modify(|n| *n += 1);
    }
}

#[async_trait]
impl Dial for FakeDial {
    async fn dial(&self, _: SocketAddr) -> io::Result<BoxStream> {
        let mut current = self.refuse.load(Ordering::SeqCst);
        let mut refused = false;
        while let Some(next) = current.checked_sub(1) {
            match self
                .refuse
                .compare_exchange(current, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => {
                    refused = true;
                    break;
                }
                Err(actual) => current = actual,
            }
        }
        if refused {
            return Err(io::ErrorKind::ConnectionRefused.into());
        }
        self.connects.fetch_add(1, Ordering::SeqCst);
        let (client, server) = duplex(8192);
        tokio::spawn(serve(server, self.kill.subscribe()));
        Ok(Box::new(client))
    }
}

/// Logs in, then answers every command with `echo:<command>`. Like recent
/// Minecraft versions it hangs up on a packet of an unknown type.
async fn serve(mut s: DuplexStream, mut kill: watch::Receiver<u32>) {
    let work = async {
        let login = read_packet(&mut s).await.ok()?;
        let ok = Packet {
            id: login.id,
            kind: 2,
            body: Vec::new(),
        };
        s.write_all(&ok.encode().ok()?).await.ok()?;
        loop {
            let command = read_packet(&mut s).await.ok()?;
            if command.kind != 2 {
                return None;
            }
            let reply = format!("echo:{}", String::from_utf8_lossy(&command.body));
            let packet = Packet {
                id: command.id,
                kind: 0,
                body: reply.into_bytes(),
            };
            s.write_all(&packet.encode().ok()?).await.ok()?;
        }
    };
    let _: Option<()> = tokio::select! {
        r = work => r,
        _ = kill.changed() => None,
    };
}

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

#[tokio::test]
async fn one_connection_serves_many_commands() {
    let dial = FakeDial::new();
    let pool = RconPool::with_dial(dial.clone());
    for i in 0..5 {
        let out = pool.exec(id(1), ADDR, "pw", &format!("c{i}")).await;
        assert_eq!(out.expect("exec").text, format!("echo:c{i}"));
    }
    assert_eq!(dial.connects(), 1);
    assert!(pool.is_open(id(1)));
}

#[tokio::test]
async fn servers_do_not_share_connections() {
    let dial = FakeDial::new();
    let pool = RconPool::with_dial(dial.clone());
    pool.exec(id(1), ADDR, "pw", "a").await.expect("a");
    pool.exec(id(2), ADDR, "pw", "b").await.expect("b");
    assert_eq!(dial.connects(), 2);
}

#[tokio::test]
async fn concurrent_callers_are_serialized_on_one_connection() {
    let dial = FakeDial::new();
    let pool = Arc::new(RconPool::with_dial(dial.clone()));
    let tasks: Vec<_> = (0..8)
        .map(|i| {
            let pool = pool.clone();
            tokio::spawn(async move {
                let out = pool.exec(id(1), ADDR, "pw", &format!("c{i}")).await;
                (i, out.expect("exec").text)
            })
        })
        .collect();
    for task in tasks {
        let (i, text) = task.await.expect("join");
        assert_eq!(text, format!("echo:c{i}"), "answers must not get mixed up");
    }
    assert_eq!(dial.connects(), 1);
}

#[tokio::test]
async fn reconnects_after_the_connection_dropped() {
    let dial = FakeDial::new();
    let pool = RconPool::with_dial(dial.clone());
    pool.exec(id(1), ADDR, "pw", "first").await.expect("first");
    // The server restarted: the old connection is dead.
    dial.kill_all();
    tokio::task::yield_now().await;
    let out = pool.exec(id(1), ADDR, "pw", "second").await;
    assert_eq!(out.expect("transparent retry").text, "echo:second");
    assert_eq!(dial.connects(), 2);
    // And the new connection is reused again.
    pool.exec(id(1), ADDR, "pw", "third").await.expect("third");
    assert_eq!(dial.connects(), 2);
}

#[tokio::test]
async fn closing_drops_the_connection_and_the_next_command_opens_a_new_one() {
    let dial = FakeDial::new();
    let pool = RconPool::with_dial(dial.clone());
    pool.exec(id(1), ADDR, "pw", "a").await.expect("a");
    pool.close(id(1));
    assert!(!pool.is_open(id(1)));
    pool.exec(id(1), ADDR, "pw", "b").await.expect("b");
    assert_eq!(dial.connects(), 2);
}

#[tokio::test]
async fn a_new_address_replaces_the_connection() {
    let dial = FakeDial::new();
    let pool = RconPool::with_dial(dial.clone());
    pool.exec(id(1), ADDR, "pw", "a").await.expect("a");
    let other = SocketAddr::new(std::net::Ipv4Addr::new(10, 0, 0, 2).into(), 25575);
    pool.exec(id(1), other, "pw", "b").await.expect("b");
    assert_eq!(dial.connects(), 2);
}

#[tokio::test(start_paused = true)]
async fn failed_connects_back_off_and_recover() {
    let dial = FakeDial::new();
    dial.refuse.store(1, Ordering::SeqCst);
    let pool = RconPool::with_dial(dial.clone());
    assert!(pool.exec(id(1), ADDR, "pw", "a").await.is_err());
    // Within the backoff nothing is even tried.
    assert!(pool.exec(id(1), ADDR, "pw", "a").await.is_err());
    assert_eq!(dial.connects(), 0);
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(pool.exec(id(1), ADDR, "pw", "a").await.is_ok());
    assert_eq!(dial.connects(), 1);
}

#[tokio::test(start_paused = true)]
async fn idle_connections_are_reaped_and_unknown_servers_forgotten() {
    let dial = FakeDial::new();
    let pool = RconPool::with_dial(dial.clone());
    pool.exec(id(1), ADDR, "pw", "a").await.expect("a");
    pool.exec(id(2), ADDR, "pw", "a").await.expect("a");
    pool.reap_idle(|_| true);
    assert!(pool.is_open(id(1)), "recently used");
    tokio::time::advance(IDLE + Duration::from_secs(1)).await;
    pool.reap_idle(|i| *i != id(2));
    assert!(!pool.is_open(id(1)));
    assert!(!pool.is_open(id(2)));
    pool.exec(id(1), ADDR, "pw", "b").await.expect("reopened");
    assert_eq!(dial.connects(), 3);
}

#[tokio::test(start_paused = true)]
async fn waiting_for_a_busy_connection_times_out_without_closing_it() {
    let dial = FakeDial::new();
    let pool = Arc::new(RconPool::with_dial(dial.clone()));
    pool.exec(id(1), ADDR, "pw", "a").await.expect("a");
    // Hold the slot like a long running command would.
    let entry = pool.entry(id(1));
    let guard = entry.lock().await;
    let err = pool
        .exec_within(id(1), ADDR, "pw", "b", Duration::from_secs(3))
        .await
        .expect_err("busy");
    assert!(matches!(err, RconError::Timeout));
    drop(guard);
    pool.exec(id(1), ADDR, "pw", "c").await.expect("c");
    assert_eq!(dial.connects(), 1, "the connection survived the timeout");
}

#[tokio::test]
async fn unknown_packet_types_are_never_sent_so_the_connection_survives() {
    let dial = FakeDial::new();
    let pool = RconPool::with_dial(dial.clone());
    for i in 0..20 {
        let out = pool.exec(id(1), ADDR, "pw", &format!("c{i}")).await;
        assert_eq!(out.expect("exec").text, format!("echo:c{i}"));
    }
    assert_eq!(dial.connects(), 1, "one dial for all commands");
}
