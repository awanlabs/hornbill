//! The chrome engine with a fake browser: instead of Chromium, a task plays
//! the render page over real HTTP against the real bridge, with a real render
//! token in Postgres.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hornbill_core::{ExportId, ExportPreset, ProjectId, UserId};
use hornbill_db::exports::{self, NewExport};
use hornbill_render::chrome::ChromeEngine;
use hornbill_render::chrome::browser::{Browser, BrowserProcess};
use hornbill_render::encoder::{BoxFuture, EncodeError, FrameSink};
use hornbill_render::engine::{Engine, EngineError, RenderInput};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

const PRESET: ExportPreset = ExportPreset {
    width: 16,
    height: 8,
    fps_numerator: 30,
    fps_denominator: 1,
    video_bitrate_kbps: 1000,
};

/// Minimal HTTP/1.1 client: (status, body).
async fn http(
    base: &str,
    method: &str,
    path: &str,
    secret: Option<&str>,
    body: &[u8],
) -> (u16, Vec<u8>) {
    let addr = base.trim_start_matches("http://");
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\nContent-Type: application/json\r\n",
        body.len()
    );
    if let Some(secret) = secret {
        head.push_str(&format!("x-bridge-secret: {secret}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let text = String::from_utf8_lossy(&response);
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(response.len(), |i| i + 4);
    (status, response[split..].to_vec())
}

fn fragment(url: &str) -> (String, String, String) {
    let hash = url.split_once('#').unwrap().1;
    let mut worker = String::new();
    let mut secret = String::new();
    let mut token = String::new();
    for pair in hash.split('&') {
        let (key, value) = pair.split_once('=').unwrap();
        let value = percent_decode(value);
        match key {
            "worker" => worker = value,
            "secret" => secret = value,
            "token" => token = value,
            _ => {}
        }
    }
    (worker, secret, token)
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(u8::from_str_radix(&value[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// How the fake page behaves.
#[derive(Clone, Copy)]
enum Script {
    Complete { frames: u32 },
    ShortBy { frames: u32, missing: u32 },
    ReportsError,
    Hangs,
}

struct FakeBrowser {
    script: Script,
    pool: PgPool,
    /// What the page saw: job JSON and whether its token worked mid-render.
    seen: Arc<Mutex<Option<(Value, bool, u16)>>>,
}

struct Pending;

impl BrowserProcess for Pending {
    fn exited(&mut self) -> BoxFuture<'_, String> {
        Box::pin(std::future::pending())
    }
}

struct ExitsImmediately;

impl BrowserProcess for ExitsImmediately {
    fn exited(&mut self) -> BoxFuture<'_, String> {
        Box::pin(async { "exit status: 1\nGPU process crashed".to_owned() })
    }
}

impl Browser for FakeBrowser {
    fn open(&self, url: &str, _profile: &Path) -> Result<Box<dyn BrowserProcess>, String> {
        let (worker, secret, token) = fragment(url);
        let script = self.script;
        let pool = self.pool.clone();
        let seen = self.seen.clone();
        tokio::spawn(async move {
            let (no_secret, _) = http(&worker, "GET", "/job", None, b"").await;
            let (_, job) = http(&worker, "GET", "/job", Some(&secret), b"").await;
            let job: Value = serde_json::from_slice(&job).unwrap();
            let token_works = hornbill_db::render_tokens::find_owner(&pool, &token)
                .await
                .unwrap()
                .is_some();
            *seen.lock().unwrap() = Some((job, token_works, no_secret));
            let frame = vec![7_u8; PRESET.rgba_frame_bytes()];
            match script {
                Script::Complete { frames } | Script::ShortBy { frames, .. } => {
                    let missing = if let Script::ShortBy { missing, .. } = script {
                        missing
                    } else {
                        0
                    };
                    let start = json!({ "frameCount": frames }).to_string();
                    http(&worker, "POST", "/start", Some(&secret), start.as_bytes()).await;
                    http(
                        &worker,
                        "POST",
                        "/audio",
                        Some(&secret),
                        b"RIFF....WAVEfake",
                    )
                    .await;
                    for _ in 0..frames - missing {
                        let (status, _) =
                            http(&worker, "POST", "/frame", Some(&secret), &frame).await;
                        assert_eq!(status, 204);
                    }
                    http(&worker, "POST", "/done", Some(&secret), b"").await;
                }
                Script::ReportsError => {
                    let body = json!({ "message": "media failed to load" }).to_string();
                    http(&worker, "POST", "/error", Some(&secret), body.as_bytes()).await;
                }
                Script::Hangs => {}
            }
        });
        Ok(Box::new(Pending))
    }
}

struct CrashingBrowser;

impl Browser for CrashingBrowser {
    fn open(&self, _url: &str, _profile: &Path) -> Result<Box<dyn BrowserProcess>, String> {
        Ok(Box::new(ExitsImmediately))
    }
}

#[derive(Default)]
struct CountingSink {
    frames: usize,
}

impl FrameSink for CountingSink {
    fn frame<'a>(&'a mut self, rgba: &'a [u8]) -> BoxFuture<'a, Result<(), EncodeError>> {
        assert_eq!(rgba.len(), PRESET.rgba_frame_bytes());
        self.frames += 1;
        Box::pin(async { Ok(()) })
    }
}

async fn export(pool: &PgPool) -> (UserId, ProjectId, ExportId) {
    let owner = hornbill_db::users::upsert_dev_user(pool).await.unwrap();
    let project = hornbill_db::projects::insert(pool, ProjectId::generate(), owner, "P")
        .await
        .unwrap()
        .unwrap()
        .id;
    let id = ExportId::generate();
    exports::insert(
        pool,
        &NewExport {
            id,
            owner_id: owner,
            project_id: project,
            project_version: 1,
            document: &json!({ "metadata": { "name": "P" } }),
            preset: PRESET,
            engine: None,
            encoder: None,
        },
    )
    .await
    .unwrap();
    (owner, project, id)
}

async fn run(
    pool: &PgPool,
    browser: Arc<dyn Browser>,
    stall: Duration,
) -> (Result<Option<std::path::PathBuf>, EngineError>, usize, f32) {
    let (owner, project, id) = export(pool).await;
    let engine = ChromeEngine {
        pool: pool.clone(),
        browser,
        web_url: "http://web.test:3000".into(),
        stall_timeout: stall,
        token_ttl: Duration::from_secs(600),
    };
    let document = json!({ "metadata": { "name": "P" } });
    let cancel = CancellationToken::new();
    let progress = Arc::new(Mutex::new(0.0_f32));
    let report = {
        let progress = progress.clone();
        move |p: f32| *progress.lock().unwrap() = p
    };
    let mut sink = CountingSink::default();
    let result = engine
        .render(
            RenderInput {
                export_id: id,
                project_id: project,
                owner_id: owner,
                document: &document,
                preset: &PRESET,
                cancel: &cancel,
                progress: &report,
            },
            &mut sink,
        )
        .await
        .map(|output| output.audio);
    let progress = *progress.lock().unwrap();
    (result, sink.frames, progress)
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn page_renders_every_frame_and_the_audio(pool: PgPool) {
    let seen = Arc::new(Mutex::new(None));
    let browser = Arc::new(FakeBrowser {
        script: Script::Complete { frames: 12 },
        pool: pool.clone(),
        seen: seen.clone(),
    });
    let (result, frames, progress) = run(&pool, browser, Duration::from_secs(30)).await;

    let audio = result.unwrap().expect("audio mix returned");
    assert_eq!(frames, 12);
    assert!((progress - 1.0).abs() < f32::EPSILON);
    assert_eq!(std::fs::read(&audio).unwrap(), b"RIFF....WAVEfake");
    std::fs::remove_file(audio).unwrap();

    let (job, token_worked, no_secret_status) = seen.lock().unwrap().clone().unwrap();
    assert_eq!(job["preset"]["width"], 16);
    assert_eq!(job["document"]["metadata"]["name"], "P");
    assert!(token_worked, "the render token is valid while rendering");
    assert_eq!(no_secret_status, 403, "the bridge needs the secret");

    let tokens: i64 = sqlx::query_scalar("SELECT count(*) FROM render_tokens")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(tokens, 0, "tokens are revoked afterwards");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn missing_frames_fail_the_render(pool: PgPool) {
    let browser = Arc::new(FakeBrowser {
        script: Script::ShortBy {
            frames: 5,
            missing: 2,
        },
        pool: pool.clone(),
        seen: Arc::new(Mutex::new(None)),
    });
    let (result, _, _) = run(&pool, browser, Duration::from_secs(30)).await;
    let err = result.unwrap_err();
    assert!(err.to_string().contains("3 of 5 frames"), "{err}");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn page_errors_are_reported(pool: PgPool) {
    let browser = Arc::new(FakeBrowser {
        script: Script::ReportsError,
        pool: pool.clone(),
        seen: Arc::new(Mutex::new(None)),
    });
    let (result, _, _) = run(&pool, browser, Duration::from_secs(30)).await;
    let err = result.unwrap_err();
    assert!(err.to_string().contains("media failed to load"), "{err}");
    assert!(!err.is_retryable(), "the page didn't mark it retryable");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn a_stuck_page_times_out(pool: PgPool) {
    let browser = Arc::new(FakeBrowser {
        script: Script::Hangs,
        pool: pool.clone(),
        seen: Arc::new(Mutex::new(None)),
    });
    let (result, _, _) = run(&pool, browser, Duration::from_millis(500)).await;
    assert!(result.unwrap_err().to_string().contains("sent nothing"));
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn a_crashed_browser_fails_with_its_output(pool: PgPool) {
    let (result, _, _) = run(&pool, Arc::new(CrashingBrowser), Duration::from_secs(30)).await;
    let err = result.unwrap_err();
    assert!(err.to_string().contains("GPU process crashed"), "{err}");
}
