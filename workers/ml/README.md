# workers/ml

Server-side ML is split in two (ADR-014):

- **`machine-learning/`**: the Python inference service
  (`hornbill-machine-learning`): faster-whisper (default) or ONNX, HTTP + NDJSON.
- **`workers/ml`** (`hornbill-ml`, `HORNBILL_ROLE=ml`): the Rust worker that
  claims `ml.transcribe` jobs, holds the GPU slot shared with the render
  worker, streams the audio to the service and stores the segments.

In Kubernetes the worker runs as a **sidecar in the machine-learning pod**:
same node (so its slot `gpu:<node>` is the render worker's slot), and it
reaches the service on `127.0.0.1:3003`.

| Variable | Default | |
|---|---|---|
| `HORNBILL_ML_URL` | `http://127.0.0.1:3003` | the machine-learning service |
| `HORNBILL_NODE_NAME` | hostname | names the slot `gpu:<node>` (or `cpu:<node>` when the service has no GPU) |
| `HORNBILL_GPU_SLOT` | derived | explicit slot name |

On startup it waits for the service's `/info`, then reports its backends and
models to the `workers` table (shown in `/api/health` under `transcription`).

Failures: an `error` event or a 4xx/503 from the service fails the
transcription (retryable errors such as GPU out-of-memory are retried). An
unreachable service is retried. If the worker stops mid-job, the
transcription goes back to `queued` and the job is retried.
