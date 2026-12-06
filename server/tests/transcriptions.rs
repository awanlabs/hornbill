//! Transcription API and the transcription part of /api/health.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hornbill_core::{GPU_CONCURRENCY_KEY, JobKind};
use hornbill_server::{AppState, Auth, app};
use hornbill_storage::LocalFs;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tempfile::TempDir;
use tower::ServiceExt;

struct Harness {
    app: Router,
    pool: PgPool,
    root: TempDir,
}

async fn harness(pool: PgPool) -> Harness {
    let root = tempfile::tempdir().unwrap();
    let user = hornbill_db::users::upsert_dev_user(&pool).await.unwrap();
    let app = app(AppState::new(
        pool.clone(),
        LocalFs::new(root.path()),
        Auth::Dev(user),
    ));
    Harness { app, pool, root }
}

/// A 16 kHz mono 16-bit WAV of `seconds` silence (or another sample rate).
fn wav(rate: u32, seconds: u32) -> Vec<u8> {
    let data = rate * 2 * seconds;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    out.resize(out.len() + data as usize, 0);
    out
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    content_type: Option<&str>,
    body: Vec<u8>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(content_type) = content_type {
        request = request.header(header::CONTENT_TYPE, content_type);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn stored_wavs(root: &TempDir) -> usize {
    std::fs::read_dir(root.path().join("transcriptions")).map_or(0, |dir| dir.count())
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn upload_queues_a_gpu_job_and_stores_the_audio(pool: PgPool) {
    let h = harness(pool).await;
    let (status, body) = send(
        &h.app,
        "POST",
        "/api/transcriptions?model=whisper-large-v3-turbo&language=MS&wordTimestamps=true",
        Some("audio/wav"),
        wav(16_000, 3),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "queued");
    assert_eq!(body["model"], "whisper-large-v3-turbo");
    assert_eq!(body["languageRequested"], "ms");
    assert_eq!(body["backendRequested"], Value::Null, "service default");
    assert_eq!(body["wordTimestamps"], true);
    assert!((body["audioSeconds"].as_f64().unwrap() - 3.0).abs() < 1e-6);

    let job = sqlx::query!("SELECT kind, concurrency_key, payload FROM jobs")
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(job.kind, JobKind::MlTranscribe.as_str());
    assert_eq!(
        job.concurrency_key.as_deref(),
        Some(GPU_CONCURRENCY_KEY),
        "shares the GPU slot with render"
    );
    assert_eq!(job.payload["transcription_id"], body["id"]);
    let id = body["id"].as_str().unwrap();
    assert_eq!(
        std::fs::metadata(h.root.path().join(format!("transcriptions/{id}.wav")))
            .unwrap()
            .len(),
        44 + 96_000
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn bad_uploads_are_rejected_and_leave_nothing_behind(pool: PgPool) {
    let h = harness(pool).await;
    let uri = "/api/transcriptions";
    assert_eq!(
        send(&h.app, "POST", uri, Some("audio/mpeg"), wav(16_000, 1))
            .await
            .0,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    let (status, body) = send(&h.app, "POST", uri, Some("audio/wav"), wav(44_100, 1)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body["detail"].as_str().unwrap().contains("16000"));
    assert_eq!(
        send(
            &h.app,
            "POST",
            uri,
            Some("audio/wav"),
            b"not audio".to_vec()
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        send(
            &h.app,
            "POST",
            "/api/transcriptions?model=whisper-huge",
            Some("audio/wav"),
            wav(16_000, 1)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(
            &h.app,
            "POST",
            "/api/transcriptions?language=en%3Bx",
            Some("audio/wav"),
            wav(16_000, 1)
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let missing_project = format!(
        "/api/transcriptions?projectId={}",
        hornbill_core::ProjectId::generate()
    );
    assert_eq!(
        send(
            &h.app,
            "POST",
            &missing_project,
            Some("audio/wav"),
            wav(16_000, 1)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(stored_wavs(&h.root), 0, "rejected uploads are deleted");
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs")
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(jobs, 0);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn get_list_cancel_and_delete(pool: PgPool) {
    let h = harness(pool).await;
    let (_, project) = send(
        &h.app,
        "POST",
        "/api/projects",
        Some("application/json"),
        json!({ "name": "P" }).to_string().into_bytes(),
    )
    .await;
    let project_id = project["id"].as_str().unwrap();
    let (_, created) = send(
        &h.app,
        "POST",
        &format!("/api/transcriptions?projectId={project_id}"),
        Some("audio/wav"),
        wav(16_000, 1),
    )
    .await;
    let id = created["id"].as_str().unwrap();

    let (status, got) = send(
        &h.app,
        "GET",
        &format!("/api/transcriptions/{id}"),
        None,
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["projectId"], project_id);
    let (_, listed) = send(
        &h.app,
        "GET",
        &format!("/api/transcriptions?projectId={project_id}"),
        None,
        vec![],
    )
    .await;
    assert_eq!(listed.as_array().unwrap().len(), 1);

    let (status, cancelled) = send(
        &h.app,
        "POST",
        &format!("/api/transcriptions/{id}/cancel"),
        None,
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled["status"], "cancelled");
    let job: String = sqlx::query_scalar("SELECT status::text FROM jobs")
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(job, "cancelled");
    assert_eq!(
        send(
            &h.app,
            "POST",
            &format!("/api/transcriptions/{id}/cancel"),
            None,
            vec![]
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    assert_eq!(
        send(
            &h.app,
            "DELETE",
            &format!("/api/transcriptions/{id}"),
            None,
            vec![]
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(stored_wavs(&h.root), 0, "audio removed");
    assert_eq!(
        send(
            &h.app,
            "GET",
            &format!("/api/transcriptions/{id}"),
            None,
            vec![]
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn health_reports_transcription_from_ml_workers(pool: PgPool) {
    let h = harness(pool).await;
    let (_, health) = send(&h.app, "GET", "/api/health", None, vec![]).await;
    assert_eq!(health["transcription"]["available"], false);
    assert_eq!(health["transcription"]["workers"], 0);

    let caps = json!({
        "serviceVersion": "0.1.0",
        "defaultBackend": "faster-whisper",
        "backends": [
            { "name": "faster-whisper", "available": true, "device": "cuda", "wordTimestamps": true, "experimental": false },
            { "name": "onnx", "available": true, "device": "cuda", "wordTimestamps": false, "experimental": true }
        ],
        "models": ["whisper-small", "whisper-large-v3-turbo"],
        "slot": "gpu:haziq-homelab"
    });
    hornbill_queue::report_worker(&h.pool, "ml-1", "ml", &caps)
        .await
        .unwrap();
    let (_, health) = send(&h.app, "GET", "/api/health", None, vec![]).await;
    let transcription = &health["transcription"];
    assert_eq!(transcription["available"], true);
    assert_eq!(transcription["defaultBackend"], "faster-whisper");
    assert_eq!(transcription["backends"][0]["device"], "cuda");
    assert_eq!(transcription["backends"][1]["experimental"], true);
}
