use anyhow::Context;
use hornbill_config::{Config, init_tracing, shutdown_signal};
use hornbill_core::WorkerRole;
use hornbill_storage::LocalFs;
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = Config::from_env(WorkerRole::Media)?;
    init_tracing(config.log_format);

    let pool = hornbill_db::connect(&config.database_url, 4)
        .await
        .context("connecting to Postgres")?;
    let media = hornbill_media::Media {
        storage: LocalFs::new(&config.storage_root),
        tools: hornbill_media::ffmpeg::Tools::from_env(),
    };
    let worker = hornbill_media::worker(pool, config.worker_id.clone(), media);

    let shutdown = CancellationToken::new();
    let signal = shutdown.clone();
    tokio::spawn(async move {
        shutdown_signal().await;
        signal.cancel();
    });
    worker.run(shutdown).await.context("media worker failed")
}
