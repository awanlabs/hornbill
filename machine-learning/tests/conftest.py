import io
import wave
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path

import numpy as np
import pytest

from hornbill_ml.audio import Audio
from hornbill_ml.backends import BackendInfo, LoadOptions
from hornbill_ml.domain import (
    Cancelled,
    ProgressFn,
    Segment,
    StopFn,
    TranscribeRequest,
    Transcript,
    Word,
)


def make_wav(
    seconds: float = 1.0, *, rate: int = 16_000, channels: int = 1, width: int = 2
) -> bytes:
    t = np.linspace(0, seconds, int(rate * seconds), endpoint=False)
    tone = 0.5 * np.sin(2 * np.pi * 440 * t)
    scale, dtype = (32767, "<i2") if width == 2 else (2147483647, "<i4")
    frames = (tone * scale).astype(dtype)
    if channels > 1:
        frames = np.repeat(frames[:, None], channels, axis=1)
    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as out:
        out.setnchannels(channels)
        out.setsampwidth(width)
        out.setframerate(rate)
        out.writeframes(frames.tobytes())
    return buffer.getvalue()


@pytest.fixture
def wav() -> Callable[..., bytes]:
    return make_wav


@dataclass
class FakeTranscriber:
    segments: list[Segment]
    fail: Exception | None = None
    closed: bool = False
    seen: list[TranscribeRequest] = field(default_factory=list)

    def transcribe(
        self,
        audio: Audio,
        request: TranscribeRequest,
        *,
        on_progress: ProgressFn,
        should_stop: StopFn,
    ) -> Transcript:
        self.seen.append(request)
        if self.fail:
            raise self.fail
        for segment in self.segments:
            if should_stop():
                raise Cancelled
            on_progress(segment.end)
        return Transcript(
            language=request.language or "en",
            duration=audio.duration,
            segments=tuple(self.segments),
        )

    def close(self) -> None:
        self.closed = True


@dataclass
class FakeBackend:
    name: str = "faster-whisper"
    installed: bool = True
    cuda: bool = False
    fail: Exception | None = None
    loads: list[tuple[str, LoadOptions]] = field(default_factory=list)
    transcribers: list[FakeTranscriber] = field(default_factory=list)

    @property
    def info(self) -> BackendInfo:
        return BackendInfo(
            name=self.name,
            word_timestamps=self.name == "faster-whisper",
            experimental=self.name == "onnx",
        )

    def available(self) -> bool:
        return self.installed

    def cuda_available(self) -> bool:
        return self.cuda

    def load(self, repo: str, options: LoadOptions) -> FakeTranscriber:
        self.loads.append((repo, options))
        transcriber = FakeTranscriber(
            segments=[
                Segment(
                    0.0,
                    1.5,
                    "Hello there.",
                    (Word(0.0, 0.6, " Hello", 0.9), Word(0.6, 1.5, " there.", 0.8)),
                ),
                Segment(1.6, 3.0, "Second line."),
            ],
            fail=self.fail,
        )
        self.transcribers.append(transcriber)
        return transcriber


class Clock:
    def __init__(self) -> None:
        self.now = 1000.0

    def __call__(self) -> float:
        return self.now


@pytest.fixture
def clock() -> Clock:
    return Clock()


@pytest.fixture
def cache_dir(tmp_path: Path) -> Path:
    return tmp_path / "cache"
