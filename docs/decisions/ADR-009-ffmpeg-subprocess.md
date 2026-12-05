# ADR-009: Media processing with the ffmpeg CLI as a subprocess

- **Status:** Accepted (2026-12-06)

## Context

The media worker needs to probe uploads, transcode edit proxies, extract
thumbnails and decode audio for waveforms. The options were Rust bindings to
libav* (`ffmpeg-next` and friends), pure-Rust decoders, or running the
`ffmpeg`/`ffprobe` command-line tools.

## Decision

Run `ffprobe` and `ffmpeg` as child processes via `tokio::process`, with:

- argument lists built by pure, unit-tested functions (`workers/media/src/commands.rs`)
- `ffprobe -print_format json` parsed into `MediaInfo` (`probe.rs`), with
  fixtures captured from real files
- a thin runner (`ffmpeg.rs`): a timeout per job, kill on cancellation
  (`kill_on_drop`), the last 4 KB of stderr kept for errors, and stdout
  streamed to a callback (proxy progress lines, waveform PCM)
- failures split by cause: the tool rejecting the input is permanent (a
  corrupt file fails the asset with a readable reason); a missing binary,
  timeout or I/O error is retryable

## Consequences

- No build-time linking to FFmpeg: no system dev headers, no version lock-in,
  and Hornbill's code stays Apache-2.0. The container image ships Debian's
  (GPL) ffmpeg package, invoked rather than linked (see NOTICE).
- The image grows by about 100 MB; the server role carries it unused (ADR-004).
  The GPU render worker will need its own NVENC-capable build anyway.
- A process per job costs a few milliseconds, which is negligible next to
  transcoding.
- We depend on the CLI's output formats. The JSON from ffprobe and the
  `-progress` key/value lines are stable, documented interfaces, and the
  parsers are tested against captured output.
