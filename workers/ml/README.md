# workers/ml

Server-side ML is split in two (ADR-014):

- **`machine-learning/`**: the Python inference service
  (`hornbill-machine-learning`): faster-whisper (default) or ONNX, HTTP + NDJSON.
- **`workers/ml`**: the Rust worker (coming next) that claims `ml.transcribe`
  jobs, holds the GPU slot shared with the render worker, sends audio to the
  service and stores the result.
