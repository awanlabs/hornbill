//! Resumable uploads (tus) and the assets API, end to end through the router,
//! with real Postgres and a temporary storage root.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hornbill_server::{AppState, Auth, app, routes::uploads::sweep_expired};
use hornbill_storage::LocalFs;
use http_body_util::BodyExt;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tempfile::TempDir;
use tower::ServiceExt;

struct Harness {
    app: Router,
    state: AppState,
    root: TempDir,
}

async fn harness(pool: PgPool) -> Harness {
    let user = hornbill_db::users::upsert_dev_user(&pool).await.unwrap();
    let root = tempfile::tempdir().unwrap();
    let state = AppState::new(pool, LocalFs::new(root.path()), Auth::Dev(user))
        .with_max_upload_bytes(10 * 1024 * 1024);
    Harness {
        app: app(state.clone()),
        state,
        root,
    }
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|v| v.to_str().unwrap())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

fn metadata(filename: &str, filetype: &str) -> String {
    format!(
        "filename {},filetype {}",
        BASE64.encode(filename),
        BASE64.encode(filetype)
    )
}

async fn create(app: &Router, length: usize, filename: &str, filetype: &str) -> Reply {
    send(
        app,
        Request::post("/api/uploads")
            .header("tus-resumable", "1.0.0")
            .header("upload-length", length.to_string())
            .header("upload-metadata", metadata(filename, filetype))
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

/// `Location` is relative to `/api/uploads` (`uploads/{id}`).
fn upload_url(created: &Reply) -> String {
    format!("/api/{}", created.header("location").unwrap())
}

async fn patch(app: &Router, url: &str, offset: usize, bytes: &[u8]) -> Reply {
    send(
        app,
        Request::patch(url)
            .header("tus-resumable", "1.0.0")
            .header("upload-offset", offset.to_string())
            .header(header::CONTENT_TYPE, "application/offset+octet-stream")
            .body(Body::from(bytes.to_vec()))
            .unwrap(),
    )
    .await
}

async fn head(app: &Router, url: &str) -> Reply {
    send(
        app,
        Request::head(url)
            .header("tus-resumable", "1.0.0")
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

/// Upload `data` in `chunk`-sized PATCHes; returns the asset id.
async fn upload(app: &Router, data: &[u8], filename: &str, filetype: &str, chunk: usize) -> String {
    let created = create(app, data.len(), filename, filetype).await;
    assert_eq!(created.status, StatusCode::CREATED);
    let url = upload_url(&created);
    let mut offset = 0;
    let mut last = None;
    for piece in data.chunks(chunk) {
        let reply = patch(app, &url, offset, piece).await;
        assert_eq!(
            reply.status,
            StatusCode::NO_CONTENT,
            "{:?}",
            String::from_utf8_lossy(&reply.body)
        );
        offset += piece.len();
        assert_eq!(
            reply.header("upload-offset"),
            Some(offset.to_string().as_str())
        );
        last = Some(reply);
    }
    last.unwrap()
        .header("hornbill-asset-id")
        .unwrap()
        .to_owned()
}

fn video_bytes(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i % 251) as u8).collect()
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn probe_jobs(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind = 'media.probe'")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn chunked_upload_creates_a_content_addressed_asset(pool: PgPool) {
    let h = harness(pool.clone()).await;
    // Bigger than axum's default 2 MB body limit, in chunks of ~1.5 MB.
    let data = video_bytes(3 * 1024 * 1024 + 123);
    let asset_id = upload(
        &h.app,
        &data,
        "Beach Trip.MOV",
        "video/quicktime",
        1_500_000,
    )
    .await;

    let detail = send(
        &h.app,
        Request::get(format!("/api/assets/{asset_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK);
    let asset = &detail.json()["asset"];
    assert_eq!(asset["filename"], "Beach Trip.MOV");
    assert_eq!(asset["kind"], "video");
    assert_eq!(asset["status"], "processing");
    assert_eq!(asset["sizeBytes"], data.len());

    // The original sits at library/{owner}/{sha[0:2]}/{sha}.mov and nothing is left staged.
    let sha = sha256_hex(&data);
    let row: (String,) = sqlx::query_as("SELECT original_path FROM assets WHERE id = $1::uuid")
        .bind(&asset_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        row.0.ends_with(&format!("/{}/{sha}.mov", &sha[..2])),
        "{}",
        row.0
    );
    assert_eq!(std::fs::read(h.root.path().join(&row.0)).unwrap(), data);
    assert_eq!(
        std::fs::read_dir(h.root.path().join("uploads"))
            .unwrap()
            .count(),
        0
    );

    assert_eq!(
        probe_jobs(&pool).await,
        1,
        "media.probe enqueued with the asset"
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn interrupted_upload_resumes_from_head_offset(pool: PgPool) {
    let h = harness(pool).await;
    let data = video_bytes(10_000);
    let created = create(&h.app, data.len(), "clip.mp4", "video/mp4").await;
    let url = upload_url(&created);

    assert_eq!(
        patch(&h.app, &url, 0, &data[..4000]).await.status,
        StatusCode::NO_CONTENT
    );
    // Client "crashes", comes back and asks where to resume.
    let status = head(&h.app, &url).await;
    assert_eq!(status.status, StatusCode::OK);
    assert_eq!(status.header("upload-offset"), Some("4000"));
    assert_eq!(status.header("upload-length"), Some("10000"));
    assert_eq!(status.header("cache-control"), Some("no-store"));
    assert_eq!(status.header("tus-resumable"), Some("1.0.0"));

    // A stale offset is refused; the correct one completes the upload.
    let stale = patch(&h.app, &url, 0, &data[..10]).await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    assert_eq!(stale.json()["code"], "offset_mismatch");
    let done = patch(&h.app, &url, 4000, &data[4000..]).await;
    assert_eq!(done.status, StatusCode::NO_CONTENT);
    let asset_id = done.header("hornbill-asset-id").unwrap().to_owned();

    // Retrying the final PATCH is idempotent, and HEAD now reports the asset.
    let retry = patch(&h.app, &url, 10_000, &[]).await;
    assert_eq!(retry.header("hornbill-asset-id"), Some(asset_id.as_str()));
    assert_eq!(
        head(&h.app, &url).await.header("hornbill-asset-id"),
        Some(asset_id.as_str())
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn identical_uploads_are_deduplicated(pool: PgPool) {
    let h = harness(pool.clone()).await;
    let data = video_bytes(50_000);
    let first = upload(&h.app, &data, "a.mp4", "video/mp4", 20_000).await;
    let second = upload(&h.app, &data, "copy of a.mp4", "video/mp4", 50_000).await;
    assert_eq!(first, second);
    assert_eq!(
        probe_jobs(&pool).await,
        1,
        "no second probe for a duplicate"
    );

    let list = send(
        &h.app,
        Request::get("/api/assets").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(list.json().as_array().unwrap().len(), 1);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn tus_protocol_errors(pool: PgPool) {
    let h = harness(pool).await;

    // OPTIONS advertises capabilities without auth headers.
    let options = send(
        &h.app,
        Request::options("/api/uploads")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(options.status, StatusCode::NO_CONTENT);
    assert_eq!(options.header("tus-version"), Some("1.0.0"));
    assert_eq!(
        options.header("tus-extension"),
        Some("creation,termination,expiration")
    );
    assert_eq!(options.header("tus-max-size"), Some("10485760"));

    // Missing Tus-Resumable → 412 (still carries Tus-Resumable).
    let no_tus = send(
        &h.app,
        Request::post("/api/uploads")
            .header("upload-length", "10")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(no_tus.status, StatusCode::PRECONDITION_FAILED);
    assert_eq!(no_tus.header("tus-resumable"), Some("1.0.0"));

    assert_eq!(
        create(&h.app, 11 * 1024 * 1024, "big.mp4", "video/mp4")
            .await
            .status,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        create(&h.app, 10, "notes.pdf", "application/pdf")
            .await
            .status,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    assert_eq!(
        create(&h.app, 0, "empty.mp4", "video/mp4").await.status,
        StatusCode::BAD_REQUEST
    );

    let created = create(&h.app, 10, "clip.mp4", "video/mp4").await;
    let url = upload_url(&created);
    // Wrong Content-Type → 415.
    let wrong_type = send(
        &h.app,
        Request::patch(&url)
            .header("tus-resumable", "1.0.0")
            .header("upload-offset", "0")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(wrong_type.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    // Body longer than Upload-Length → 400, nothing beyond the length is kept.
    assert_eq!(
        patch(&h.app, &url, 0, &[1; 11]).await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(head(&h.app, &url).await.header("upload-offset"), Some("0"));

    // Termination.
    let deleted = send(
        &h.app,
        Request::delete(&url)
            .header("tus-resumable", "1.0.0")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(head(&h.app, &url).await.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn expired_uploads_are_swept(pool: PgPool) {
    let h = harness(pool.clone()).await;
    let created = create(&h.app, 100, "clip.mp4", "video/mp4").await;
    let url = upload_url(&created);
    patch(&h.app, &url, 0, &[7; 40]).await;
    let staged_dir = h.root.path().join("uploads");
    assert_eq!(std::fs::read_dir(&staged_dir).unwrap().count(), 1);

    sqlx::query("UPDATE uploads SET expires_at = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        head(&h.app, &url).await.status,
        StatusCode::NOT_FOUND,
        "expired uploads are gone"
    );
    assert_eq!(sweep_expired(&h.state).await.unwrap(), 1);
    assert_eq!(
        std::fs::read_dir(&staged_dir).unwrap().count(),
        0,
        "staged bytes removed"
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn originals_stream_with_range_requests(pool: PgPool) {
    let h = harness(pool).await;
    let data = video_bytes(5000);
    let asset_id = upload(&h.app, &data, "Hari Raya.mp4", "video/mp4", 5000).await;
    let url = format!("/api/assets/{asset_id}/original");

    let full = send(&h.app, Request::get(&url).body(Body::empty()).unwrap()).await;
    assert_eq!(full.status, StatusCode::OK);
    assert_eq!(full.body, data);
    assert_eq!(full.header("content-type"), Some("video/mp4"));
    assert_eq!(
        full.header("content-disposition"),
        Some("inline; filename*=UTF-8''Hari%20Raya.mp4")
    );

    let part = send(
        &h.app,
        Request::get(&url)
            .header(header::RANGE, "bytes=100-199")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.body, &data[100..200]);
    assert_eq!(part.header("content-range"), Some("bytes 100-199/5000"));
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn deleting_an_asset_removes_its_bytes(pool: PgPool) {
    let h = harness(pool.clone()).await;
    let asset_id = upload(&h.app, &video_bytes(1000), "x.png", "image/png", 1000).await;
    let (path,): (String,) = sqlx::query_as("SELECT original_path FROM assets WHERE id = $1::uuid")
        .bind(&asset_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(h.root.path().join(&path).exists());

    let url = format!("/api/assets/{asset_id}");
    assert_eq!(
        send(&h.app, Request::delete(&url).body(Body::empty()).unwrap())
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert!(!h.root.path().join(&path).exists());
    assert_eq!(
        send(&h.app, Request::get(&url).body(Body::empty()).unwrap())
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn uploads_and_assets_are_owner_scoped(pool: PgPool) {
    let h = harness(pool.clone()).await;
    let asset_id = upload(&h.app, &video_bytes(100), "mine.mp4", "video/mp4", 100).await;
    let created = create(&h.app, 100, "pending.mp4", "video/mp4").await;
    let upload_path = upload_url(&created);

    // Another user (simulated by a different dev user id) sees nothing.
    let stranger = hornbill_core::UserId::generate();
    sqlx::query(
        "INSERT INTO users (id, email, display_name) VALUES ($1, 'other@hornbill.local', 'Other')",
    )
    .bind(stranger.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    let other = app(AppState::new(
        pool,
        LocalFs::new(h.root.path()),
        Auth::Dev(stranger),
    ));
    assert_eq!(
        send(
            &other,
            Request::get(format!("/api/assets/{asset_id}"))
                .body(Body::empty())
                .unwrap()
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        head(&other, &upload_path).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        patch(&other, &upload_path, 0, &[1; 10]).await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn derived_files_are_served_once_produced(pool: PgPool) {
    let h = harness(pool.clone()).await;
    let asset_id = upload(&h.app, &video_bytes(2000), "clip.mp4", "video/mp4", 2000).await;
    let url = format!("/api/assets/{asset_id}/files/thumbnail");

    // Not produced yet, and unknown kinds, are 404.
    assert_eq!(
        send(&h.app, Request::get(&url).body(Body::empty()).unwrap())
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let bogus = format!("/api/assets/{asset_id}/files/secrets");
    assert_eq!(
        send(&h.app, Request::get(&bogus).body(Body::empty()).unwrap())
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // What the media worker does when it finishes a thumbnail.
    let rel = format!("derived/{asset_id}/thumbnail.jpg");
    std::fs::create_dir_all(h.root.path().join(format!("derived/{asset_id}"))).unwrap();
    std::fs::write(h.root.path().join(&rel), b"jpeg bytes").unwrap();
    let id: hornbill_core::AssetId = asset_id.parse().unwrap();
    hornbill_db::assets::upsert_file(
        &pool,
        &hornbill_db::assets::NewAssetFile {
            asset_id: id,
            kind: "thumbnail",
            path: &rel,
            mime: "image/jpeg",
            size_bytes: 10,
            width: Some(203),
            height: Some(360),
        },
    )
    .await
    .unwrap();

    let file = send(&h.app, Request::get(&url).body(Body::empty()).unwrap()).await;
    assert_eq!(file.status, StatusCode::OK);
    assert_eq!(file.body, b"jpeg bytes");
    assert_eq!(file.header("content-type"), Some("image/jpeg"));
    let detail = send(
        &h.app,
        Request::get(format!("/api/assets/{asset_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(detail.json()["files"][0]["kind"], "thumbnail");

    // Deleting the asset removes derived files too.
    send(
        &h.app,
        Request::delete(format!("/api/assets/{asset_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(!h.root.path().join(&rel).exists());
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn projects_link_their_media_to_assets(pool: PgPool) {
    let h = harness(pool.clone()).await;
    let asset_id = upload(&h.app, &video_bytes(500), "clip.mp4", "video/mp4", 500).await;
    let created = send(
        &h.app,
        Request::post("/api/projects")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"name":"Trip"}"#))
            .unwrap(),
    )
    .await;
    let project = created.json()["id"].as_str().unwrap().to_owned();
    let media_url = |media: &str| format!("/api/projects/{project}/media/{media}");
    let link = |media: &str, asset: &str| {
        Request::put(media_url(media))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(format!(r#"{{"assetId":"{asset}"}}"#)))
            .unwrap()
    };

    assert_eq!(
        send(&h.app, link("editor-media-1", &asset_id)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(&h.app, link("editor-media-1", &asset_id)).await.status,
        StatusCode::NO_CONTENT,
        "idempotent"
    );

    let list = send(
        &h.app,
        Request::get(format!("/api/projects/{project}/media"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(list.status, StatusCode::OK);
    let entries = list.json();
    assert_eq!(entries.as_array().unwrap().len(), 1);
    assert_eq!(entries[0]["mediaId"], "editor-media-1");
    assert_eq!(entries[0]["asset"]["id"], asset_id.as_str());
    assert_eq!(entries[0]["files"], serde_json::json!([]));

    // Unknown asset → 404; bad media id → 422; unlink → 204, again → 404.
    let unknown = hornbill_core::AssetId::generate().to_string();
    assert_eq!(
        send(&h.app, link("x", &unknown)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&h.app, link(&"m".repeat(201), &asset_id)).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let unlink = || {
        Request::delete(media_url("editor-media-1"))
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(send(&h.app, unlink()).await.status, StatusCode::NO_CONTENT);
    assert_eq!(send(&h.app, unlink()).await.status, StatusCode::NOT_FOUND);
}
