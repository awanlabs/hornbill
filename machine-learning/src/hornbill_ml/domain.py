"""What a transcription is, independent of the backend that made it."""

from collections.abc import Callable
from dataclasses import dataclass, field


@dataclass(frozen=True)
class Word:
    start: float
    end: float
    word: str
    probability: float | None = None


@dataclass(frozen=True)
class Segment:
    start: float
    end: float
    text: str
    words: tuple[Word, ...] = ()


@dataclass(frozen=True)
class TranscribeRequest:
    model: str
    language: str | None = None  # None: detect
    word_timestamps: bool = False


@dataclass(frozen=True)
class Transcript:
    language: str | None
    duration: float
    segments: tuple[Segment, ...] = field(default_factory=tuple)


class Cancelled(Exception):
    """The caller went away; stop transcribing."""


class TranscriptionError(Exception):
    """Inference failed. ``retryable`` marks transient trouble (e.g. GPU OOM)."""

    def __init__(self, message: str, *, retryable: bool) -> None:
        super().__init__(message)
        self.retryable = retryable


ProgressFn = Callable[[float], None]
"""Called with the seconds of audio transcribed so far."""

StopFn = Callable[[], bool]
"""Returns True when the caller has gone away."""
