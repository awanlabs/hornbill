use anyhow::Context;
use hornbill_config::{AuthMode, Config, init_tracing, shutdown_signal};
use hornbill_core::WorkerRole;
use hornbill_server::state::AuthSettings;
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
        AuthMode::Local => {
            if !hornbill_db::users::any_accounts(&db)
                .await
                .context("checking for accounts")?
            {
                warn!(
                    "no accounts yet: open the editor to create the admin account (first-run setup)"
                );
            }
            if config.public_url.is_none() {
                warn!("HORNBILL_PUBLIC_URL is not set: the CSRF origin check is off");
            }
            Auth::Local
        }
    };

    let state = AppState::new(db, LocalFs::new(&config.storage_root), auth)
        .with_max_upload_bytes(config.max_upload_bytes)
        .with_auth_settings(AuthSettings {
            public_url: config.public_url.clone(),
            cookie_secure: config.cookie_secure,
            ..AuthSettings::default()
        });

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
            if let Err(err) = hornbill_db::sessions::delete_expired(&sweeper_state.db).await {
                warn!(error = %err, "sweeping expired sessions failed");
            }
            if let Err(err) = hornbill_db::render_tokens::delete_expired(&sweeper_state.db).await {
                warn!(error = %err, "sweeping expired render tokens failed");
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
