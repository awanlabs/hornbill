# workers/media — `hornbill-media`

CPU media work, run with `HORNBILL_ROLE=media`. It turns an uploaded asset into
something the editor can use.

| Job | Runs for | Does |
|---|---|---|
| `media.probe` | every asset | `ffprobe` metadata: duration, display size (rotation-aware), fps, codec, audio. Marks the asset `ready` and queues the jobs below; a corrupt file makes it `failed` |
| `media.thumbnail` | video, image | JPEG poster frame, ≤360 px tall |
| `media.waveform` | video with audio, audio | Peaks at 50/s in [audiowaveform](https://github.com/bbc/audiowaveform) JSON |
| `media.proxy` | video | ≤720p H.264/AAC MP4, fixed 30-frame GOP for smooth scrubbing, faststart |

Outputs go to `derived/{asset}/` and are recorded in `asset_files`. Clients
fetch them with `GET /api/assets/{id}/files/{kind}`.

## Layout

| Module | Kind | What |
|---|---|---|
| `probe.rs` | pure | ffprobe JSON → `MediaInfo` (tests use captured fixtures in `tests/fixtures/ffprobe/`) |
| `commands.rs` | pure | ffmpeg/ffprobe argument builders |
| `progress.rs` | pure | `-progress` line parser |
| `waveform.rs` | pure | PCM → peaks accumulator |
| `ffmpeg.rs` | I/O | process runner: timeout, cancellation, stderr tail, error classification |
| `handlers.rs` | I/O | the four `JobHandler`s |

ffmpeg runs as a child process, never linked ([ADR-009](../../docs/decisions/ADR-009-ffmpeg-subprocess.md)).
`HORNBILL_FFMPEG` / `HORNBILL_FFPROBE` override the binaries (default: `$PATH`).

## Running and testing

```bash
DATABASE_URL=postgres://hornbill:hornbill@localhost:5432/hornbill cargo run -p hornbill-media
cargo test -p hornbill-media      # needs Postgres; ffmpeg tests skip without ffmpeg
HORNBILL_REQUIRE_FFMPEG=1 cargo test -p hornbill-media   # fail instead of skip (CI)
```

The end-to-end tests in `tests/worker.rs` generate their media with ffmpeg's
`lavfi` sources (a rotated phone-style clip, a photo, an mp3, a corrupt file),
so no binary fixtures are checked in.
