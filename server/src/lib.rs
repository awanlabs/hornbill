//! The Hornbill HTTP API.
//!
//! Code-first OpenAPI: handlers and DTOs carry `utoipa` annotations, and
//! [`openapi`] produces the spec committed at `open-api/hornbill-openapi.json`
//! (regenerate with `open-api/bin/generate.sh`). Every client SDK is generated
//! from that file.
//!
//! Layout: `routes/*` (HTTP: extract, validate, map errors) → `hornbill-db` /
//! `hornbill-queue` (data). Handlers stay thin; logic shared with workers
//! lives in `crates/`.

use axum::Router;
use axum::middleware;
use axum::routing::get;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::trace::TraceLayer;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_scalar::{Scalar, Servable};

pub mod auth;
pub mod error;
pub mod extract;
pub mod routes;
pub mod state;
pub mod upload_registry;

pub use state::{AppState, Auth};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Hornbill API",
        description = "API for Hornbill, a self-hosted video editor. Generated from the server code; do not edit by hand.",
        license(name = "Apache-2.0", identifier = "Apache-2.0"),
    ),
    // Types used only as path parameters are not collected automatically.
    components(schemas(hornbill_core::UploadId)),
    modifiers(&SecuritySchemes),
    // Every endpoint needs a session cookie or an API key unless it says
    // otherwise (`security(())`).
    security(("session" = []), ("apiKey" = [])),
    tags(
        (name = "auth", description = "Sign-in, sessions and first-run setup"),
        (name = "api-keys", description = "API keys for scripts, mobile and MCP clients"),
        (name = "admin", description = "User management (admins only)"),
        (name = "exports", description = "Server-side export (render on a GPU worker)"),
        (name = "transcriptions", description = "Server-side speech-to-text for captions"),
        (name = "server", description = "Server status"),
        (name = "projects", description = "Projects and their timeline documents"),
        (name = "uploads", description = "Resumable uploads (tus 1.0.0)"),
        (name = "assets", description = "Uploaded media"),
    )
)]
struct ApiDoc;

struct SecuritySchemes;

impl Modify for SecuritySchemes {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "session",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::with_description(
                auth::cookie::SESSION_COOKIE,
                "Browser session, set by /api/auth/login or /api/auth/setup",
            ))),
        );
        components.add_security_scheme(
            "apiKey",
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
                auth::API_KEY_HEADER,
                "API key created under /api/api-keys",
            ))),
        );
    }
}

fn api_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::with_openapi(ApiDoc::openapi()).nest(
        "/api",
        OpenApiRouter::new()
            .merge(routes::health::router())
            .merge(routes::auth::router())
            .merge(routes::api_keys::router())
            .merge(routes::admin_users::router())
            .merge(routes::projects::router())
            .merge(routes::project_media::router())
            .merge(routes::uploads::router())
            .merge(routes::assets::router())
            .merge(routes::exports::router())
            .merge(routes::transcriptions::router()),
    )
}

/// The OpenAPI document. Needs no database or config.
#[must_use]
pub fn openapi() -> utoipa::openapi::OpenApi {
    api_router().split_for_parts().1
}

/// The full application: API routes, `/api/openapi.json`, docs UI at
/// `/api/docs`, and request tracing.
pub fn app(state: AppState) -> Router {
    let (router, api) = api_router().split_for_parts();
    let spec = api.clone();
    router
        .route(
            "/api/openapi.json",
            get(move || {
                let spec = spec.clone();
                async move { axum::Json(spec) }
            }),
        )
        .merge(Scalar::with_url("/api/docs", api))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::csrf_guard,
        ))
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(TraceLayer::new_for_http())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .with_state(state)
}
