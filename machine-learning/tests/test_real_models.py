"""Real models on synthesized speech. Opt-in (downloads models):

    HORNBILL_ML_TEST_MODELS=1 uv run pytest -m models

Speech comes from macOS ``say`` or ``espeak-ng``; skipped if neither exists.
"""

import os
import shutil
import subprocess
from pathlib import Path

import pytest

from hornbill_ml.audio import decode_wav
from hornbill_ml.backends import default_backends
from hornbill_ml.domain import TranscribeRequest
from hornbill_ml.manager import ModelManager

SENTENCE = "Welcome to the family video editor. Today we are testing captions on the server."

pytestmark = [
    pytest.mark.models,
    pytest.mark.skipif(
        os.environ.get("HORNBILL_ML_TEST_MODELS") != "1", reason="set HORNBILL_ML_TEST_MODELS=1"
    ),
]


@pytest.fixture(scope="module")
def speech(tmp_path_factory: pytest.TempPathFactory) -> bytes:
    out = tmp_path_factory.mktemp("speech")
    raw = out / "speech.aiff"
    if shutil.which("say"):
        subprocess.run(["say", "-o", str(raw), SENTENCE], check=True)
    elif shutil.which("espeak-ng"):
        raw = out / "speech-raw.wav"
        subprocess.run(["espeak-ng", "-w", str(raw), SENTENCE], check=True)
    else:
        pytest.skip("no speech synthesizer (say or espeak-ng)")
    wav = out / "speech.wav"
    subprocess.run(
        [
            "ffmpeg",
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            str(raw),
            "-ar",
            "16000",
            "-ac",
            "1",
            str(wav),
        ],
        check=True,
    )
    return wav.read_bytes()


@pytest.mark.parametrize("backend", ["faster-whisper", "onnx"])
def test_backend_transcribes_speech(backend: str, speech: bytes, tmp_path: Path) -> None:
    cache = Path(os.environ.get("HORNBILL_ML_TEST_CACHE", tmp_path / "cache"))
    os.environ.setdefault("HF_HOME", str(cache / "hf"))
    manager = ModelManager(
        default_backends(), device="cpu", compute_type="int8", cache_dir=cache, ttl_for=lambda _: 0
    )
    audio = decode_wav(speech, max_seconds=600)
    with manager.use(backend, "whisper-tiny") as transcriber:
        transcript = transcriber.transcribe(
            audio,
            TranscribeRequest(model="whisper-tiny", language="en", word_timestamps=True),
            on_progress=lambda _: None,
            should_stop=lambda: False,
        )
    text = " ".join(segment.text for segment in transcript.segments).lower()
    assert "video editor" in text, text
    assert "captions" in text, text
    assert transcript.segments[0].start < transcript.segments[-1].end <= audio.duration + 0.5
