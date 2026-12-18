//! craftd: lightweight self-hosted web panel for Minecraft servers.

mod api;
mod auth;
mod backups;
mod clientip;
mod config;
mod db;
mod docker;
mod error;
mod files;
mod frontend;
mod icon;
mod live;
mod minecraft;
mod modrinth;
mod players;
mod properties;
mod rcon;
mod safefile;
mod scheduler;
mod state;
mod stats;
mod update;

use std::net::SocketAddr;

use anyhow::Context;
use tracing_subscriber::EnvFilter;

use crate::{config::Config, state::SharedState};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_env("CRAFTD_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let config = Config::from_env()?;
    match &config.public_url {
        Some(url) if !url.https => tracing::warn!(
            "CRAFTD_PUBLIC_URL uses http: session cookies are sent without the Secure flag"
        ),
        Some(_) => {}
        None => tracing::warn!(
            "CRAFTD_PUBLIC_URL is not set: session cookies require HTTPS. \
             Set CRAFTD_PUBLIC_URL=http://<host>:<port> to log in over plain HTTP"
        ),
    }

    let db = db::connect(&config.data_dir).await?;
    let store = auth::store::HashedStore::new(db.clone())?;
    // Purge expired sessions hourly.
    tokio::spawn({
        let store = store.clone();
        async move {
            use tower_sessions::ExpiredDeletion;
            if let Err(e) = store
                .continuously_delete_expired(std::time::Duration::from_secs(3600))
                .await
            {
                tracing::error!("expired session cleanup stopped: {e}");
            }
        }
    });
    // Purge audit log entries past their retention daily.
    tokio::spawn({
        let db = db.clone();
        async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(86_400));
            loop {
                interval.tick().await;
                if let Err(e) = db::audit::delete_expired(&db, db::now()).await {
                    tracing::error!("audit log cleanup failed: {e}");
                }
            }
        }
    });
    let secrets = auth::totp::SecretBox::load_or_create(&config.data_dir)?;
    let paths = config::ServerPaths::resolve(&config)?;
    // The backup directory must exist, be writable and lie outside the
    // servers' data (the file manager must not reach it).
    backups::validate_dir(&paths.backup_dir, &paths.data_dir.join("servers"))
        .context("invalid backup directory (CRAFTD_BACKUP_DIR)")?;
    let docker = docker::BollardDocker::connect(config.docker_network.clone())
        .context("invalid Docker configuration")?;
    tokio::spawn({
        let docker = docker.clone();
        async move {
            match docker.ping().await {
                Ok(()) => tracing::info!("connected to Docker"),
                Err(e) => tracing::warn!("Docker is not reachable: {e}"),
            }
        }
    });
    let state = state::AppState::new(
        db,
        config.public_url.as_ref(),
        secrets,
        std::sync::Arc::new(docker),
        paths,
        std::sync::Arc::new(minecraft::versions::MojangSource::new()),
        std::sync::Arc::new(players::mojang::MojangProfiles::new()),
        config.max_upload_bytes,
        config.trusted_proxies.clone(),
        std::sync::Arc::new(modrinth::http::UreqTransport::new()),
        std::sync::Arc::new(update::GithubReleases::new()),
    )?;

    backups::job::recover(&state)
        .await
        .context("failed to clean up interrupted backups")?;
    scheduler::spawn(state.clone());
    stats::spawn(state.clone());
    tokio::spawn(api::discord::worker(state.clone()));
    tokio::spawn(api::mods::worker(state.clone()));

    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .with_context(|| format!("failed to bind {}", config.bind))?;
    tracing::info!("craftd listening on {}", config.bind);

    let shutdown_state = state.clone();
    axum::serve(
        listener,
        app(state, store).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal(shutdown_state))
    .await
    .context("server error")
}

fn app(state: SharedState, store: auth::store::HashedStore) -> axum::Router {
    api::router(state, store).fallback(frontend::serve)
}

async fn shutdown_signal(state: SharedState) {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        // `docker stop` sends SIGTERM.
        match signal(SignalKind::terminate()) {
            Ok(mut term) => tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            },
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
    // Containers stopping with the host are not crashes.
    state.crash.set_shutting_down();
    tracing::info!("shutting down");
}
