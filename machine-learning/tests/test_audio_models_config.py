from collections.abc import Callable

import numpy as np
import pytest

from hornbill_ml.audio import AudioError, decode_wav
from hornbill_ml.config import Settings
from hornbill_ml.models import UnknownModel, resolve_repo


def test_decodes_16bit_mono_and_downmixes_stereo(wav: Callable[..., bytes]) -> None:
    mono = decode_wav(wav(2.0), max_seconds=60)
    assert mono.sample_rate == 16_000
    assert mono.duration == pytest.approx(2.0)
    assert mono.samples.dtype == np.float32
    assert float(np.abs(mono.samples).max()) == pytest.approx(0.5, abs=0.01)

    stereo = decode_wav(wav(1.0, channels=2), max_seconds=60)
    assert stereo.samples.shape == (16_000,)
    deep = decode_wav(wav(1.0, width=4), max_seconds=60)
    assert float(np.abs(deep.samples).max()) == pytest.approx(0.5, abs=0.01)


@pytest.mark.parametrize(
    ("data", "message"),
    [
        (b"not audio at all", "not a PCM WAV"),
        (None, "sample rate must be 16000"),
        ("long", "longer than"),
    ],
)
def test_rejects_unusable_audio(wav: Callable[..., bytes], data: object, message: str) -> None:
    if data is None:
        data = wav(1.0, rate=44_100)
    elif data == "long":
        data = wav(3.0)
    assert isinstance(data, bytes)
    with pytest.raises(AudioError, match=message):
        decode_wav(data, max_seconds=2)


def test_models_map_to_each_backends_weights() -> None:
    assert resolve_repo("faster-whisper", "whisper-small") == "Systran/faster-whisper-small"
    assert resolve_repo("onnx", "whisper-small") == "onnx-community/whisper-small"
    assert resolve_repo("onnx", "whisper-large-v3-turbo") == "onnx-community/whisper-large-v3-turbo"
    with pytest.raises(UnknownModel, match="unknown model"):
        resolve_repo("onnx", "whisper-huge")
    with pytest.raises(UnknownModel, match="isn't available"):
        resolve_repo("tensorflow", "whisper-small")


def test_ttl_defaults_free_the_shared_gpu() -> None:
    settings = Settings()
    assert settings.backend == "faster-whisper"
    assert settings.ttl_for("cuda") == 0, "unload right after each job on the GPU"
    assert settings.ttl_for("cpu") == 300
    assert Settings(model_ttl=60).ttl_for("cuda") == 60


def test_preload_pairs(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("HORNBILL_ML_PRELOAD", "faster-whisper:whisper-small, onnx:whisper-tiny")
    assert Settings().preload_pairs() == [
        ("faster-whisper", "whisper-small"),
        ("onnx", "whisper-tiny"),
    ]
    with pytest.raises(ValueError, match="backend:model"):
        Settings(preload="whisper-small").preload_pairs()
