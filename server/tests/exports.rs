//! Server export API and the GPU part of /api/health. Real router, real
//! Postgres, temp storage root.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use hornbill_core::{
    ExportId, GPU_CONCURRENCY_KEY, GpuInfo, JobId, JobKind, RenderCapabilities, RenderEngine,
    VideoEncoder,
};
use hornbill_queue::ConcurrencySlot;
use hornbill_server::{AppState, Auth, app};
use hornbill_storage::LocalFs;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tempfile::TempDir;
use tower::ServiceExt;

const FIXTURE: &str =
    include_str!("../../crates/hornbill-timeline/tests/fixtures/project-v31.json");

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

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
    bytes: Vec<u8>,
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
    range: Option<&str>,
) -> Reply {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(range) = range {
        request = request.header(header::RANGE, range);
    }
    let body = match body {
        Some(json) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        body,
        bytes,
    }
}

/// A project with one saved document (1920x1080 at 30000/1001 in the fixture).
async fn saved_project(app: &Router) -> String {
    let created = send(
        app,
        "POST",
        "/api/projects",
        Some(json!({ "name": "Trip" })),
        None,
    )
    .await;
    let id = created.body["id"].as_str().unwrap().to_owned();
    let mut doc: Value = serde_json::from_str(FIXTURE).unwrap();
    doc["metadata"]["id"] = id.clone().into();
    let saved = send(
        app,
        "PUT",
        &format!("/api/projects/{id}/document"),
        Some(json!({ "baseVersion": 0, "document": doc })),
        None,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    id
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn export_needs_a_saved_document(pool: PgPool) {
    let h = harness(pool).await;
    let created = send(
        &h.app,
        "POST",
        "/api/projects",
        Some(json!({ "name": "Empty" })),
        None,
    )
    .await;
    let id = created.body["id"].as_str().unwrap();
    let reply = send(
        &h.app,
        "POST",
        &format!("/api/projects/{id}/exports"),
        Some(json!({})),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let missing = send(
        &h.app,
        "POST",
        &format!("/api/projects/{}/exports", uuid_like()),
        Some(json!({})),
        None,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

fn uuid_like() -> String {
    ExportId::generate().to_string()
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn create_uses_the_canvas_and_queues_a_gpu_job(pool: PgPool) {
    let h = harness(pool).await;
    let project = saved_project(&h.app).await;

    let reply = send(
        &h.app,
        "POST",
        &format!("/api/projects/{project}/exports"),
        Some(json!({})),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let export = reply.body;
    assert_eq!(export["status"], "queued");
    assert_eq!(export["projectVersion"], 1);
    assert_eq!(export["preset"]["width"], 1920);
    assert_eq!(export["preset"]["height"], 1080);
    assert_eq!(export["preset"]["fpsNumerator"], 30000);
    assert_eq!(export["preset"]["fpsDenominator"], 1001);
    assert_eq!(export["engineRequested"], Value::Null, "worker default");

    let job = sqlx::query!(
        "SELECT kind, concurrency_key, payload FROM jobs ORDER BY created_at DESC LIMIT 1"
    )
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(job.kind, JobKind::RenderExport.as_str());
    assert_eq!(job.concurrency_key.as_deref(), Some(GPU_CONCURRENCY_KEY));
    assert_eq!(job.payload["export_id"], export["id"]);

    let listed = send(
        &h.app,
        "GET",
        &format!("/api/exports?projectId={project}"),
        None,
        None,
    )
    .await;
    assert_eq!(listed.body.as_array().unwrap().len(), 1);
    let got = send(
        &h.app,
        "GET",
        &format!("/api/exports/{}", export["id"].as_str().unwrap()),
        None,
        None,
    )
    .await;
    assert_eq!(got.status, StatusCode::OK);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn explicit_settings_are_kept_and_bad_presets_rejected(pool: PgPool) {
    let h = harness(pool).await;
    let project = saved_project(&h.app).await;
    let uri = format!("/api/projects/{project}/exports");

    let preset = json!({ "width": 1280, "height": 720, "fpsNumerator": 30, "fpsDenominator": 1, "videoBitrateKbps": 6000 });
    let reply = send(
        &h.app,
        "POST",
        &uri,
        Some(json!({ "preset": preset, "engine": "native", "encoder": "cpu" })),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["preset"]["width"], 1280);
    assert_eq!(reply.body["engineRequested"], "native");
    assert_eq!(reply.body["encoderRequested"], "cpu");

    let odd = json!({ "width": 1281, "height": 720, "fpsNumerator": 30, "fpsDenominator": 1, "videoBitrateKbps": 6000 });
    let rejected = send(&h.app, "POST", &uri, Some(json!({ "preset": odd })), None).await;
    assert_eq!(rejected.status, StatusCode::UNPROCESSABLE_ENTITY);
    let unknown_engine = send(
        &h.app,
        "POST",
        &uri,
        Some(json!({ "engine": "blender" })),
        None,
    )
    .await;
    assert_eq!(unknown_engine.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn cancel_stops_the_job_once(pool: PgPool) {
    let h = harness(pool).await;
    let project = saved_project(&h.app).await;
    let created = send(
        &h.app,
        "POST",
        &format!("/api/projects/{project}/exports"),
        Some(json!({})),
        None,
    )
    .await;
    let id = created.body["id"].as_str().unwrap();

    let cancelled = send(
        &h.app,
        "POST",
        &format!("/api/exports/{id}/cancel"),
        None,
        None,
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::OK);
    assert_eq!(cancelled.body["status"], "cancelled");
    let job_status = sqlx::query_scalar!(r#"SELECT status::text AS "s!" FROM jobs LIMIT 1"#)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(job_status, "cancelled");

    let again = send(
        &h.app,
        "POST",
        &format!("/api/exports/{id}/cancel"),
        None,
        None,
    )
    .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn ready_exports_download_with_range_and_delete_their_file(pool: PgPool) {
    let h = harness(pool).await;
    let project = saved_project(&h.app).await;
    let created = send(
        &h.app,
        "POST",
        &format!("/api/projects/{project}/exports"),
        Some(json!({})),
        None,
    )
    .await;
    let id_text = created.body["id"].as_str().unwrap().to_owned();
    let id: ExportId = id_text.parse().unwrap();

    let early = send(
        &h.app,
        "GET",
        &format!("/api/exports/{id_text}/file"),
        None,
        None,
    )
    .await;
    assert_eq!(early.status, StatusCode::CONFLICT, "not ready yet");

    // What the render worker does at the end.
    let path = hornbill_storage::export_path(id).unwrap();
    let file = h.root.path().join(path.as_str());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"0123456789").unwrap();
    hornbill_db::exports::start(&h.pool, id, RenderEngine::Chrome, VideoEncoder::Cpu)
        .await
        .unwrap();
    hornbill_db::exports::finish(&h.pool, id, path.as_str(), 10)
        .await
        .unwrap();

    let full = send(
        &h.app,
        "GET",
        &format!("/api/exports/{id_text}/file"),
        None,
        None,
    )
    .await;
    assert_eq!(full.status, StatusCode::OK);
    assert_eq!(full.headers[header::CONTENT_TYPE], "video/mp4");
    assert!(
        full.headers[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .contains("Family%20trip.mp4"),
        "named after the project"
    );
    assert_eq!(full.bytes, b"0123456789");
    let part = send(
        &h.app,
        "GET",
        &format!("/api/exports/{id_text}/file"),
        None,
        Some("bytes=2-4"),
    )
    .await;
    assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.bytes, b"234");

    let deleted = send(
        &h.app,
        "DELETE",
        &format!("/api/exports/{id_text}"),
        None,
        None,
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert!(!file.exists(), "file removed with the export");
    let gone = send(
        &h.app,
        "GET",
        &format!("/api/exports/{id_text}"),
        None,
        None,
    )
    .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn health_reports_gpu_from_render_workers(pool: PgPool) {
    let h = harness(pool).await;
    let health = send(&h.app, "GET", "/api/health", None, None).await;
    assert_eq!(health.body["gpu"], "unknown", "no render worker yet");
    assert_eq!(health.body["render"]["workers"], 0);

    let caps = RenderCapabilities {
        engines: vec![RenderEngine::Chrome],
        encoders: vec![VideoEncoder::Nvenc, VideoEncoder::Cpu],
        gpu: Some(GpuInfo {
            name: "NVIDIA GeForce GTX 1060 3GB".into(),
            memory_mb: Some(3072),
            nvenc: true,
        }),
        slot: Some("gpu:haziq-homelab".into()),
    };
    hornbill_queue::report_worker(
        &h.pool,
        "render-1",
        "render",
        &serde_json::to_value(&caps).unwrap(),
    )
    .await
    .unwrap();
    let health = send(&h.app, "GET", "/api/health", None, None).await;
    assert_eq!(health.body["gpu"], "available");
    assert_eq!(health.body["render"]["gpus"][0]["memoryMb"], 3072);
    assert_eq!(health.body["render"]["engines"], json!(["chrome"]));

    // A render job takes the slot: the GPU is busy until it finishes.
    let project = saved_project(&h.app).await;
    send(
        &h.app,
        "POST",
        &format!("/api/projects/{project}/exports"),
        Some(json!({})),
        None,
    )
    .await;
    let job = hornbill_queue::claim(
        &h.pool,
        "render-1",
        Duration::from_secs(30),
        &[JobKind::RenderExport],
        &[ConcurrencySlot::new(
            GPU_CONCURRENCY_KEY,
            "gpu:haziq-homelab",
        )],
    )
    .await
    .unwrap()
    .unwrap();
    let health = send(&h.app, "GET", "/api/health", None, None).await;
    assert_eq!(health.body["gpu"], "busy");
    assert_eq!(health.body["render"]["gpus"][0]["running"], 1);

    hornbill_queue::complete(&h.pool, job.id, "render-1")
        .await
        .unwrap();
    let _: JobId = job.id;
    let health = send(&h.app, "GET", "/api/health", None, None).await;
    assert_eq!(health.body["gpu"], "available");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn render_tokens_read_as_the_owner_but_cannot_write(pool: PgPool) {
    // Local accounts, so the token is the only credential in play.
    let root = tempfile::tempdir().unwrap();
    let owner = hornbill_db::users::create(
        &pool,
        &hornbill_db::users::NewUser {
            email: "owner@home.lan",
            display_name: "Owner",
            password_hash: "$argon2id$fake",
            is_admin: false,
        },
    )
    .await
    .unwrap()
    .unwrap()
    .id;
    let project =
        hornbill_db::projects::insert(&pool, hornbill_core::ProjectId::generate(), owner, "P")
            .await
            .unwrap()
            .unwrap()
            .id;
    let export_id = ExportId::generate();
    hornbill_db::exports::insert(
        &pool,
        &hornbill_db::exports::NewExport {
            id: export_id,
            owner_id: owner,
            project_id: project,
            project_version: 1,
            document: &json!({}),
            preset: hornbill_core::ExportPreset::default(),
            engine: None,
            encoder: None,
        },
    )
    .await
    .unwrap();
    let token = hornbill_db::render_tokens::issue(
        &pool,
        export_id,
        owner,
        chrono::Utc::now() + chrono::Duration::hours(1),
    )
    .await
    .unwrap();
    let app = app(AppState::new(
        pool.clone(),
        LocalFs::new(root.path()),
        Auth::Local,
    ));

    let request = |method: &str, uri: &str, token: &str| {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("x-render-token", token)
            .body(Body::empty())
            .unwrap()
    };
    let read = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/projects/{project}/media"),
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(
        read.status(),
        StatusCode::OK,
        "reads the owner's project media"
    );
    let write = app
        .clone()
        .oneshot(request(
            "DELETE",
            &format!("/api/projects/{project}"),
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(write.status(), StatusCode::FORBIDDEN, "read-only");
    let forged = app
        .clone()
        .oneshot(request("GET", "/api/projects", "hbr_forged"))
        .await
        .unwrap();
    assert_eq!(forged.status(), StatusCode::UNAUTHORIZED);

    hornbill_db::exports::cancel(&pool, owner, export_id)
        .await
        .unwrap();
    let after = app
        .oneshot(request("GET", "/api/projects", &token))
        .await
        .unwrap();
    assert_eq!(
        after.status(),
        StatusCode::UNAUTHORIZED,
        "dies with the export"
    );
}
