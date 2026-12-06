//! Launching headless Chromium. Behind a trait so the engine is tested with a
//! fake "page" instead of a real browser.

use std::collections::VecDeque;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tracing::debug;

use crate::encoder::BoxFuture;

/// How Chromium renders WebGL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromeGl {
    /// CPU (SwiftShader). Works anywhere; slower.
    Swiftshader,
    /// The GPU through ANGLE/Vulkan.
    Gpu,
}

impl std::str::FromStr for ChromeGl {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "swiftshader" | "cpu" => Ok(Self::Swiftshader),
            "gpu" | "vulkan" => Ok(Self::Gpu),
            other => Err(format!("{other:?} (expected swiftshader or gpu)")),
        }
    }
}

/// `scheme://host[:port]` of an http(s) URL.
#[must_use]
pub fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = rest.split(['/', '#', '?']).next()?;
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// Command-line flags for a headless render.
#[must_use]
pub fn chrome_args(gl: ChromeGl, extra: &[String], user_data_dir: &Path, url: &str) -> Vec<String> {
    let mut args: Vec<String> = [
        "--headless=new",
        // Containers run without the user namespaces the sandbox needs; the
        // page is our own render page on our own origin.
        "--no-sandbox",
        "--disable-dev-shm-usage",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--disable-sync",
        "--disable-background-networking",
        "--disable-background-timer-throttling",
        "--disable-renderer-backgrounding",
        "--disable-backgrounding-occluded-windows",
        "--mute-audio",
        "--hide-scrollbars",
        "--autoplay-policy=no-user-gesture-required",
        "--window-size=1280,720",
        // Console messages on stderr (forwarded to the worker's debug log).
        "--enable-logging=stderr",
        "--v=0",
        // The page (web origin) posts frames to the worker on 127.0.0.1.
        "--disable-features=PrivateNetworkAccessSendPreflights,PrivateNetworkAccessRespectPreflightResults,BlockInsecurePrivateNetworkRequests,LocalNetworkAccessChecks",
        "--ignore-gpu-blocklist",
    ]
    .iter()
    .map(|flag| (*flag).to_owned())
    .collect();
    match gl {
        ChromeGl::Swiftshader => {
            args.push("--use-angle=swiftshader".into());
            args.push("--enable-unsafe-swiftshader".into());
        }
        ChromeGl::Gpu => {
            args.push("--use-angle=vulkan".into());
            args.push("--enable-features=Vulkan".into());
            args.push("--enable-gpu-rasterization".into());
        }
    }
    // WebCodecs (video decoding) only exists in secure contexts. Inside the
    // cluster the page is plain http://hornbill-web:3000, which isn't one
    // (only https and localhost are), so treat the web app's origin as secure.
    if let Some(origin) = origin_of(url).filter(|origin| origin.starts_with("http://")) {
        args.push(format!(
            "--unsafely-treat-insecure-origin-as-secure={origin}"
        ));
    }
    args.extend(extra.iter().cloned());
    args.push(format!("--user-data-dir={}", user_data_dir.display()));
    args.push(url.to_owned());
    args
}

/// A running browser. Dropping it stops the browser.
pub trait BrowserProcess: Send {
    /// Resolves when the browser exits on its own, with a reason.
    fn exited(&mut self) -> BoxFuture<'_, String>;
}

/// Opens the render page in a browser.
pub trait Browser: Send + Sync {
    fn open(&self, url: &str, user_data_dir: &Path) -> Result<Box<dyn BrowserProcess>, String>;
}

/// Real Chromium.
#[derive(Debug, Clone)]
pub struct Chromium {
    pub program: String,
    pub gl: ChromeGl,
    pub extra_flags: Vec<String>,
}

struct ChromiumProcess {
    child: Child,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
}

impl Browser for Chromium {
    fn open(&self, url: &str, user_data_dir: &Path) -> Result<Box<dyn BrowserProcess>, String> {
        let mut child = Command::new(&self.program)
            .args(chrome_args(self.gl, &self.extra_flags, user_data_dir, url))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| format!("could not start {}: {err}", self.program))?;
        let stderr_tail = Arc::new(Mutex::new(VecDeque::with_capacity(20)));
        if let Some(stderr) = child.stderr.take() {
            let tail = stderr_tail.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    debug!(target: "hornbill_render::chromium", "{line}");
                    let mut tail = tail
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if tail.len() == 20 {
                        tail.pop_front();
                    }
                    tail.push_back(line);
                }
            });
        }
        Ok(Box::new(ChromiumProcess { child, stderr_tail }))
    }
}

impl BrowserProcess for ChromiumProcess {
    fn exited(&mut self) -> BoxFuture<'_, String> {
        Box::pin(async move {
            let status = match self.child.wait().await {
                Ok(status) => status.to_string(),
                Err(err) => err.to_string(),
            };
            let tail = self
                .stderr_tail
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n");
            format!("{status}\n{tail}")
        })
    }
}

/// `chromium --version`, to tell whether the engine can run here.
pub async fn version(program: &str) -> Option<String> {
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        Command::new(program)
            .arg("--version")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        assert_eq!(
            origin_of("http://hornbill-web:3000/render/1#a=b").as_deref(),
            Some("http://hornbill-web:3000")
        );
        assert_eq!(
            origin_of("https://h.example?x").as_deref(),
            Some("https://h.example")
        );
        assert_eq!(origin_of("file:///x"), None);
        assert_eq!(origin_of("nonsense"), None);
    }

    #[test]
    fn args_pick_the_gl_backend_and_end_with_the_url() {
        let soft = chrome_args(
            ChromeGl::Swiftshader,
            &[],
            Path::new("/tmp/p"),
            "http://web/render/1#x",
        );
        assert!(soft.contains(&"--headless=new".to_owned()));
        assert!(soft.contains(&"--enable-unsafe-swiftshader".to_owned()));
        assert!(!soft.iter().any(|arg| arg.contains("vulkan")));
        assert_eq!(soft.last().unwrap(), "http://web/render/1#x");
        assert!(soft.contains(&"--user-data-dir=/tmp/p".to_owned()));

        let gpu = chrome_args(ChromeGl::Gpu, &["--foo".into()], Path::new("/tmp/p"), "u");
        assert!(gpu.contains(&"--use-angle=vulkan".to_owned()));
        assert!(gpu.contains(&"--foo".to_owned()));
        assert_eq!("GPU".parse::<ChromeGl>().unwrap(), ChromeGl::Gpu);

        let cluster = chrome_args(
            ChromeGl::Swiftshader,
            &[],
            Path::new("/p"),
            "http://hornbill-web:3000/render/1#worker=x",
        );
        assert!(
            cluster.contains(
                &"--unsafely-treat-insecure-origin-as-secure=http://hornbill-web:3000".to_owned()
            ),
            "WebCodecs needs a secure context: {cluster:?}"
        );
        let https = chrome_args(
            ChromeGl::Swiftshader,
            &[],
            Path::new("/p"),
            "https://h.example/render/1",
        );
        assert!(!https.iter().any(|arg| arg.starts_with("--unsafely-treat")));
        assert!("opengl".parse::<ChromeGl>().is_err());
    }
}
