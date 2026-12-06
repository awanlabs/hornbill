"""ONNX Runtime (via onnx-asr): experimental backend. Uses the same
``onnx-community`` Whisper exports as the browser. Long audio is split with
Silero VAD; each segment gets start/end times (no word timestamps)."""

import gc
from collections.abc import Callable, Iterable
from typing import Any

from ..audio import Audio
from ..domain import (
    Cancelled,
    ProgressFn,
    Segment,
    StopFn,
    TranscribeRequest,
    Transcript,
    TranscriptionError,
)
from .base import BackendInfo, LoadOptions, Transcriber

Loader = Callable[[str, list[str]], Any]
"""``(repo, providers) -> recognizer with VAD`` (injectable for tests). Models are
cached under ``HF_HOME``, which the service sets from its cache directory."""


def providers_for(device: str) -> list[str]:
    if device == "cuda":
        return ["CUDAExecutionProvider", "CPUExecutionProvider"]
    return ["CPUExecutionProvider"]


def _default_loader(repo: str, providers: list[str]) -> Any:
    import onnx_asr

    model = onnx_asr.load_model(repo, providers=providers)
    vad = onnx_asr.load_vad("silero", providers=["CPUExecutionProvider"])
    return model.with_vad(vad)


def map_segments(
    raw: Iterable[Any], *, on_progress: ProgressFn, should_stop: StopFn
) -> list[Segment]:
    segments: list[Segment] = []
    for item in raw:
        if should_stop():
            raise Cancelled
        text = item.text.strip()
        if text:
            segments.append(Segment(start=float(item.start), end=float(item.end), text=text))
        on_progress(float(item.end))
    return segments


class OnnxTranscriber:
    def __init__(self, recognizer: Any) -> None:
        self._recognizer = recognizer

    def transcribe(
        self,
        audio: Audio,
        request: TranscribeRequest,
        *,
        on_progress: ProgressFn,
        should_stop: StopFn,
    ) -> Transcript:
        try:
            options = {"language": request.language} if request.language else {}
            raw = self._recognizer.recognize(
                audio.samples, sample_rate=audio.sample_rate, **options
            )
            segments = map_segments(raw, on_progress=on_progress, should_stop=should_stop)
        except Cancelled:
            raise
        except Exception as error:
            retryable = "out of memory" in str(error).lower()
            raise TranscriptionError(str(error), retryable=retryable) from error
        # onnx-asr doesn't report the detected language.
        return Transcript(
            language=request.language, duration=audio.duration, segments=tuple(segments)
        )

    def close(self) -> None:
        self._recognizer = None
        gc.collect()


class OnnxBackend:
    info = BackendInfo(name="onnx", word_timestamps=False, experimental=True)

    def __init__(self, loader: Loader | None = None) -> None:
        self._loader = loader or _default_loader

    def available(self) -> bool:
        try:
            import onnx_asr  # noqa: F401
            import onnxruntime  # noqa: F401
        except ImportError:
            return False
        return True

    def cuda_available(self) -> bool:
        try:
            import onnxruntime
        except ImportError:
            return False
        return "CUDAExecutionProvider" in onnxruntime.get_available_providers()

    def load(self, repo: str, options: LoadOptions) -> Transcriber:
        recognizer = self._loader(repo, providers_for(options.device))
        return OnnxTranscriber(recognizer)
