import json
from collections.abc import Callable
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from hornbill_ml.api import create_app
from hornbill_ml.config import Settings
from hornbill_ml.domain import TranscriptionError
from hornbill_ml.manager import ModelManager

from .conftest import Clock, FakeBackend


@pytest.fixture
def backends() -> dict[str, FakeBackend]:
    return {"faster-whisper": FakeBackend(), "onnx": FakeBackend(name="onnx")}


@pytest.fixture
def client(backends: dict[str, FakeBackend], clock: Clock, cache_dir: Path) -> TestClient:
    settings = Settings(cache_dir=cache_dir, max_audio_seconds=60)
    manager = ModelManager(
        backends,  # type: ignore[arg-type]
        device="auto",
        compute_type="int8",
        cache_dir=cache_dir,
        ttl_for=settings.ttl_for,
        clock=clock,
    )
    return TestClient(create_app(settings, manager))


def events(response_text: str) -> list[dict]:
    return [json.loads(line) for line in response_text.splitlines() if line]


def post(client: TestClient, audio: bytes, options: dict | str | None = None):  # noqa: ANN201
    data = (
        {}
        if options is None
        else {"options": options if isinstance(options, str) else json.dumps(options)}
    )
    return client.post("/transcribe", files={"audio": ("mix.wav", audio, "audio/wav")}, data=data)


def test_ping_and_info(client: TestClient) -> None:
    assert client.get("/ping").text == "pong"
    info = client.get("/info").json()
    assert info["defaultBackend"] == "faster-whisper"
    by_name = {b["name"]: b for b in info["backends"]}
    assert by_name["faster-whisper"] == {
        "name": "faster-whisper",
        "available": True,
        "device": "cpu",
        "wordTimestamps": True,
        "experimental": False,
    }
    assert by_name["onnx"]["experimental"] is True
    assert {m["id"] for m in info["models"]} >= {"whisper-small", "whisper-large-v3-turbo"}


def test_transcribe_streams_started_progress_and_result(
    client: TestClient, wav: Callable[..., bytes]
) -> None:
    response = post(
        client, wav(3.0), {"model": "whisper-small", "language": "en", "wordTimestamps": True}
    )
    assert response.status_code == 200
    assert response.headers["content-type"].startswith("application/x-ndjson")
    stream = events(response.text)
    assert [e["type"] for e in stream] == ["started", "progress", "progress", "result"]
    assert stream[0]["backend"] == "faster-whisper"
    assert stream[2] == {"type": "progress", "seconds": 3.0, "duration": 3.0}
    result = stream[-1]
    assert result["language"] == "en"
    assert result["segments"][0]["text"] == "Hello there."
    assert result["segments"][0]["words"][0] == {
        "start": 0.0,
        "end": 0.6,
        "word": " Hello",
        "probability": 0.9,
    }


def test_backend_is_chosen_per_request(
    client: TestClient, backends: dict[str, FakeBackend], wav: Callable[..., bytes]
) -> None:
    stream = events(post(client, wav(1.0), {"backend": "onnx", "language": "auto"}).text)
    assert stream[-1]["backend"] == "onnx"
    assert backends["onnx"].loads[0][0] == "onnx-community/whisper-small"
    assert backends["onnx"].transcribers[0].seen[0].language is None, "'auto' means detect"


@pytest.mark.parametrize(
    ("options", "status"),
    [
        ('{"model": "whisper-huge"}', 422),
        ('{"backend": "tensorflow"}', 422),
        ('{"temperature": 1}', 422),
        ("not json", 422),
    ],
)
def test_bad_options_are_rejected_before_streaming(
    client: TestClient, wav: Callable[..., bytes], options: str, status: int
) -> None:
    assert post(client, wav(1.0), options).status_code == status


def test_bad_audio_and_missing_backends(
    client: TestClient, backends: dict[str, FakeBackend], wav: Callable[..., bytes]
) -> None:
    assert post(client, b"junk").status_code == 422
    assert post(client, wav(1.0, rate=48_000)).status_code == 422
    assert post(client, wav(61.0)).status_code == 422
    backends["onnx"].installed = False
    assert post(client, wav(1.0), {"backend": "onnx"}).status_code == 503


def test_inference_errors_arrive_as_error_events(
    client: TestClient, backends: dict[str, FakeBackend], wav: Callable[..., bytes]
) -> None:
    backends["faster-whisper"].fail = TranscriptionError(
        "CUDA failed: out of memory", retryable=True
    )
    stream = events(post(client, wav(1.0)).text)
    assert stream[-1] == {
        "type": "error",
        "message": "CUDA failed: out of memory",
        "retryable": True,
    }

    # Another model loads fresh (the first stays cached on CPU).
    backends["faster-whisper"].fail = ValueError("broken model file")
    stream = events(post(client, wav(1.0), {"model": "whisper-tiny"}).text)
    assert stream[-1]["type"] == "error"
    assert stream[-1]["retryable"] is False
    assert "broken model file" in stream[-1]["message"]
