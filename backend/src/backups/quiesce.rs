//! Keeps the world consistent on disk while it is archived.
//!
//! A running server keeps writing its world. Before the archive is made,
//! autosave is turned off and everything is flushed to disk
//! (`save-off`, `save-all flush`); afterwards `save-on` turns it back on.
//! `save-on` is sent **no matter what happened in between**: a failed
//! flush, a failed archive or an RCON timeout. A server left with autosave
//! off would lose progress on a crash.

use std::{future::Future, net::SocketAddr, time::Duration};

use async_trait::async_trait;
use tokio::net::TcpStream;

use super::BackupError;
use crate::rcon::{RconClient, RconError};

/// Timeout of `save-off` and `save-on`.
const QUICK: Duration = Duration::from_secs(15);
/// Timeout of `save-all flush`, which writes the whole world.
const FLUSH: Duration = Duration::from_secs(300);
/// Attempts to turn autosave back on, and the pause between them.
const SAVE_ON_TRIES: usize = 4;
const SAVE_ON_PAUSE: Duration = Duration::from_secs(2);

/// What the backup needs from RCON. A trait so tests can script it.
#[async_trait]
pub trait Rcon: Send {
    /// Runs one command and returns its output. Every call may use a new
    /// connection; a failed call never poisons the next one.
    async fn exec(&mut self, command: &str, limit: Duration) -> Result<String, RconError>;
}

/// RCON over TCP to a server's container.
pub struct NetRcon {
    addr: SocketAddr,
    password: String,
    client: Option<RconClient<TcpStream>>,
}

impl NetRcon {
    pub fn new(addr: SocketAddr, password: String) -> Self {
        Self {
            addr,
            password,
            client: None,
        }
    }
}

#[async_trait]
impl Rcon for NetRcon {
    async fn exec(&mut self, command: &str, limit: Duration) -> Result<String, RconError> {
        let mut client = match self.client.take() {
            Some(c) => c,
            None => RconClient::connect(self.addr, &self.password).await?,
        };
        // After an error the connection is dropped, so the next command
        // starts from a fresh one.
        let out = client.exec_within(command, limit).await?;
        self.client = Some(client);
        Ok(out.text)
    }
}

/// Result of [`with_saving_paused`].
pub struct Quiesced<T> {
    /// The outcome of the flush and of `work`.
    pub result: Result<T, BackupError>,
    /// `false` if autosave could not be turned back on.
    pub autosave_restored: bool,
}

/// Runs `work` between `save-off` + `save-all flush` and `save-on`.
pub async fn with_saving_paused<T, F>(rcon: &mut dyn Rcon, work: F) -> Quiesced<T>
where
    T: Send,
    F: Future<Output = Result<T, BackupError>> + Send,
{
    let result = async {
        rcon.exec("save-off", QUICK)
            .await
            .map_err(BackupError::Rcon)?;
        rcon.exec("save-all flush", FLUSH)
            .await
            .map_err(BackupError::Rcon)?;
        work.await
    }
    .await;
    // Also when `save-off` itself failed: its reply may have got lost after
    // the server applied it.
    let autosave_restored = save_on(rcon).await;
    Quiesced {
        result,
        autosave_restored,
    }
}

async fn save_on(rcon: &mut dyn Rcon) -> bool {
    for attempt in 1..=SAVE_ON_TRIES {
        match rcon.exec("save-on", QUICK).await {
            Ok(_) => return true,
            Err(e) => {
                tracing::warn!("save-on failed (attempt {attempt}/{SAVE_ON_TRIES}): {e}");
                if attempt < SAVE_ON_TRIES {
                    tokio::time::sleep(SAVE_ON_PAUSE).await;
                }
            }
        }
    }
    tracing::error!("could not turn autosave back on after a backup; run `save-on` manually");
    false
}

/// Scripted RCON for tests.
#[cfg(test)]
pub mod fake {
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
        time::Duration,
    };

    use async_trait::async_trait;

    use super::Rcon;
    use crate::rcon::RconError;

    /// Scripted RCON: records commands and fails the ones queued in `fail`.
    #[derive(Clone, Default)]
    pub struct FakeRcon {
        pub commands: Arc<Mutex<Vec<String>>>,
        /// Commands that fail the next time they are run, with a count.
        pub failures: Arc<Mutex<VecDeque<String>>>,
    }

    impl FakeRcon {
        pub fn failing(commands: &[&str]) -> Self {
            let fake = Self::default();
            fake.failures
                .lock()
                .expect("lock")
                .extend(commands.iter().map(|c| c.to_string()));
            fake
        }

        pub fn log(&self) -> Vec<String> {
            self.commands.lock().expect("lock").clone()
        }
    }

    #[async_trait]
    impl Rcon for FakeRcon {
        async fn exec(&mut self, command: &str, _: Duration) -> Result<String, RconError> {
            self.commands
                .lock()
                .expect("lock")
                .push(command.to_string());
            let mut failures = self.failures.lock().expect("lock");
            if let Some(pos) = failures.iter().position(|c| c == command) {
                failures.remove(pos);
                return Err(RconError::Timeout);
            }
            Ok("ok".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::{fake::FakeRcon, *};

    #[tokio::test]
    async fn saves_around_the_work_in_order() {
        let mut rcon = FakeRcon::default();
        let q = with_saving_paused(&mut rcon, async { Ok(7) }).await;
        assert_eq!(q.result.expect("ok"), 7);
        assert!(q.autosave_restored);
        assert_eq!(rcon.log(), ["save-off", "save-all flush", "save-on"]);
    }

    #[tokio::test]
    async fn save_on_is_sent_after_the_work_failed() {
        let mut rcon = FakeRcon::default();
        let q: Quiesced<()> = with_saving_paused(&mut rcon, async {
            Err(BackupError::Io(std::io::Error::other("disk exploded")))
        })
        .await;
        assert!(matches!(q.result, Err(BackupError::Io(_))));
        assert!(q.autosave_restored);
        assert_eq!(rcon.log(), ["save-off", "save-all flush", "save-on"]);
    }

    #[tokio::test]
    async fn save_on_is_sent_after_the_flush_failed() {
        let mut rcon = FakeRcon::failing(&["save-all flush"]);
        let ran = Arc::new(Mutex::new(false));
        let flag = ran.clone();
        let q: Quiesced<()> = with_saving_paused(&mut rcon, async move {
            *flag.lock().expect("lock") = true;
            Ok(())
        })
        .await;
        assert!(matches!(
            q.result,
            Err(BackupError::Rcon(RconError::Timeout))
        ));
        // The archive is not made from a world that may be mid-write.
        assert!(!*ran.lock().expect("lock"));
        assert_eq!(rcon.log(), ["save-off", "save-all flush", "save-on"]);
    }

    #[tokio::test]
    async fn save_on_is_sent_even_if_save_off_failed() {
        let mut rcon = FakeRcon::failing(&["save-off"]);
        let q: Quiesced<()> = with_saving_paused(&mut rcon, async { Ok(()) }).await;
        assert!(q.result.is_err());
        assert_eq!(rcon.log(), ["save-off", "save-on"]);
    }

    #[tokio::test(start_paused = true)]
    async fn save_on_is_retried_and_failure_is_reported() {
        let mut rcon = FakeRcon::failing(&["save-on", "save-on"]);
        let q = with_saving_paused(&mut rcon, async { Ok(()) }).await;
        assert!(q.result.is_ok());
        assert!(q.autosave_restored, "third attempt works");
        assert_eq!(rcon.log().iter().filter(|c| *c == "save-on").count(), 3);

        let mut rcon = FakeRcon::failing(&["save-on"; SAVE_ON_TRIES]);
        let q = with_saving_paused(&mut rcon, async { Ok(()) }).await;
        assert!(q.result.is_ok(), "the backup itself is fine");
        assert!(!q.autosave_restored);
    }
}
