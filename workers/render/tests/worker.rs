//! The render worker end to end: real Postgres, the real worker loop and
//! concurrency slot, a test-pattern engine standing in for chrome. One test
//! encodes with real ffmpeg (skipped without it unless
//! `HORNBILL_REQUIRE_FFMPEG=1`); the rest use a fake encoder.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hornbill_core::payloads::RenderExport;
use hornbill_core::{
    ExportId, ExportPreset, ExportStatus, GPU_CONCURRENCY_KEY, JobKind, ProjectId, RenderEngine,
    UserId, VideoEncoder,
};
use hornbill_db::exports::{self, NewExport};
use hornbill_queue::{ConcurrencySlot, EnqueueOptions, Worker, WorkerOptions, enqueue_payload};
use hornbill_render::encoder::{
    BoxFuture, Codec, EncodeError, EncodeSession, Encoder, FfmpegEncoder, FrameSink,
};
use hornbill_render::engine::{Engines, TestPattern, Unavailable};
use hornbill_render::handler::RenderExportHandler;
use hornbill_storage::LocalFs;
use serde_json::json;
use sqlx::PgPool;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

fn ffmpeg_available() -> bool {
    let found = std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|out| out.status.success());
    if !found {
        assert!(
            std::env::var("HORNBILL_REQUIRE_FFMPEG").as_deref() != Ok("1"),
            "ffmpeg is required (HORNBILL_REQUIRE_FFMPEG=1) but was not found"
        );
        eprintln!("skipping: ffmpeg not installed");
    }
    found
}

/// Counts frames and writes a small file instead of encoding.
#[derive(Debug, Default)]
struct FakeEncoder;

struct FakeSession {
    frames: usize,
    output: PathBuf,
}

impl FrameSink for FakeSession {
    fn frame<'a>(&'a mut self, _rgba: &'a [u8]) -> BoxFuture<'a, Result<(), EncodeError>> {
        self.frames += 1;
        Box::pin(async { Ok(()) })
    }
}

impl EncodeSession for FakeSession {
    fn finish(
        self: Box<Self>,
        _audio: Option<PathBuf>,
    ) -> BoxFuture<'static, Result<u64, EncodeError>> {
        Box::pin(async move {
            let body = format!("{} frames", self.frames);
            tokio::fs::write(&self.output, &body).await?;
            Ok(body.len() as u64)
        })
    }
}

impl Encoder for FakeEncoder {
    fn start(
        &self,
        _codec: Codec,
        _preset: &ExportPreset,
        output: &Path,
    ) -> Result<Box<dyn EncodeSession>, EncodeError> {
        Ok(Box::new(FakeSession {
            frames: 0,
            output: output.to_owned(),
        }))
    }
}

struct Env {
    pool: PgPool,
    root: TempDir,
    owner: UserId,
    project: ProjectId,
}

impl Env {
    async fn new(pool: PgPool) -> Self {
        let owner = hornbill_db::users::upsert_dev_user(&pool).await.unwrap();
        let project = hornbill_db::projects::insert(&pool, ProjectId::generate(), owner, "Trip")
            .await
            .unwrap()
            .unwrap()
            .id;
        Self {
            pool,
            root: tempfile::tempdir().unwrap(),
            owner,
            project,
        }
    }

    async fn export(
        &self,
        engine: Option<RenderEngine>,
        encoder: Option<VideoEncoder>,
    ) -> ExportId {
        let id = ExportId::generate();
        let document = json!({ "metadata": { "id": self.project.to_string() } });
        let mut tx = self.pool.begin().await.unwrap();
        exports::insert(
            &mut *tx,
            &NewExport {
                id,
                owner_id: self.owner,
                project_id: self.project,
                project_version: 1,
                document: &document,
                preset: ExportPreset {
                    width: 320,
                    height: 240,
                    fps_numerator: 30,
                    fps_denominator: 1,
                    video_bitrate_kbps: 1000,
                },
                engine,
                encoder,
            },
        )
        .await
        .unwrap();
        let job = enqueue_payload(
            &mut tx,
            &RenderExport { export_id: id },
            &EnqueueOptions::for_kind(JobKind::RenderExport),
        )
        .await
        .unwrap();
        exports::set_job(&mut *tx, id, job).await.unwrap();
        tx.commit().await.unwrap();
        id
    }

    /// Run a render worker until no job is queued or running.
    async fn run(&self, engines: Engines, encoder: Arc<dyn Encoder>, nvenc: bool) {
        let handler = RenderExportHandler {
            engines,
            encoder,
            storage: LocalFs::new(self.root.path()),
            default_engine: RenderEngine::Chrome,
            default_encoder: VideoEncoder::Auto,
            nvenc_available: nvenc,
        };
        let worker = Worker::new(self.pool.clone(), "test-render")
            .with_options(WorkerOptions {
                poll_interval: Duration::from_millis(50),
                ..WorkerOptions::default()
            })
            .with_slot(ConcurrencySlot::new(GPU_CONCURRENCY_KEY, "gpu:test"))
            .register(handler);
        let shutdown = CancellationToken::new();
        let running = tokio::spawn(worker.run(shutdown.clone()));
        tokio::time::timeout(Duration::from_secs(120), async {
            loop {
                let open: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM jobs WHERE status IN ('queued', 'running')",
                )
                .fetch_one(&self.pool)
                .await
                .unwrap();
                if open == 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("render jobs finished in time");
        shutdown.cancel();
        running.await.unwrap().unwrap();
    }

    async fn get(&self, id: ExportId) -> exports::ExportRow {
        exports::get(&self.pool, self.owner, id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn job_status(&self) -> String {
        sqlx::query_scalar("SELECT status::text FROM jobs LIMIT 1")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

fn pattern_engines(frames: u32) -> Engines {
    Engines {
        chrome: Arc::new(TestPattern { frames }),
        native: Engines::current().native,
    }
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn renders_publishes_and_records_the_export(pool: PgPool) {
    let env = Env::new(pool).await;
    let id = env.export(None, None).await;
    env.run(pattern_engines(12), Arc::new(FakeEncoder), false)
        .await;

    let export = env.get(id).await;
    assert_eq!(export.status, ExportStatus::Ready, "{:?}", export.error);
    assert_eq!(
        export.engine_used,
        Some(RenderEngine::Native),
        "test pattern reports itself as native"
    );
    assert_eq!(
        export.encoder_used,
        Some(VideoEncoder::Cpu),
        "no NVENC: auto picks the CPU"
    );
    assert_eq!(export.progress, Some(1.0));
    let path = export.output_path.unwrap();
    assert_eq!(path, format!("exports/{id}.mp4"));
    assert_eq!(
        std::fs::read_to_string(env.root.path().join(&path)).unwrap(),
        "12 frames"
    );
    assert!(
        !env.root
            .path()
            .join(format!("exports/.staging/{id}.mp4"))
            .exists(),
        "staging moved away"
    );
    assert_eq!(env.job_status().await, "succeeded");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn unavailable_engine_fails_the_export_with_a_clear_message(pool: PgPool) {
    let env = Env::new(pool).await;
    let id = env.export(None, None).await;
    env.run(Engines::current(), Arc::new(FakeEncoder), false)
        .await;

    let export = env.get(id).await;
    assert_eq!(export.status, ExportStatus::Failed);
    assert!(
        export
            .error
            .unwrap()
            .contains("chrome render engine isn't available")
    );
    assert_eq!(env.job_status().await, "failed", "permanent: not retried");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn nvenc_requested_without_a_gpu_fails_permanently(pool: PgPool) {
    let env = Env::new(pool).await;
    let id = env
        .export(Some(RenderEngine::Chrome), Some(VideoEncoder::Nvenc))
        .await;
    env.run(pattern_engines(3), Arc::new(FakeEncoder), false)
        .await;

    let export = env.get(id).await;
    assert_eq!(export.status, ExportStatus::Failed);
    assert!(export.error.unwrap().contains("NVENC"));
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn cancelled_exports_are_skipped(pool: PgPool) {
    let env = Env::new(pool).await;
    let id = env.export(None, None).await;
    // Cancelled in the database but the job still queued (e.g. a race).
    exports::cancel(&env.pool, env.owner, id)
        .await
        .unwrap()
        .unwrap();
    env.run(pattern_engines(3), Arc::new(FakeEncoder), false)
        .await;

    let export = env.get(id).await;
    assert_eq!(export.status, ExportStatus::Cancelled);
    assert!(export.output_path.is_none());
    assert!(!env.root.path().join(format!("exports/{id}.mp4")).exists());
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn unsupported_native_documents_fail_instead_of_rendering_wrong(pool: PgPool) {
    struct NoText;
    impl hornbill_render::engine::Engine for NoText {
        fn kind(&self) -> RenderEngine {
            RenderEngine::Native
        }
        fn supports(&self, _document: &serde_json::Value) -> Result<(), Vec<String>> {
            Err(vec!["text elements".into()])
        }
        fn render<'a>(
            &'a self,
            _input: hornbill_render::engine::RenderInput<'a>,
            _sink: &'a mut dyn FrameSink,
        ) -> BoxFuture<
            'a,
            Result<hornbill_render::engine::RenderOutput, hornbill_render::engine::EngineError>,
        > {
            Box::pin(async { panic!("must not render an unsupported document") })
        }
    }
    let env = Env::new(pool).await;
    let id = env.export(Some(RenderEngine::Native), None).await;
    let engines = Engines {
        chrome: Arc::new(Unavailable {
            kind: RenderEngine::Chrome,
            reason: "n/a".into(),
        }),
        native: Arc::new(NoText),
    };
    env.run(engines, Arc::new(FakeEncoder), false).await;

    let export = env.get(id).await;
    assert_eq!(export.status, ExportStatus::Failed);
    assert!(export.error.unwrap().contains("text elements"));
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn encodes_a_real_mp4_with_ffmpeg(pool: PgPool) {
    if !ffmpeg_available() {
        return;
    }
    let env = Env::new(pool).await;
    let id = env.export(None, Some(VideoEncoder::Cpu)).await;
    env.run(
        pattern_engines(30),
        Arc::new(FfmpegEncoder::new("ffmpeg")),
        false,
    )
    .await;

    let export = env.get(id).await;
    assert_eq!(export.status, ExportStatus::Ready, "{:?}", export.error);
    let file = env.root.path().join(export.output_path.unwrap());
    assert_eq!(
        export.size_bytes,
        Some(i64::try_from(std::fs::metadata(&file).unwrap().len()).unwrap())
    );

    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,width,height,nb_frames",
            "-of",
            "json",
        ])
        .arg(&file)
        .output()
        .unwrap();
    let info: serde_json::Value = serde_json::from_slice(&probe.stdout).unwrap();
    let stream = &info["streams"][0];
    assert_eq!(stream["codec_name"], "h264");
    assert_eq!(
        (stream["width"].as_i64(), stream["height"].as_i64()),
        (Some(320), Some(240))
    );
    assert_eq!(stream["nb_frames"], "30");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn stopping_mid_render_puts_the_export_back_in_the_queue(pool: PgPool) {
    /// Renders until the worker stops.
    struct UntilCancelled;
    impl hornbill_render::engine::Engine for UntilCancelled {
        fn kind(&self) -> RenderEngine {
            RenderEngine::Chrome
        }
        fn supports(&self, _document: &serde_json::Value) -> Result<(), Vec<String>> {
            Ok(())
        }
        fn render<'a>(
            &'a self,
            input: hornbill_render::engine::RenderInput<'a>,
            _sink: &'a mut dyn FrameSink,
        ) -> BoxFuture<
            'a,
            Result<hornbill_render::engine::RenderOutput, hornbill_render::engine::EngineError>,
        > {
            Box::pin(async move {
                input.cancel.cancelled().await;
                Err(hornbill_render::engine::EngineError::Cancelled)
            })
        }
    }
    let env = Env::new(pool).await;
    let id = env.export(None, None).await;
    let handler = RenderExportHandler {
        engines: Engines {
            chrome: Arc::new(UntilCancelled),
            native: Engines::current().native,
        },
        encoder: Arc::new(FakeEncoder),
        storage: LocalFs::new(env.root.path()),
        default_engine: RenderEngine::Chrome,
        default_encoder: VideoEncoder::Auto,
        nvenc_available: false,
    };
    let worker = Worker::new(env.pool.clone(), "test-render")
        .with_options(WorkerOptions {
            poll_interval: Duration::from_millis(50),
            ..WorkerOptions::default()
        })
        .with_slot(ConcurrencySlot::new(GPU_CONCURRENCY_KEY, "gpu:test"))
        .register(handler);
    let shutdown = CancellationToken::new();
    let running = tokio::spawn(worker.run(shutdown.clone()));
    tokio::time::timeout(Duration::from_secs(10), async {
        while env.get(id).await.status != ExportStatus::Rendering {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("render started");
    shutdown.cancel();
    running.await.unwrap().unwrap();

    assert_eq!(
        env.get(id).await.status,
        ExportStatus::Queued,
        "not stuck in rendering"
    );
    assert_eq!(env.job_status().await, "queued", "the job will be retried");
}
