//! End to end: real ffmpeg, real Postgres, the real worker loop. Test media
//! is generated with ffmpeg's lavfi sources, so no binary fixtures.
//!
//! Tests that need ffmpeg skip when it is missing, unless
//! `HORNBILL_REQUIRE_FFMPEG=1` (set in CI) makes that a failure.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use std::path::Path;
use std::time::Duration;

use hornbill_core::payloads::MediaProbe;
use hornbill_core::{AssetId, AssetKind, AssetStatus, JobKind, UserId};
use hornbill_db::assets::{self, NewAsset};
use hornbill_media::ffmpeg::{ToolError, Tools};
use hornbill_media::{Media, commands};
use hornbill_queue::{EnqueueOptions, WorkerOptions, enqueue_payload};
use hornbill_storage::LocalFs;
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

/// Generate a test file with ffmpeg.
fn generate(args: &[&str], output: &Path) {
    assert!(
        try_generate(args, output),
        "generating {}",
        output.display()
    );
}

fn try_generate(args: &[&str], output: &Path) -> bool {
    std::fs::create_dir_all(output.parent().unwrap()).unwrap();
    std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .arg(output)
        .status()
        .unwrap()
        .success()
}

struct Env {
    pool: PgPool,
    root: TempDir,
    owner: UserId,
}

impl Env {
    async fn new(pool: PgPool) -> Self {
        let owner = hornbill_db::users::upsert_dev_user(&pool).await.unwrap();
        Self {
            pool,
            root: tempfile::tempdir().unwrap(),
            owner,
        }
    }

    /// Register an asset whose original is at `rel` under the root.
    async fn asset(&self, rel: &str, kind: AssetKind, mime: &str) -> AssetId {
        let size = std::fs::metadata(self.root.path().join(rel)).unwrap().len();
        // Any unique 64-hex string will do for the checksum here.
        let checksum = format!(
            "{:0>64}",
            AssetId::generate().as_uuid().simple().to_string()
        );
        assets::insert(
            &self.pool,
            &NewAsset {
                id: AssetId::generate(),
                owner_id: self.owner,
                checksum: &checksum,
                original_path: rel,
                original_filename: rel.rsplit('/').next().unwrap(),
                mime,
                kind,
                size_bytes: i64::try_from(size).unwrap(),
            },
        )
        .await
        .unwrap()
        .unwrap()
    }

    /// Enqueue a probe and run the worker until every job has finished.
    async fn process(&self, asset_id: AssetId) {
        let mut conn = self.pool.acquire().await.unwrap();
        enqueue_payload(
            &mut conn,
            &MediaProbe { asset_id },
            &EnqueueOptions::for_kind(JobKind::MediaProbe),
        )
        .await
        .unwrap();
        drop(conn);

        let media = Media {
            storage: LocalFs::new(self.root.path()),
            tools: Tools::default(),
        };
        let worker = hornbill_media::worker(self.pool.clone(), "test-media", media).with_options(
            WorkerOptions {
                poll_interval: Duration::from_millis(50),
                ..WorkerOptions::default()
            },
        );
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
        .expect("jobs finished in time");
        shutdown.cancel();
        running.await.unwrap().unwrap();
    }

    async fn jobs(&self) -> Vec<(String, String)> {
        sqlx::query_as("SELECT kind, status::text FROM jobs ORDER BY kind")
            .fetch_all(&self.pool)
            .await
            .unwrap()
    }
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn probe_job_for_deleted_asset_is_a_noop(pool: PgPool) {
    let env = Env::new(pool).await;
    env.process(AssetId::generate()).await;
    assert_eq!(
        env.jobs().await,
        [("media.probe".into(), "succeeded".into())]
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn phone_video_gets_metadata_thumbnail_proxy_and_waveform(pool: PgPool) {
    if !ffmpeg_available() {
        return;
    }
    let env = Env::new(pool).await;
    // A 2 s landscape-encoded clip with a 90° display rotation: what phones
    // record when held upright.
    let raw = env.root.path().join("raw.mp4");
    generate(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1280x720:rate=30",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440",
            "-t",
            "2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ],
        &raw,
    );
    let rotated = env.root.path().join("library/u/ab/clip.mov");
    // `-display_rotation` needs ffmpeg >= 7; older versions (e.g. Ubuntu's 6.1
    // in CI) write the legacy `rotate` tag instead. Both mean "display at 90°".
    let raw = raw.to_str().unwrap();
    if !try_generate(
        &["-display_rotation:v:0", "90", "-i", raw, "-c", "copy"],
        &rotated,
    ) {
        generate(
            &["-i", raw, "-c", "copy", "-metadata:s:v:0", "rotate=90"],
            &rotated,
        );
    }
    let asset_id = env
        .asset("library/u/ab/clip.mov", AssetKind::Video, "video/quicktime")
        .await;

    env.process(asset_id).await;

    let asset = assets::get_by_id(&env.pool, asset_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(asset.status, AssetStatus::Ready, "{:?}", asset.error);
    assert_eq!(
        (asset.width, asset.height),
        (Some(720), Some(1280)),
        "portrait display size"
    );
    assert_eq!((asset.fps_num, asset.fps_den), (Some(30), Some(1)));
    assert_eq!(asset.codec.as_deref(), Some("h264"));
    assert_eq!(asset.has_audio, Some(true));
    assert!((1900..=2100).contains(&asset.duration_ms.unwrap()));

    assert_eq!(
        env.jobs().await,
        [
            ("media.probe".into(), "succeeded".into()),
            ("media.proxy".into(), "succeeded".into()),
            ("media.thumbnail".into(), "succeeded".into()),
            ("media.waveform".into(), "succeeded".into()),
        ]
    );

    let files = assets::files(&env.pool, asset_id).await.unwrap();
    let kinds: Vec<_> = files.iter().map(|f| f.kind.as_str()).collect();
    assert_eq!(kinds, ["proxy", "thumbnail", "waveform"]);
    for file in &files {
        assert!(
            env.root.path().join(&file.path).exists(),
            "{} missing",
            file.path
        );
        assert!(file.path.starts_with(&format!("derived/{asset_id}/")));
    }
    let proxy = &files[0];
    assert_eq!(
        (proxy.mime.as_str(), proxy.height),
        ("video/mp4", Some(720)),
        "portrait proxy capped at 720 tall"
    );
    let thumbnail = &files[1];
    assert_eq!(
        (thumbnail.mime.as_str(), thumbnail.height),
        ("image/jpeg", Some(360))
    );

    let waveform: serde_json::Value =
        serde_json::from_slice(&std::fs::read(env.root.path().join(&files[2].path)).unwrap())
            .unwrap();
    assert_eq!(waveform["version"], 2);
    let peaks = waveform["length"].as_u64().unwrap();
    assert!(
        (95..=105).contains(&peaks),
        "≈50 peaks/s for 2 s, got {peaks}"
    );
    assert!(
        waveform["data"]
            .as_array()
            .unwrap()
            .iter()
            // lavfi's sine defaults to amplitude 1/8 (≈4096), i.e. ≈16 in 8-bit.
            .any(|v| v.as_i64().unwrap().abs() >= 12),
        "the sine tone is audible"
    );

    // No temp files left behind.
    let leftovers: Vec<_> = std::fs::read_dir(env.root.path().join(format!("derived/{asset_id}")))
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn image_gets_only_a_thumbnail(pool: PgPool) {
    if !ffmpeg_available() {
        return;
    }
    let env = Env::new(pool).await;
    generate(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1600x1200",
            "-frames:v",
            "1",
        ],
        &env.root.path().join("library/u/cd/photo.jpg"),
    );
    let asset_id = env
        .asset("library/u/cd/photo.jpg", AssetKind::Image, "image/jpeg")
        .await;

    env.process(asset_id).await;

    let asset = assets::get_by_id(&env.pool, asset_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(asset.status, AssetStatus::Ready);
    assert_eq!(
        (asset.width, asset.height, asset.duration_ms),
        (Some(1600), Some(1200), None)
    );
    let files = assets::files(&env.pool, asset_id).await.unwrap();
    assert_eq!(
        files.iter().map(|f| f.kind.as_str()).collect::<Vec<_>>(),
        ["thumbnail"]
    );
    assert_eq!((files[0].width, files[0].height), (Some(480), Some(360)));
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn audio_gets_only_a_waveform(pool: PgPool) {
    if !ffmpeg_available() {
        return;
    }
    let env = Env::new(pool).await;
    generate(
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:duration=3",
            "-c:a",
            "libmp3lame",
        ],
        &env.root.path().join("library/u/ef/voice.mp3"),
    );
    let asset_id = env
        .asset("library/u/ef/voice.mp3", AssetKind::Audio, "audio/mpeg")
        .await;

    env.process(asset_id).await;

    let asset = assets::get_by_id(&env.pool, asset_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(asset.status, AssetStatus::Ready);
    assert_eq!(asset.codec.as_deref(), Some("mp3"));
    let files = assets::files(&env.pool, asset_id).await.unwrap();
    assert_eq!(
        files.iter().map(|f| f.kind.as_str()).collect::<Vec<_>>(),
        ["waveform"]
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn corrupt_upload_fails_the_asset_permanently(pool: PgPool) {
    if !ffmpeg_available() {
        return;
    }
    let env = Env::new(pool).await;
    let path = env.root.path().join("library/u/00/broken.mp4");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"definitely not a video").unwrap();
    let asset_id = env
        .asset("library/u/00/broken.mp4", AssetKind::Video, "video/mp4")
        .await;

    env.process(asset_id).await;

    let asset = assets::get_by_id(&env.pool, asset_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(asset.status, AssetStatus::Failed);
    assert!(
        asset.error.as_deref().unwrap().contains("ffprobe"),
        "{:?}",
        asset.error
    );
    let (status, attempts): (String, i32) =
        sqlx::query_as("SELECT status::text, attempts FROM jobs WHERE kind = 'media.probe'")
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(
        (status.as_str(), attempts),
        ("failed", 1),
        "no retries for bad input"
    );
    assert!(assets::files(&env.pool, asset_id).await.unwrap().is_empty());
}

#[tokio::test]
async fn missing_binary_and_timeouts_are_retryable_errors() {
    let missing = Tools {
        ffmpeg: "/nonexistent/ffmpeg".into(),
        ffprobe: "/nonexistent/ffprobe".into(),
    };
    let cancel = CancellationToken::new();
    let err = missing
        .ffprobe(
            commands::probe(Path::new("x.mp4")),
            Duration::from_secs(5),
            &cancel,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::NotFound { .. }), "{err}");

    if !ffmpeg_available() {
        return;
    }
    // An endless source with a tiny timeout: the process is killed.
    let endless = ["-f", "lavfi", "-i", "sine", "-f", "null", "-"]
        .map(std::ffi::OsString::from)
        .to_vec();
    let err = Tools::default()
        .ffmpeg(endless.clone(), Duration::from_millis(300), &cancel, |_| {})
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::Timeout { .. }), "{err}");

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let err = Tools::default()
        .ffmpeg(endless, Duration::from_secs(30), &cancelled, |_| {})
        .await
        .unwrap_err();
    assert_eq!(err, ToolError::Cancelled);
}
