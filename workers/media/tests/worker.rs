//! End to end: enqueue a probe job, run the real worker, see it succeed.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use std::time::Duration;

use hornbill_core::payloads::MediaProbe;
use hornbill_core::{AssetId, JobId, JobStatus};
use hornbill_queue::{EnqueueOptions, WorkerOptions, enqueue_payload};
use hornbill_storage::LocalFs;
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn media_worker_completes_probe_jobs(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let job_id = enqueue_payload(
        &mut conn,
        &MediaProbe {
            asset_id: AssetId::generate(),
        },
        &EnqueueOptions::default(),
    )
    .await
    .unwrap();
    drop(conn);

    let storage = LocalFs::new(std::env::temp_dir());
    let worker =
        hornbill_media::worker(pool.clone(), "test-media", storage).with_options(WorkerOptions {
            poll_interval: Duration::from_millis(50),
            ..WorkerOptions::default()
        });
    let shutdown = CancellationToken::new();
    let running = tokio::spawn(worker.run(shutdown.clone()));

    let status = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let status = job_status(&pool, job_id).await;
            if status != JobStatus::Queued && status != JobStatus::Running {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("job finished in time");

    shutdown.cancel();
    running.await.unwrap().unwrap();
    assert_eq!(status, JobStatus::Succeeded);
}

async fn job_status(pool: &PgPool, id: JobId) -> JobStatus {
    sqlx::query_scalar("SELECT status FROM jobs WHERE id = $1")
        .bind(id.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn probe_marks_the_asset_ready(pool: PgPool) {
    use hornbill_core::{AssetKind, AssetStatus};
    use hornbill_db::assets::{self, NewAsset};

    let owner = hornbill_db::users::upsert_dev_user(&pool).await.unwrap();
    let asset_id = assets::insert(
        &pool,
        &NewAsset {
            id: AssetId::generate(),
            owner_id: owner,
            checksum: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            original_path: "library/u/9f/x.mp4",
            original_filename: "x.mp4",
            mime: "video/mp4",
            kind: AssetKind::Video,
            size_bytes: 10,
        },
    )
    .await
    .unwrap()
    .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let job_id = enqueue_payload(
        &mut conn,
        &MediaProbe { asset_id },
        &EnqueueOptions::default(),
    )
    .await
    .unwrap();
    drop(conn);

    let worker = hornbill_media::worker(
        pool.clone(),
        "test-media",
        LocalFs::new(std::env::temp_dir()),
    )
    .with_options(WorkerOptions {
        poll_interval: Duration::from_millis(50),
        ..WorkerOptions::default()
    });
    let shutdown = CancellationToken::new();
    let running = tokio::spawn(worker.run(shutdown.clone()));
    tokio::time::timeout(Duration::from_secs(10), async {
        while job_status(&pool, job_id).await != JobStatus::Succeeded {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("probe finished");
    shutdown.cancel();
    running.await.unwrap().unwrap();

    let asset = assets::get(&pool, owner, asset_id).await.unwrap().unwrap();
    assert_eq!(asset.status, AssetStatus::Ready);
}
