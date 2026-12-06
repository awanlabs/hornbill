# machine-learning — `hornbill-machine-learning`

Speech-to-text for captions, as a stateless HTTP service, modelled on
Immich's machine-learning container. The Rust `hornbill-ml` worker claims
`ml.transcribe` jobs, holds the GPU slot, and calls this service. Nothing
here touches the database or storage.

## Backends

| Backend | Runtime | Models | Status |
|---|---|---|---|
| `faster-whisper` | CTranslate2 (int8 on CPU and CUDA) | `Systran/faster-whisper-*`, large-v3-turbo | **default**; segment + word timestamps, language detection |
| `onnx` | ONNX Runtime via [onnx-asr](https://pypi.org/project/onnx-asr/) | `onnx-community/whisper-*` (the browser's models) | experimental; VAD segments with timestamps, no word timestamps, no language detection |

Models (both backends): `whisper-tiny`, `whisper-small` (default),
`whisper-medium`, `whisper-large-v3-turbo`. They download from Hugging Face on
first use into `/cache`.

## Settings

| Variable | Default | |
|---|---|---|
| `HORNBILL_ML_BACKEND` | `faster-whisper` | default backend |
| `HORNBILL_ML_DEVICE` | `auto` | `cuda` when available, else `cpu` |
| `HORNBILL_ML_COMPUTE_TYPE` | `int8` | CTranslate2 compute type (Pascal GPUs: keep int8) |
| `HORNBILL_ML_MODEL_TTL` | unset | idle seconds before unloading; unset = **0 on GPU** (free VRAM for the render worker), 300 on CPU |
| `HORNBILL_ML_PRELOAD` | empty | e.g. `faster-whisper:whisper-small` |
| `HORNBILL_ML_CACHE_DIR` | `/cache` | |
| `HORNBILL_ML_MAX_AUDIO_SECONDS` | `14400` | |
| `HORNBILL_ML_PORT` | `3003` | |

## API (internal)

- `GET /ping`
- `GET /info`: backends (available, device, word timestamps, experimental), models, loaded models
- `POST /transcribe`: multipart `audio` (16 kHz PCM WAV) + `options`
  `{"backend"?, "model"?, "language"?, "wordTimestamps"?}`. Returns
  `application/x-ndjson`:
  ```
  {"type":"started","backend":"faster-whisper","model":"whisper-small","duration":31.6}
  {"type":"progress","seconds":4.0,"duration":31.6}
  {"type":"heartbeat"}
  {"type":"result","language":"en","duration":31.6,"segments":[{"start":0.0,"end":4.0,"text":"…","words":[…]}]}
  ```
  or `{"type":"error","message":"…","retryable":true}`. Closing the
  connection stops decoding (a model download in progress still finishes).

## Development

```bash
uv sync --extra cpu
uv run pytest                                   # fakes, no downloads
HORNBILL_ML_TEST_MODELS=1 uv run pytest -m models   # real tiny models on synthesized speech
uv run hornbill-ml                              # :3003
```
