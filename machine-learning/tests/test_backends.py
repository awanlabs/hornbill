from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import numpy as np
import pytest

from hornbill_ml.audio import Audio
from hornbill_ml.backends import FasterWhisperBackend, LoadOptions, OnnxBackend
from hornbill_ml.backends.onnx import providers_for
from hornbill_ml.domain import Cancelled, TranscribeRequest, TranscriptionError


@dataclass
class FwWord:
    start: float
    end: float
    word: str
    probability: float


@dataclass
class FwSegment:
    start: float
    end: float
    text: str
    words: list[FwWord] | None = None


@dataclass
class FwInfo:
    language: str
    duration: float


@dataclass
class FakeWhisperModel:
    repo: str
    kwargs: dict[str, Any]
    calls: list[dict[str, Any]] = field(default_factory=list)
    error: Exception | None = None

    def transcribe(self, audio: np.ndarray, **kwargs: Any) -> tuple[Any, FwInfo]:
        self.calls.append(kwargs)
        if self.error:
            raise self.error
        segments = [
            FwSegment(
                0.0,
                2.0,
                " Selamat pagi.",
                [FwWord(0.0, 1.0, " Selamat", 0.95), FwWord(1.0, 2.0, " pagi.", 0.9)],
            ),
            FwSegment(2.5, 4.0, " Good morning."),
        ]
        return iter(segments), FwInfo(language="ms", duration=4.0)


AUDIO = Audio(samples=np.zeros(64_000, dtype=np.float32), sample_rate=16_000)
OPTIONS = LoadOptions(device="cuda", compute_type="int8", cache_dir=Path("/cache"))


def test_faster_whisper_loads_with_device_and_maps_segments() -> None:
    made: list[FakeWhisperModel] = []

    def factory(repo: str, **kwargs: Any) -> FakeWhisperModel:
        made.append(FakeWhisperModel(repo, kwargs))
        return made[-1]

    transcriber = FasterWhisperBackend(factory=factory).load(
        "Systran/faster-whisper-small", OPTIONS
    )
    assert made[0].kwargs == {
        "device": "cuda",
        "compute_type": "int8",
        "download_root": "/cache/faster-whisper",
    }

    progress: list[float] = []
    transcript = transcriber.transcribe(
        AUDIO,
        TranscribeRequest(model="whisper-small", language=None, word_timestamps=True),
        on_progress=progress.append,
        should_stop=lambda: False,
    )
    assert made[0].calls[0] == {
        "language": None,
        "word_timestamps": True,
        "vad_filter": True,
        "beam_size": 5,
    }
    assert transcript.language == "ms", "detected language"
    assert [s.text for s in transcript.segments] == ["Selamat pagi.", "Good morning."]
    assert transcript.segments[0].words[1].word == " pagi."
    assert progress == [2.0, 4.0]


def test_faster_whisper_stops_and_classifies_errors() -> None:
    model = FakeWhisperModel("r", {})
    transcriber = FasterWhisperBackend(factory=lambda repo, **kw: model).load("r", OPTIONS)
    request = TranscribeRequest(model="whisper-small")
    with pytest.raises(Cancelled):
        transcriber.transcribe(AUDIO, request, on_progress=lambda _: None, should_stop=lambda: True)

    model.error = RuntimeError("CUDA failed with error out of memory")
    with pytest.raises(TranscriptionError) as oom:
        transcriber.transcribe(
            AUDIO, request, on_progress=lambda _: None, should_stop=lambda: False
        )
    assert oom.value.retryable
    model.error = RuntimeError("Unable to open file 'model.bin'")
    with pytest.raises(TranscriptionError) as broken:
        transcriber.transcribe(
            AUDIO, request, on_progress=lambda _: None, should_stop=lambda: False
        )
    assert not broken.value.retryable


@dataclass
class VadSegment:
    start: float
    end: float
    text: str


class FakeRecognizer:
    def __init__(self) -> None:
        self.calls: list[dict[str, Any]] = []

    def recognize(self, samples: np.ndarray, **kwargs: Any) -> Any:
        self.calls.append(kwargs)
        return iter(
            [
                VadSegment(0.0, 1.2, " Welcome to Hornbill."),
                VadSegment(1.3, 1.9, "  "),
                VadSegment(2.0, 3.5, " Thanks."),
            ]
        )


def test_onnx_uses_vad_segments_and_providers() -> None:
    recognizer = FakeRecognizer()
    seen: list[tuple[str, list[str]]] = []

    def loader(repo: str, providers: list[str]) -> FakeRecognizer:
        seen.append((repo, providers))
        return recognizer

    transcriber = OnnxBackend(loader=loader).load("onnx-community/whisper-small", OPTIONS)
    assert seen == [
        ("onnx-community/whisper-small", ["CUDAExecutionProvider", "CPUExecutionProvider"])
    ]
    progress: list[float] = []
    transcript = transcriber.transcribe(
        AUDIO,
        TranscribeRequest(model="whisper-small", language="en"),
        on_progress=progress.append,
        should_stop=lambda: False,
    )
    assert recognizer.calls[0] == {"sample_rate": 16_000, "language": "en"}
    assert [s.text for s in transcript.segments] == ["Welcome to Hornbill.", "Thanks."], (
        "blank VAD segments dropped"
    )
    assert transcript.segments[1].words == (), "no word timestamps from this backend"
    assert transcript.duration == pytest.approx(4.0)
    assert progress == [1.2, 1.9, 3.5]
    assert providers_for("cpu") == ["CPUExecutionProvider"]
    assert OnnxBackend.info.experimental
    assert not OnnxBackend.info.word_timestamps
