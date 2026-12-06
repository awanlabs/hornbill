"""HTTP API (internal: called by the Rust ``hornbill-ml`` worker).

| Method | Path | |
|---|---|---|
| GET | ``/ping`` | liveness |
| GET | ``/info`` | backends, device, models, what's loaded |
| POST | ``/transcribe`` | multipart ``audio`` (16 kHz WAV) + ``options`` (JSON) → NDJSON stream |

The stream is ``started``, then ``progress`` / ``heartbeat`` events, then one
``result`` or ``error``. Closing the connection cancels the transcription.
"""

import json
import queue
import threading
from collections.abc import AsyncIterator, Callable
from dataclasses import asdict
from typing import Annotated, Any

import anyio
from fastapi import FastAPI, File, Form, HTTPException, Request, UploadFile
from fastapi.responses import PlainTextResponse, StreamingResponse
from pydantic import BaseModel, ConfigDict, Field, ValidationError
from pydantic.alias_generators import to_camel

from . import __version__
from .audio import Audio, AudioError, decode_wav
from .config import Settings
from .domain import Cancelled, TranscribeRequest, Transcript, TranscriptionError
from .manager import BackendUnavailable, ModelManager, UnknownBackend
from .models import DEFAULT_MODEL, MODELS, UnknownModel, resolve_repo

HEARTBEAT_SECONDS = 15.0
_DONE = object()


class TranscribeOptions(BaseModel):
    model_config = ConfigDict(alias_generator=to_camel, populate_by_name=True, extra="forbid")

    backend: str | None = None
    model: str = DEFAULT_MODEL
    language: str | None = Field(default=None, description="ISO code; null or 'auto' to detect")
    word_timestamps: bool = False


def transcript_event(transcript: Transcript, *, backend: str, model: str) -> dict[str, Any]:
    return {
        "type": "result",
        "backend": backend,
        "model": model,
        "language": transcript.language,
        "duration": transcript.duration,
        "segments": [
            {
                "start": segment.start,
                "end": segment.end,
                "text": segment.text,
                "words": [asdict(word) for word in segment.words],
            }
            for segment in transcript.segments
        ],
    }


def create_app(settings: Settings, manager: ModelManager) -> FastAPI:
    app = FastAPI(title="Hornbill machine learning", version=__version__)

    @app.get("/ping", response_class=PlainTextResponse)
    def ping() -> str:
        return "pong"

    @app.get("/info")
    def info() -> dict[str, Any]:
        backends = []
        for name in ("faster-whisper", "onnx"):
            try:
                backend = manager.backend(name)
                backends.append(
                    {
                        "name": name,
                        "available": True,
                        "device": manager.device_for(backend),
                        "wordTimestamps": backend.info.word_timestamps,
                        "experimental": backend.info.experimental,
                    }
                )
            except (UnknownBackend, BackendUnavailable):
                backends.append({"name": name, "available": False})
        return {
            "version": __version__,
            "defaultBackend": settings.backend,
            "backends": backends,
            "models": [
                {"id": spec.id, "name": spec.name, "backends": sorted(spec.repos)}
                for spec in MODELS.values()
            ],
            "loaded": [asdict(model) for model in manager.loaded()],
        }

    @app.post("/transcribe")
    async def transcribe(
        request: Request,
        audio: Annotated[UploadFile, File(description="16 kHz PCM WAV")],
        options: Annotated[str, Form(description="TranscribeOptions as JSON")] = "{}",
    ) -> StreamingResponse:
        try:
            parsed = TranscribeOptions.model_validate_json(options)
        except ValidationError as error:
            raise HTTPException(status_code=422, detail=error.errors(include_url=False)) from error
        backend_name = parsed.backend or settings.backend
        try:
            manager.backend(backend_name)
            resolve_repo(backend_name, parsed.model)
        except (UnknownBackend, UnknownModel) as error:
            raise HTTPException(status_code=422, detail=str(error)) from error
        except BackendUnavailable as error:
            raise HTTPException(status_code=503, detail=str(error)) from error
        try:
            decoded = decode_wav(await audio.read(), max_seconds=settings.max_audio_seconds)
        except AudioError as error:
            raise HTTPException(status_code=422, detail=str(error)) from error

        job = TranscribeRequest(
            model=parsed.model,
            language=None if parsed.language in (None, "", "auto") else parsed.language,
            word_timestamps=parsed.word_timestamps,
        )
        return StreamingResponse(
            _stream(manager, backend_name, job, decoded, request),
            media_type="application/x-ndjson",
        )

    return app


def _run(
    manager: ModelManager,
    backend: str,
    job: TranscribeRequest,
    audio: Audio,
    emit: Callable[[dict[str, Any]], None],
    stop: threading.Event,
) -> None:
    """Runs on a worker thread; reports everything through ``emit``."""
    try:
        with manager.use(backend, job.model) as transcriber:
            emit(
                {
                    "type": "started",
                    "backend": backend,
                    "model": job.model,
                    "duration": audio.duration,
                }
            )
            transcript = transcriber.transcribe(
                audio,
                job,
                on_progress=lambda seconds: emit(
                    {"type": "progress", "seconds": round(seconds, 2), "duration": audio.duration}
                ),
                should_stop=stop.is_set,
            )
        emit(transcript_event(transcript, backend=backend, model=job.model))
    except Cancelled:
        pass
    except TranscriptionError as error:
        emit({"type": "error", "message": str(error), "retryable": error.retryable})
    except Exception as error:  # a bug or a broken model download: report, don't hang
        emit({"type": "error", "message": f"{type(error).__name__}: {error}", "retryable": False})


async def _stream(
    manager: ModelManager,
    backend: str,
    job: TranscribeRequest,
    audio: Audio,
    request: Request,
) -> AsyncIterator[str]:
    events: queue.Queue[object] = queue.Queue()
    stop = threading.Event()

    def work() -> None:
        try:
            _run(manager, backend, job, audio, events.put, stop)
        finally:
            events.put(_DONE)

    threading.Thread(target=work, name="transcribe", daemon=True).start()

    def next_event() -> object:
        try:
            return events.get(timeout=HEARTBEAT_SECONDS)
        except queue.Empty:
            return {"type": "heartbeat"}

    try:
        while True:
            event = await anyio.to_thread.run_sync(next_event)
            if event is _DONE:
                break
            if await request.is_disconnected():
                break
            yield json.dumps(event) + "\n"
    finally:
        stop.set()  # the client left (or we finished): stop decoding
