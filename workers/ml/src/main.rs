//! ml worker binary (`HORNBILL_ROLE=ml`).

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use hornbill_config::{Config, init_tracing, shutdown_signal};
use hornbill_core::{GPU_CONCURRENCY_KEY, MlCapabilities, WorkerRole};
use hornbill_ml::client::{HttpSpeechService, ServiceInfo, SpeechService};
use hornbill_ml::config::MlConfig;
use hornbill_ml::handler::TranscribeHandler;
use hornbill_queue::{ConcurrencySlot, Worker};
use hornbill_storage::LocalFs;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

/// Wait for the machine-learning service (it starts alongside this worker).
async fn wait_for_service(
    service: &HttpSpeechService,
    shutdown: &CancellationToken,
) -> anyhow::Result<ServiceInfo> {
    let mut delay = Duration::from_secs(1);
    for attempt in 1..=60 {
        match service.info().await {
            Ok(info) => return Ok(info),
            Err(err) => {
                if attempt % 10 == 1 {
                    warn!(error = %err, "waiting for the machine-learning service");
                }
            }
        }
        tokio::select! {
            () = shutdown.cancelled() => anyhow::bail!("shut down while waiting for the machine-learning service"),
            () = tokio::time::sleep(delay) => {}
        }
        delay = (delay * 2).min(Duration::from_secs(10));
    }
    anyhow::bail!("the machine-learning service never answered /info")
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = Config::from_env(WorkerRole::Ml)?;
    init_tracing(config.log_format);
    let ml = MlConfig::from_env();

    let shutdown = CancellationToken::new();
    let signal = shutdown.clone();
    tokio::spawn(async move {
        shutdown_signal().await;
        signal.cancel();
    });

    let service = HttpSpeechService::new(ml.service_url.clone())?;
    let info = wait_for_service(&service, &shutdown).await?;
    let slot = ml.slot(info.uses_gpu());
    info!(
        service = %ml.service_url,
        version = %info.version,
        default_backend = %info.default_backend,
        slot = %slot,
        "machine-learning service ready"
    );
    let capabilities = MlCapabilities {
        service_version: info.version.clone(),
        default_backend: info.default_backend.clone(),
        backends: info.backends.clone(),
        models: info.models.iter().map(|model| model.id.clone()).collect(),
        slot: Some(slot.clone()),
    };

    let pool = hornbill_db::connect(&config.database_url, 4)
        .await
        .context("connecting to Postgres")?;
    let handler = TranscribeHandler {
        service: Arc::new(service),
        storage: LocalFs::new(&config.storage_root),
    };
    Worker::new(pool, config.worker_id.clone())
        .with_slot(ConcurrencySlot::new(GPU_CONCURRENCY_KEY, slot))
        .with_capabilities(
            WorkerRole::Ml.as_str(),
            serde_json::to_value(&capabilities).context("serialising capabilities")?,
        )
        .register(handler)
        .run(shutdown)
        .await
        .context("ml worker failed")
}
