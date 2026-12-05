use anyhow::Context;
use hornbill_config::{AuthMode, Config, init_tracing, shutdown_signal};
use hornbill_core::WorkerRole;
use hornbill_server::{AppState, Auth, app};
use hornbill_storage::LocalFs;
use tracing::{info, warn};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = Config::from_env(WorkerRole::Server)?;
    init_tracing(config.log_format);

    let db = hornbill_db::connect(&config.database_url, 10)
        .await
        .context("connecting to Postgres")?;
    hornbill_db::migrate(&db)
        .await
        .context("running migrations")?;

    let auth = match config.auth_mode {
        AuthMode::Dev => {
            let user = hornbill_db::users::upsert_dev_user(&db)
                .await
                .context("creating the dev user")?;
            warn!(
                "HORNBILL_AUTH_MODE=dev: every request acts as the dev user. Never expose this server."
            );
            Auth::Dev(user)
        }
        AuthMode::None => {
            warn!(
                "HORNBILL_AUTH_MODE=none: authenticated endpoints return 401 until auth is configured"
            );
            Auth::Disabled
        }
    };

    let state = AppState::new(db, LocalFs::new(&config.storage_root), auth)
        .with_max_upload_bytes(config.max_upload_bytes);

    // Discard resumable uploads that were abandoned.
    let sweeper_state = state.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(600));
        loop {
            ticker.tick().await;
            if let Err(err) = hornbill_server::routes::uploads::sweep_expired(&sweeper_state).await
            {
                warn!(status = %err.status(), "sweeping expired uploads failed");
            }
        }
    });

    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .with_context(|| format!("binding {}", config.bind))?;
    info!(address = %config.bind, "hornbill-server listening (docs at /api/docs)");
    axum::serve(listener, app(state))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("serving HTTP")?;
    info!("shut down");
    Ok(())
}
