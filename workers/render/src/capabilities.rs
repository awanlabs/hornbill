//! What this machine can do: GPU (via `nvidia-smi`) and whether NVENC really
//! encodes (a tiny test encode; a GPU can be present without a usable encoder,
//! e.g. when the container runtime doesn't expose it).

use std::time::Duration;

use hornbill_core::GpuInfo;
use tokio::process::Command;
use tracing::{info, warn};

const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// Parse the first line of
/// `nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits`.
#[must_use]
pub fn parse_nvidia_smi(output: &str) -> Option<(String, Option<u32>)> {
    let line = output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let (name, memory) = match line.rsplit_once(',') {
        Some((name, memory)) => (name.trim(), memory.trim().parse().ok()),
        None => (line, None),
    };
    (!name.is_empty()).then(|| (name.to_owned(), memory))
}

async fn run(program: &str, args: &[&str]) -> Option<std::process::Output> {
    let child = Command::new(program)
        .args(args)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .output();
    match tokio::time::timeout(PROBE_TIMEOUT, child).await {
        Ok(Ok(output)) => Some(output),
        Ok(Err(_)) | Err(_) => None,
    }
}

/// The GPU, if `nvidia-smi` sees one.
pub async fn detect_gpu() -> Option<(String, Option<u32>)> {
    let output = run(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.total",
            "--format=csv,noheader,nounits",
        ],
    )
    .await?;
    if !output.status.success() {
        return None;
    }
    parse_nvidia_smi(&String::from_utf8_lossy(&output.stdout))
}

/// Encode a few blank frames with `h264_nvenc`; `true` if it works.
pub async fn nvenc_works(ffmpeg: &str) -> bool {
    let Some(output) = run(
        ffmpeg,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=256x256:d=0.2",
            "-c:v",
            "h264_nvenc",
            "-f",
            "null",
            "-",
        ],
    )
    .await
    else {
        return false;
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        warn!(stderr = %stderr.trim(), "h264_nvenc test encode failed; using the CPU encoder");
    }
    output.status.success()
}

/// GPU information for the capability report.
pub async fn detect(ffmpeg: &str) -> Option<GpuInfo> {
    let (name, memory_mb) = detect_gpu().await?;
    let nvenc = nvenc_works(ffmpeg).await;
    info!(gpu = %name, ?memory_mb, nvenc, "GPU detected");
    Some(GpuInfo {
        name,
        memory_mb,
        nvenc,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_smi() {
        assert_eq!(
            parse_nvidia_smi("NVIDIA GeForce GTX 1060 3GB, 3072\n"),
            Some(("NVIDIA GeForce GTX 1060 3GB".into(), Some(3072)))
        );
        assert_eq!(
            parse_nvidia_smi("Tesla T4, [N/A]"),
            Some(("Tesla T4".into(), None))
        );
        assert_eq!(parse_nvidia_smi("\n\n"), None);
    }
}
