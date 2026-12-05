# workers/media — `hornbill-media`

CPU media work, run with `HORNBILL_ROLE=media`.

| Job kind | Status | Does |
|---|---|---|
| `media.probe` | stub | Read container, codec, duration, dimensions of an upload |
| `media.proxy` | planned | 540p/720p edit proxy (preview and editing use proxies; only the final render uses originals) |
| `media.thumbnail` | planned | Poster frame, filmstrip, waveform |

Handlers live in `src/lib.rs` and implement `hornbill_queue::JobHandler`. Payload
types are shared with the enqueuer in `hornbill_core::payloads`.

Media tools are invoked as processes (`ffprobe`/`ffmpeg` via `tokio::process`),
not through ffmpeg binding crates.

```bash
DATABASE_URL=postgres://hornbill:hornbill@localhost:5432/hornbill cargo run -p hornbill-media
cargo test -p hornbill-media   # end-to-end: enqueue → worker → succeeded
```
