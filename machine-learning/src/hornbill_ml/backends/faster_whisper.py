"""faster-whisper (CTranslate2): the default backend. Mature long-form
transcription with VAD, segment and word timestamps, int8 on CPU and GPU."""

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
    Word,
)
from .base import BackendInfo, LoadOptions, Transcriber

ModelFactory = Callable[..., Any]
"""``faster_whisper.WhisperModel`` (injectable for tests)."""


def _default_factory() -> ModelFactory:
    from faster_whisper import WhisperModel

    return WhisperModel


def _is_oom(error: Exception) -> bool:
    message = str(error).lower()
    return "out of memory" in message or "cuda_error_out_of_memory" in message


def map_segments(
    raw: Iterable[Any], *, on_progress: ProgressFn, should_stop: StopFn
) -> list[Segment]:
    """faster-whisper segments → ours, reporting progress as they decode."""
    segments: list[Segment] = []
    for item in raw:  # lazily decoded: stopping here stops the work
        if should_stop():
            raise Cancelled
        words = tuple(
            Word(start=w.start, end=w.end, word=w.word, probability=w.probability)
            for w in (item.words or ())
        )
        segments.append(
            Segment(start=item.start, end=item.end, text=item.text.strip(), words=words)
        )
        on_progress(item.end)
    return segments


class FasterWhisperTranscriber:
    def __init__(self, model: Any) -> None:
        self._model = model

    def transcribe(
        self,
        audio: Audio,
        request: TranscribeRequest,
        *,
        on_progress: ProgressFn,
        should_stop: StopFn,
    ) -> Transcript:
        try:
            raw, info = self._model.transcribe(
                audio.samples,
                language=request.language,
                word_timestamps=request.word_timestamps,
                vad_filter=True,
                beam_size=5,
            )
            segments = map_segments(raw, on_progress=on_progress, should_stop=should_stop)
        except Cancelled:
            raise
        except Exception as error:
            raise TranscriptionError(str(error), retryable=_is_oom(error)) from error
        return Transcript(language=info.language, duration=info.duration, segments=tuple(segments))

    def close(self) -> None:
        self._model = None
        gc.collect()


class FasterWhisperBackend:
    info = BackendInfo(name="faster-whisper", word_timestamps=True, experimental=False)

    def __init__(self, factory: ModelFactory | None = None) -> None:
        self._factory = factory

    def available(self) -> bool:
        try:
            import faster_whisper  # noqa: F401
        except ImportError:
            return False
        return True

    def cuda_available(self) -> bool:
        try:
            import ctranslate2
        except ImportError:
            return False
        return ctranslate2.get_cuda_device_count() > 0

    def load(self, repo: str, options: LoadOptions) -> Transcriber:
        factory = self._factory or _default_factory()
        model = factory(
            repo,
            device=options.device,
            compute_type=options.compute_type,
            download_root=str(options.cache_dir / "faster-whisper"),
        )
        return FasterWhisperTranscriber(model)
