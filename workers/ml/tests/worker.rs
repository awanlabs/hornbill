//! The ml worker end to end: a fake machine-learning service (axum) streams
//! scripted NDJSON; the real worker loop, slot and Postgres do the rest.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use hornbill_core::payloads::MlTranscribe;
use hornbill_core::{
    AsrBackend, AsrModel, GPU_CONCURRENCY_KEY, JobKind, ProjectId, TranscriptionId,
    TranscriptionStatus, UserId,
};
use hornbill_db::transcriptions::{self, NewTranscription};
use hornbill_ml::client::HttpSpeechService;
use hornbill_ml::handler::TranscribeHandler;
use hornbill_queue::{ConcurrencySlot, EnqueueOptions, Worker, WorkerOptions, enqueue_payload};
use hornbill_storage::LocalFs;
use sqlx::PgPool;
use tempfile::TempDir;
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy)]
enum Script {
    Success,
    ErrorEvent,
    Rejects,
    HangsAfterStart,
}

#[derive(Clone)]
struct Fake {
    script: Script,
    /// The request body the service received.
    received: Arc<Mutex<Option<Vec<u8>>>>,
}

async fn transcribe(State(fake): State<Fake>, body: Bytes) -> Response {
    *fake.received.lock().unwrap() = Some(body.to_vec());
    if let Script::Rejects = fake.script {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown model 'whisper-huge'",
        )
            .into_response();
    }
    let (mut writer, reader) = tokio::io::duplex(64 * 1024);
    let script = fake.script;
    tokio::spawn(async move {
        let started = r#"{"type":"started","backend":"faster-whisper","model":"whisper-small","duration":3.0}"#;
        writer
            .write_all(format!("{started}\n").as_bytes())
            .await
            .unwrap();
        match script {
            Script::Success => {
                for line in [
                    r#"{"type":"progress","seconds":1.5,"duration":3.0}"#,
                    r#"{"type":"heartbeat"}"#,
                    r#"{"type":"diagnostics","note":"unknown events are skipped"}"#,
                    r#"{"type":"result","backend":"faster-whisper","model":"whisper-small","language":"ms","duration":3.0,"segments":[{"start":0.0,"end":1.5,"text":"Selamat pagi.","words":[{"start":0.0,"end":0.8,"word":" Selamat","probability":0.9}]},{"start":1.6,"end":3.0,"text":"Apa khabar?","words":[]}]}"#,
                ] {
                    writer
                        .write_all(format!("{line}\n").as_bytes())
                        .await
                        .unwrap();
                }
            }
            Script::ErrorEvent => {
                let line =
                    r#"{"type":"error","message":"the model file is corrupt","retryable":false}"#;
                writer
                    .write_all(format!("{line}\n").as_bytes())
                    .await
                    .unwrap();
            }
            Script::HangsAfterStart => {
                tokio::time::sleep(Duration::from_secs(600)).await;
            }
            Script::Rejects => {}
        }
    });
    Response::builder()
        .header("content-type", "application/x-ndjson")
        .body(Body::from_stream(tokio_util::io::ReaderStream::new(reader)))
        .unwrap()
}

/// Start the fake service; returns its base URL.
async fn fake_service(script: Script) -> (String, Arc<Mutex<Option<Vec<u8>>>>) {
    let received = Arc::new(Mutex::new(None));
    let app = Router::new()
        .route("/transcribe", post(transcribe))
        .with_state(Fake {
            script,
            received: received.clone(),
        });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), received)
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

    async fn transcription(&self, max_attempts: i32) -> TranscriptionId {
        let id = TranscriptionId::generate();
        let path = format!("transcriptions/{id}.wav");
        let file = self.root.path().join(&path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"RIFF....WAVEfake audio").unwrap();
        let project =
            hornbill_db::projects::insert(&self.pool, ProjectId::generate(), self.owner, "P")
                .await
                .unwrap()
                .unwrap()
                .id;
        let mut tx = self.pool.begin().await.unwrap();
        transcriptions::insert(
            &mut *tx,
            &NewTranscription {
                id,
                owner_id: self.owner,
                project_id: Some(project),
                audio_path: &path,
                audio_seconds: 3.0,
                model: AsrModel::WhisperSmall,
                backend: None,
                language: Some("ms"),
                word_timestamps: true,
            },
        )
        .await
        .unwrap();
        let options = EnqueueOptions {
            max_attempts,
            ..EnqueueOptions::for_kind(JobKind::MlTranscribe)
        };
        let job = enqueue_payload(
            &mut tx,
            &MlTranscribe {
                transcription_id: id,
            },
            &options,
        )
        .await
        .unwrap();
        transcriptions::set_job(&mut *tx, id, job).await.unwrap();
        tx.commit().await.unwrap();
        id
    }

    fn worker(&self, service_url: &str) -> Worker {
        let handler = TranscribeHandler {
            service: Arc::new(HttpSpeechService::new(service_url).unwrap()),
            storage: LocalFs::new(self.root.path()),
        };
        Worker::new(self.pool.clone(), "test-ml")
            .with_options(WorkerOptions {
                poll_interval: Duration::from_millis(50),
                ..WorkerOptions::default()
            })
            .with_slot(ConcurrencySlot::new(GPU_CONCURRENCY_KEY, "gpu:test"))
            .register(handler)
    }

    /// Run a worker until nothing is queued or running.
    async fn run_until_idle(&self, service_url: &str) {
        let shutdown = CancellationToken::new();
        let running = tokio::spawn(self.worker(service_url).run(shutdown.clone()));
        tokio::time::timeout(Duration::from_secs(30), async {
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

    async fn get(&self, id: TranscriptionId) -> transcriptions::TranscriptionRow {
        transcriptions::get(&self.pool, self.owner, id)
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

    fn audio_exists(&self, id: TranscriptionId) -> bool {
        self.root
            .path()
            .join(format!("transcriptions/{id}.wav"))
            .exists()
    }
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn transcribes_and_stores_segments(pool: PgPool) {
    let env = Env::new(pool).await;
    let (url, received) = fake_service(Script::Success).await;
    let id = env.transcription(5).await;
    env.run_until_idle(&url).await;

    let row = env.get(id).await;
    assert_eq!(row.status, TranscriptionStatus::Ready, "{:?}", row.error);
    assert_eq!(row.backend_used, Some(AsrBackend::FasterWhisper));
    assert_eq!(row.language.as_deref(), Some("ms"));
    let segments = row.segments.unwrap().0;
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0].words[0].word, " Selamat");
    assert!(!env.audio_exists(id), "audio removed once done");
    assert_eq!(env.job_status().await, "succeeded");

    let body = String::from_utf8_lossy(&received.lock().unwrap().clone().unwrap()).into_owned();
    assert!(
        body.contains("RIFF....WAVEfake audio"),
        "the audio was sent"
    );
    assert!(body.contains(r#""model":"whisper-small""#));
    assert!(body.contains(r#""language":"ms""#));
    assert!(body.contains(r#""wordTimestamps":true"#));
    assert!(
        !body.contains(r#""backend""#),
        "no backend: the service default"
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn error_events_fail_the_transcription(pool: PgPool) {
    let env = Env::new(pool).await;
    let (url, _) = fake_service(Script::ErrorEvent).await;
    let id = env.transcription(5).await;
    env.run_until_idle(&url).await;

    let row = env.get(id).await;
    assert_eq!(row.status, TranscriptionStatus::Failed);
    assert_eq!(row.error.as_deref(), Some("the model file is corrupt"));
    assert_eq!(
        row.backend_used,
        Some(AsrBackend::FasterWhisper),
        "recorded from 'started'"
    );
    assert!(!env.audio_exists(id));
    assert_eq!(env.job_status().await, "failed", "not retryable: no retry");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn rejected_requests_fail_permanently(pool: PgPool) {
    let env = Env::new(pool).await;
    let (url, _) = fake_service(Script::Rejects).await;
    let id = env.transcription(5).await;
    env.run_until_idle(&url).await;

    let row = env.get(id).await;
    assert_eq!(row.status, TranscriptionStatus::Failed);
    assert!(row.error.unwrap().contains("422"));
    assert_eq!(env.job_status().await, "failed");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn an_unreachable_service_fails_after_the_last_attempt(pool: PgPool) {
    let env = Env::new(pool).await;
    let id = env.transcription(1).await;
    // Nothing listens on port 9.
    env.run_until_idle("http://127.0.0.1:9").await;

    let row = env.get(id).await;
    assert_eq!(row.status, TranscriptionStatus::Failed);
    assert!(row.error.unwrap().contains("unreachable"));
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn stopping_mid_transcription_puts_it_back_in_the_queue(pool: PgPool) {
    let env = Env::new(pool).await;
    let (url, _) = fake_service(Script::HangsAfterStart).await;
    let id = env.transcription(5).await;

    let shutdown = CancellationToken::new();
    let running = tokio::spawn(env.worker(&url).run(shutdown.clone()));
    tokio::time::timeout(Duration::from_secs(10), async {
        while env.get(id).await.status != TranscriptionStatus::Running {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("transcription started");
    shutdown.cancel();
    running.await.unwrap().unwrap();

    assert_eq!(
        env.get(id).await.status,
        TranscriptionStatus::Queued,
        "not stuck in running"
    );
    assert_eq!(env.job_status().await, "queued", "the job will be retried");
    assert!(env.audio_exists(id), "audio kept for the retry");
}
