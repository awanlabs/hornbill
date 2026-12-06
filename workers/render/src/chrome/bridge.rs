//! The worker's local HTTP endpoint for the render page (127.0.0.1, random
//! port, secret header):
//!
//! | Method | Path | Body |
//! |---|---|---|
//! | GET | `/job` | → `{ exportId, projectId, document, preset }` |
//! | POST | `/start` | `{ frameCount }` |
//! | POST | `/frame` | one RGBA frame (raw bytes, preset size) |
//! | POST | `/audio` | the audio mix as WAV (streamed to a file) |
//! | POST | `/done` | |
//! | POST | `/error` | `{ message, retryable }` |
//!
//! Frames go through a channel of two, so the page waits for the encoder
//! (backpressure). The page lives on the web app's origin, hence CORS.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode};
use axum::routing::{get, post};
use http_body_util::BodyExt;
use serde::Deserialize;
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tower_http::cors::{Any, CorsLayer};

pub const SECRET_HEADER: &str = "x-bridge-secret";

/// Something the page reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEvent {
    Started { frame_count: u32 },
    Audio(PathBuf),
    Done,
    Failed { message: String, retryable: bool },
}

#[derive(Clone)]
struct BridgeState {
    secret: Arc<str>,
    job: Arc<Value>,
    frames: mpsc::Sender<Bytes>,
    events: mpsc::Sender<PageEvent>,
    audio_path: Arc<PathBuf>,
}

/// A running bridge. Dropping `shutdown`'s owner (or cancelling it) stops it.
#[derive(Debug)]
pub struct Bridge {
    pub addr: SocketAddr,
    pub frames: mpsc::Receiver<Bytes>,
    pub events: mpsc::Receiver<PageEvent>,
    shutdown: CancellationToken,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

impl Bridge {
    /// Start on 127.0.0.1 with a random port. `frame_bytes` bounds `/frame`
    /// bodies; the audio WAV is written to `audio_path`.
    pub async fn start(
        secret: &str,
        job: Value,
        frame_bytes: usize,
        audio_path: PathBuf,
    ) -> std::io::Result<Self> {
        let (frames_tx, frames) = mpsc::channel(2);
        let (events_tx, events) = mpsc::channel(16);
        let state = BridgeState {
            secret: secret.into(),
            job: Arc::new(job),
            frames: frames_tx,
            events: events_tx,
            audio_path: Arc::new(audio_path),
        };
        let cors = CorsLayer::new()
            .allow_origin(Any)
            .allow_methods([Method::GET, Method::POST])
            .allow_headers([
                HeaderName::from_static(SECRET_HEADER),
                axum::http::header::CONTENT_TYPE,
            ])
            .allow_private_network(true);
        let app = Router::new()
            .route("/job", get(job_handler))
            .route("/start", post(start_handler))
            .route(
                "/frame",
                post(frame_handler).layer(DefaultBodyLimit::max(frame_bytes + 1024)),
            )
            .route(
                "/audio",
                post(audio_handler).layer(DefaultBodyLimit::disable()),
            )
            .route("/done", post(done_handler))
            .route("/error", post(error_handler))
            .layer(cors)
            .with_state(state);

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let shutdown = CancellationToken::new();
        let stop = shutdown.clone();
        tokio::spawn(async move {
            let serve = axum::serve(listener, app).with_graceful_shutdown(stop.cancelled_owned());
            if let Err(err) = serve.await {
                tracing::warn!(error = %err, "render bridge stopped with an error");
            }
        });
        Ok(Self {
            addr,
            frames,
            events,
            shutdown,
        })
    }

    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

fn authorised(state: &BridgeState, headers: &HeaderMap) -> Result<(), StatusCode> {
    match headers.get(SECRET_HEADER).and_then(|v| v.to_str().ok()) {
        Some(secret) if secret == &*state.secret => Ok(()),
        _ => Err(StatusCode::FORBIDDEN),
    }
}

async fn job_handler(
    State(state): State<BridgeState>,
    headers: HeaderMap,
) -> Result<axum::Json<Value>, StatusCode> {
    authorised(&state, &headers)?;
    Ok(axum::Json((*state.job).clone()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartBody {
    frame_count: u32,
}

async fn send_event(state: &BridgeState, event: PageEvent) -> StatusCode {
    match state.events.send(event).await {
        Ok(()) => StatusCode::NO_CONTENT,
        // The engine gave up (cancelled, failed): tell the page to stop.
        Err(_) => StatusCode::GONE,
    }
}

async fn start_handler(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<StartBody>,
) -> StatusCode {
    if let Err(status) = authorised(&state, &headers) {
        return status;
    }
    send_event(
        &state,
        PageEvent::Started {
            frame_count: body.frame_count,
        },
    )
    .await
}

async fn frame_handler(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    if let Err(status) = authorised(&state, &headers) {
        return status;
    }
    match state.frames.send(body).await {
        Ok(()) => StatusCode::NO_CONTENT,
        Err(_) => StatusCode::GONE,
    }
}

async fn audio_handler(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    body: Body,
) -> StatusCode {
    if let Err(status) = authorised(&state, &headers) {
        return status;
    }
    match write_body(&state.audio_path, body).await {
        Ok(()) => send_event(&state, PageEvent::Audio((*state.audio_path).clone())).await,
        Err(err) => {
            tracing::warn!(error = %err, "could not store the render page's audio");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

async fn write_body(path: &std::path::Path, mut body: Body) -> std::io::Result<()> {
    let mut file = tokio::fs::File::create(path).await?;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(std::io::Error::other)?;
        if let Some(data) = frame.data_ref() {
            file.write_all(data).await?;
        }
    }
    file.flush().await
}

async fn done_handler(State(state): State<BridgeState>, headers: HeaderMap) -> StatusCode {
    if let Err(status) = authorised(&state, &headers) {
        return status;
    }
    send_event(&state, PageEvent::Done).await
}

#[derive(Deserialize)]
struct ErrorBody {
    message: String,
    /// Network trouble is worth retrying; a project the renderer can't
    /// handle fails the same way every time.
    #[serde(default)]
    retryable: bool,
}

async fn error_handler(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<ErrorBody>,
) -> StatusCode {
    if let Err(status) = authorised(&state, &headers) {
        return status;
    }
    send_event(
        &state,
        PageEvent::Failed {
            message: body.message,
            retryable: body.retryable,
        },
    )
    .await
}
