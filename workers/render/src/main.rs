//! Render worker binary.
//!
//!   hornbill-render                    process render.export jobs
//!   hornbill-render selftest [opts]    encode a test pattern, print speed (no database)
//!       --codec nvenc|cpu|all   (default all)
//!       --size WxH              (default 1920x1080)
//!       --frames N              (default 300)

use anyhow::{Context, bail};
use hornbill_config::{Config, init_tracing, shutdown_signal};
use hornbill_core::{
    ExportPreset, GPU_CONCURRENCY_KEY, RenderCapabilities, VideoEncoder, WorkerRole,
};
use hornbill_queue::{ConcurrencySlot, Worker};
use hornbill_render::capabilities;
use hornbill_render::config::RenderConfig;
use hornbill_render::encoder::{Codec, FfmpegEncoder};
use hornbill_render::engine::Engines;
use hornbill_render::handler::RenderExportHandler;
use hornbill_render::selftest;
use hornbill_storage::LocalFs;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("selftest") {
        return run_selftest(&args[1..]).await;
    }

    let config = Config::from_env(WorkerRole::Render)?;
    init_tracing(config.log_format);
    let render = RenderConfig::from_env()?;

    let gpu = capabilities::detect(&render.ffmpeg).await;
    let nvenc = gpu.as_ref().is_some_and(|gpu| gpu.nvenc);
    let slot = render.slot(nvenc);
    let pool = hornbill_db::connect(&config.database_url, 4)
        .await
        .context("connecting to Postgres")?;
    let engines = Engines::build(&render, &pool).await;
    let report = RenderCapabilities {
        engines: engines.runnable(),
        encoders: if nvenc {
            vec![VideoEncoder::Nvenc, VideoEncoder::Cpu]
        } else {
            vec![VideoEncoder::Cpu]
        },
        gpu,
        slot: Some(slot.clone()),
    };
    if report.engines.is_empty() {
        warn!(
            "no render engine can run here (chrome needs HORNBILL_WEB_URL and Chromium); exports fail with a clear message"
        );
    }
    info!(
        slot = %slot,
        nvenc,
        default_engine = %render.default_engine,
        default_encoder = %render.default_encoder,
        "render worker configured"
    );

    let handler = RenderExportHandler {
        engines,
        encoder: Arc::new(FfmpegEncoder::new(render.ffmpeg.clone())),
        storage: LocalFs::new(&config.storage_root),
        default_engine: render.default_engine,
        default_encoder: render.default_encoder,
        nvenc_available: nvenc,
    };
    let worker = Worker::new(pool, config.worker_id.clone())
        .with_slot(ConcurrencySlot::new(GPU_CONCURRENCY_KEY, slot))
        .with_capabilities(
            WorkerRole::Render.as_str(),
            serde_json::to_value(&report).context("serialising capabilities")?,
        )
        .register(handler);

    let shutdown = CancellationToken::new();
    let signal = shutdown.clone();
    tokio::spawn(async move {
        shutdown_signal().await;
        signal.cancel();
    });
    worker.run(shutdown).await.context("render worker failed")
}

async fn run_selftest(args: &[String]) -> anyhow::Result<()> {
    let mut codec = "all".to_owned();
    let mut size = (1920_u32, 1080_u32);
    let mut frames = 300_u32;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let value = iter
            .next()
            .with_context(|| format!("{arg} needs a value"))?;
        match arg.as_str() {
            "--codec" => codec.clone_from(value),
            "--frames" => frames = value.parse().context("--frames")?,
            "--size" => {
                let (w, h) = value.split_once('x').context("--size is WIDTHxHEIGHT")?;
                size = (w.parse().context("width")?, h.parse().context("height")?);
            }
            other => bail!("unknown option {other}"),
        }
    }
    let ffmpeg = RenderConfig::from_env()?.ffmpeg;
    let codecs = match codec.as_str() {
        "nvenc" => vec![Codec::Nvenc],
        "cpu" => vec![Codec::X264],
        "all" => {
            if capabilities::nvenc_works(&ffmpeg).await {
                vec![Codec::Nvenc, Codec::X264]
            } else {
                vec![Codec::X264]
            }
        }
        other => bail!("--codec {other}: expected nvenc, cpu or all"),
    };
    let preset = ExportPreset {
        width: size.0,
        height: size.1,
        ..ExportPreset::default()
    };
    if let Err(reason) = preset.validate() {
        bail!("invalid size: {reason}");
    }
    if let Some(gpu) = capabilities::detect_gpu().await {
        println!("{}", serde_json::json!({ "gpu": gpu.0, "memoryMb": gpu.1 }));
    }
    let mut failed = false;
    for codec in codecs {
        let result = selftest::run(&ffmpeg, codec, preset, frames).await;
        failed |= result.error.is_some();
        println!("{}", serde_json::to_string(&result)?);
    }
    if failed {
        bail!("selftest failed");
    }
    Ok(())
}
