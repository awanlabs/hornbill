//! Render worker. No handlers yet: it connects, idles, and shuts down cleanly,
//! so deployment wiring can be tested ahead of roadmap step 3. See README.md.

use anyhow::Context;
use hornbill_config::{Config, init_tracing, shutdown_signal};
use hornbill_core::WorkerRole;
use hornbill_queue::Worker;
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = Config::from_env(WorkerRole::Render)?;
    init_tracing(config.log_format);

    let pool = hornbill_db::connect(&config.database_url, 2)
        .await
        .context("connecting to Postgres")?;
    let worker = Worker::new(pool, config.worker_id.clone());

    let shutdown = CancellationToken::new();
    let signal = shutdown.clone();
    tokio::spawn(async move {
        shutdown_signal().await;
        signal.cancel();
    });
    worker.run(shutdown).await.context("render worker failed")
}
