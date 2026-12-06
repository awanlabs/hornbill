# ADR-014: Machine learning as an Immich-style HTTP service with pluggable backends

- **Status:** Accepted (2026-12-07)
- **Replaces:** the plan in `workers/ml/README.md` (a Python worker claiming
  jobs straight from Postgres)

## Context

Phase 3 adds server-side captions (speech-to-text), later smart editing.
ML lives in Python (faster-whisper, ONNX Runtime); everything else in Rust.
The GTX 1060 3 GB is shared with the render worker through time-slicing, with
no memory isolation. Hornbill is open source: people run it on different
hardware and have different preferences between ONNX and CTranslate2.

## Decision

- **A stateless Python HTTP service** (`machine-learning/`, image
  `hornbill-machine-learning`, plus `-cuda`), as Immich does with
  `immich-machine-learning`. It does inference only: no database, queue or
  storage.
- **The Rust side orchestrates.** A Rust worker claims `ml.transcribe`, holds
  the queue's GPU slot (ADR-012, shared with render), sends the audio to the
  service and stores the result. One implementation of queue, slots and storage.
- **Backends behind one interface** (Strategy), chosen per service
  (`HORNBILL_ML_BACKEND`) or per request:
  - `faster-whisper` (CTranslate2) is the default: segment and word timestamps,
    language detection, int8 on CPU and CUDA
  - `onnx` (ONNX Runtime via onnx-asr) is experimental. It uses the same
    `onnx-community/whisper-*` models as the browser, gives VAD segments with
    timestamps, but no word timestamps and no language detection.
- **One model registry** maps the editor's model ids (`whisper-tiny|small|
  medium|large-v3-turbo`) to each backend's weights.
- **Models load on demand and unload when idle** (Immich's TTL). On a GPU the
  default TTL is **0**, so VRAM is freed as soon as the job (and its GPU slot)
  ends; on CPU it's 300 s.
- **The Rust worker runs as a sidecar in the machine-learning pod.** It's on
  the same node, so its slot (`gpu:<node>`) is the render worker's slot, and
  it reaches the service on `127.0.0.1`. The service needs no Kubernetes
  Service and isn't reachable from the rest of the cluster.
- **Streaming responses** (NDJSON: started, progress, heartbeat, then a result
  or an error). Long transcriptions report progress, and closing the
  connection stops decoding.

## Consequences

- Verified on a laptop CPU with synthesized speech longer than 30 s. Both
  backends transcribe it with correct segment times. faster-whisper also gave
  word timestamps and detected the language. `whisper-tiny` took ~1.8 s for
  31.6 s of audio once cached.
- The ML service can run on a different machine than the API (only the Rust
  worker talks to it).
- Two Python runtimes ship in one image (CTranslate2 + ONNX Runtime): bigger,
  but either backend is one request away.
- Still to verify on the node: CTranslate2 and ONNX Runtime CUDA builds on
  Pascal (sm_61), and which models fit in 3 GB.
- A model download in progress can't be cancelled (it finishes in the
  background); decoding can.

## Alternatives considered

- **Python claims jobs from Postgres:** duplicates queue, slot and storage
  logic in a second language.
- **ONNX only (as Immich does for its models):** onnx-asr's Whisper path is
  younger than faster-whisper's long-form transcription, and lacks word
  timestamps today.
- **gRPC:** more tooling for one request type; streaming NDJSON over HTTP is
  enough and easy to test with curl.
