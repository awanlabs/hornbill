//! HTTP-level tests: real router, real Postgres (a fresh database per test).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hornbill_server::{AppState, Auth, app};
use hornbill_storage::LocalFs;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

const FIXTURE: &str =
    include_str!("../../crates/hornbill-timeline/tests/fixtures/project-v31.json");

async fn dev_app(pool: PgPool) -> Router {
    let user = hornbill_db::users::upsert_dev_user(&pool).await.unwrap();
    app(AppState::new(
        pool,
        LocalFs::new(std::env::temp_dir()),
        Auth::Dev(user),
    ))
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Option<String>, Value) {
    let mut request = Request::builder().method(method).uri(uri);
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
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|value| value.to_str().unwrap().to_owned());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()))
    };
    (status, content_type, json)
}

fn document_for(project_id: &str, name: &str) -> Value {
    let mut doc: Value = serde_json::from_str(FIXTURE).unwrap();
    doc["metadata"]["id"] = project_id.into();
    doc["metadata"]["name"] = name.into();
    doc
}

async fn create(app: &Router, name: &str) -> String {
    let (status, _, body) = send(app, "POST", "/api/projects", Some(json!({ "name": name }))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body["id"].as_str().unwrap().to_owned()
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn health_reports_database_and_queue(pool: PgPool) {
    let app = dev_app(pool).await;
    let (status, _, body) = send(&app, "GET", "/api/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["database"], "up");
    assert_eq!(body["queue"]["depth"], 0);
    assert_eq!(body["gpu"], "unknown", "no render worker registered");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn projects_require_sign_in_with_local_accounts(pool: PgPool) {
    let app = app(AppState::new(
        pool,
        LocalFs::new(std::env::temp_dir()),
        Auth::Local,
    ));
    let (status, content_type, body) = send(&app, "GET", "/api/projects", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(content_type.as_deref(), Some("application/problem+json"));
    assert_eq!(body["code"], "unauthorized");
    // Health stays public.
    assert_eq!(
        send(&app, "GET", "/api/health", None).await.0,
        StatusCode::OK
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn create_save_and_load_a_project(pool: PgPool) {
    let app = dev_app(pool).await;
    let id = create(&app, "  Draft  ").await;

    let (status, _, detail) = send(&app, "GET", &format!("/api/projects/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["project"]["name"], "Draft", "name is trimmed");
    assert_eq!(detail["project"]["version"], 0);
    assert_eq!(detail["document"], Value::Null);

    let doc = document_for(&id, "Family trip");
    let (status, _, saved) = send(
        &app,
        "PUT",
        &format!("/api/projects/{id}/document"),
        Some(json!({ "baseVersion": 0, "document": doc })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["version"], 1);

    let (_, _, detail) = send(&app, "GET", &format!("/api/projects/{id}"), None).await;
    assert_eq!(detail["project"]["version"], 1);
    assert_eq!(
        detail["project"]["name"], "Family trip",
        "listing name follows the document"
    );
    assert_eq!(
        detail["project"]["fps"],
        json!({ "numerator": 30000, "denominator": 1001 })
    );
    assert_eq!(
        detail["project"]["canvasSize"],
        json!({ "width": 1920, "height": 1080 })
    );
    assert_eq!(detail["project"]["durationTicks"], 1_200_000);
    assert_eq!(
        detail["document"]["futureEditorField"], doc["futureEditorField"],
        "unknown editor fields survive a save"
    );

    let (_, _, list) = send(&app, "GET", "/api/projects", None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn stale_saves_conflict(pool: PgPool) {
    let app = dev_app(pool).await;
    let id = create(&app, "Shared").await;
    let uri = format!("/api/projects/{id}/document");
    let body = json!({ "baseVersion": 0, "document": document_for(&id, "Shared") });

    assert_eq!(
        send(&app, "PUT", &uri, Some(body.clone())).await.0,
        StatusCode::OK
    );
    let (status, _, problem) = send(&app, "PUT", &uri, Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(problem["code"], "version_conflict");
    assert_eq!(problem["currentVersion"], 1);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn invalid_documents_are_rejected_with_issues(pool: PgPool) {
    let app = dev_app(pool).await;
    let id = create(&app, "Bad").await;
    let uri = format!("/api/projects/{id}/document");

    // Breaks an invariant: 422 with issue paths.
    let mut doc = document_for(&id, "Bad");
    doc["currentSceneId"] = "nope".into();
    let (status, _, problem) = send(
        &app,
        "PUT",
        &uri,
        Some(json!({ "baseVersion": 0, "document": doc })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(problem["issues"][0]["path"], "/currentSceneId");

    // Belongs to another project.
    let doc = document_for("someone-else", "Bad");
    let (status, _, problem) = send(
        &app,
        "PUT",
        &uri,
        Some(json!({ "baseVersion": 0, "document": doc })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(problem["issues"][0]["path"], "/document/metadata/id");

    // Wrong shape: 422. Not JSON: 400.
    let (status, _, _) = send(
        &app,
        "PUT",
        &uri,
        Some(json!({ "baseVersion": 0, "document": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let request = Request::put(&uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{not json"))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(request).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );

    // Nothing was saved.
    let (_, _, detail) = send(&app, "GET", &format!("/api/projects/{id}"), None).await;
    assert_eq!(detail["project"]["version"], 0);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn unknown_and_malformed_ids(pool: PgPool) {
    let app = dev_app(pool).await;
    let missing = hornbill_core::ProjectId::generate();
    let (status, _, problem) = send(&app, "GET", &format!("/api/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(problem["code"], "not_found");

    let (status, _, _) = send(&app, "GET", "/api/projects/not-a-uuid", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _, problem) = send(
        &app,
        "POST",
        "/api/projects",
        Some(json!({ "name": "   " })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(problem["issues"][0]["path"], "/name");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn serves_the_spec_and_docs(pool: PgPool) {
    let app = dev_app(pool).await;
    let (status, _, spec) = send(&app, "GET", "/api/openapi.json", None).await;
    assert_eq!(status, StatusCode::OK);
    for path in [
        "/api/health",
        "/api/projects",
        "/api/projects/{id}",
        "/api/projects/{id}/document",
    ] {
        assert!(spec["paths"].get(path).is_some(), "spec is missing {path}");
    }
    assert!(
        spec["components"]["schemas"]
            .get("ProjectDocument")
            .is_some()
    );
    let (status, content_type, _) = send(&app, "GET", "/api/docs", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(content_type.unwrap().starts_with("text/html"));
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn create_with_client_id_and_first_document(pool: PgPool) {
    let app = dev_app(pool).await;
    // The editor's own ids are random UUIDs (v4); the server accepts them.
    let id = "6f1c2b8e-4d3a-4b7e-9f10-2a3b4c5d6e7f";
    let mut doc = document_for(id, "Imported");
    doc["metadata"]["thumbnail"] = "data:image/png;base64,AAAA".into();

    let (status, _, project) = send(
        &app,
        "POST",
        "/api/projects",
        Some(json!({ "id": id, "name": "ignored, the document wins", "document": doc })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    assert_eq!(project["id"], id);
    assert_eq!(project["version"], 1, "first document saved as version 1");
    assert_eq!(project["name"], "Imported");
    assert_eq!(project["thumbnail"], "data:image/png;base64,AAAA");

    let (_, _, list) = send(&app, "GET", "/api/projects", None).await;
    assert_eq!(list[0]["thumbnail"], "data:image/png;base64,AAAA");

    // Saving continues from version 1.
    let (status, _, saved) = send(
        &app,
        "PUT",
        &format!("/api/projects/{id}/document"),
        Some(json!({ "baseVersion": 1, "document": doc })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["version"], 2);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn create_rejects_taken_ids_and_mismatched_documents(pool: PgPool) {
    let app = dev_app(pool).await;
    let id = "6f1c2b8e-4d3a-4b7e-9f10-2a3b4c5d6e7f";
    let body = json!({ "id": id, "name": "First" });
    assert_eq!(
        send(&app, "POST", "/api/projects", Some(body.clone()))
            .await
            .0,
        StatusCode::CREATED
    );

    let (status, _, problem) = send(&app, "POST", "/api/projects", Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(problem["code"], "already_exists");

    // A document must belong to the project being created; nothing is created otherwise.
    let other = "0b9a8c7d-6e5f-4a3b-8c2d-1e0f9a8b7c6d";
    let (status, _, problem) = send(
        &app,
        "POST",
        "/api/projects",
        Some(json!({ "id": other, "name": "x", "document": document_for(id, "x") })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(problem["issues"][0]["path"], "/document/metadata/id");
    let (status, _, _) = send(&app, "GET", &format!("/api/projects/{other}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn delete_project(pool: PgPool) {
    let app = dev_app(pool).await;
    let id = create(&app, "Temporary").await;
    let uri = format!("/api/projects/{id}");

    let (status, _, body) = send(&app, "DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(body, Value::Null);
    assert_eq!(send(&app, "GET", &uri, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        send(&app, "DELETE", &uri, None).await.0,
        StatusCode::NOT_FOUND
    );
}
