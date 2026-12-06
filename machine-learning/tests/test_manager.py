import threading
import time
from pathlib import Path

import pytest

from hornbill_ml.manager import BackendUnavailable, ModelManager, UnknownBackend

from .conftest import Clock, FakeBackend


def manager(
    backends: dict[str, FakeBackend],
    clock: Clock,
    cache_dir: Path,
    *,
    ttl: float,
    device: str = "auto",
) -> ModelManager:
    return ModelManager(
        backends,  # type: ignore[arg-type]
        device=device,
        compute_type="int8",
        cache_dir=cache_dir,
        ttl_for=lambda _device: ttl,
        clock=clock,
    )


def test_ttl_zero_unloads_after_each_use(clock: Clock, cache_dir: Path) -> None:
    backend = FakeBackend(cuda=True)
    models = manager({"faster-whisper": backend}, clock, cache_dir, ttl=0)
    with models.use("faster-whisper", "whisper-small") as transcriber:
        assert models.loaded()[0].device == "cuda"
    assert models.loaded() == []
    assert transcriber.closed, "GPU memory released"  # type: ignore[attr-defined]
    repo, options = backend.loads[0]
    assert repo == "Systran/faster-whisper-small"
    assert (options.device, options.compute_type) == ("cuda", "int8")


def test_idle_models_unload_after_their_ttl(clock: Clock, cache_dir: Path) -> None:
    backend = FakeBackend()
    models = manager({"faster-whisper": backend}, clock, cache_dir, ttl=300)
    with models.use("faster-whisper", "whisper-small"):
        pass
    with models.use("faster-whisper", "whisper-small"):
        pass
    assert len(backend.loads) == 1, "reused while warm"
    clock.now += 299
    assert models.sweep() == 0
    clock.now += 1
    assert models.sweep() == 1
    assert models.loaded() == []


def test_models_in_use_are_never_swept(clock: Clock, cache_dir: Path) -> None:
    models = manager({"faster-whisper": FakeBackend()}, clock, cache_dir, ttl=0.0)
    with models.use("faster-whisper", "whisper-small"):
        clock.now += 10_000
        assert models.sweep() == 0


def test_unknown_or_missing_backends(clock: Clock, cache_dir: Path) -> None:
    models = manager({"onnx": FakeBackend(name="onnx", installed=False)}, clock, cache_dir, ttl=0)
    with pytest.raises(UnknownBackend), models.use("tensorflow", "whisper-small"):
        pass
    with pytest.raises(BackendUnavailable), models.use("onnx", "whisper-small"):
        pass


def test_one_inference_at_a_time(clock: Clock, cache_dir: Path) -> None:
    models = manager({"faster-whisper": FakeBackend()}, clock, cache_dir, ttl=300)
    active = 0
    peak = 0
    lock = threading.Lock()

    def job() -> None:
        nonlocal active, peak
        with models.use("faster-whisper", "whisper-small"):
            with lock:
                active += 1
                peak = max(peak, active)
            time.sleep(0.02)
            with lock:
                active -= 1

    threads = [threading.Thread(target=job) for _ in range(4)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    assert peak == 1


def test_preload_keeps_models_warm_but_idle(clock: Clock, cache_dir: Path) -> None:
    backend = FakeBackend()
    models = manager({"faster-whisper": backend}, clock, cache_dir, ttl=300, device="cpu")
    models.preload([("faster-whisper", "whisper-tiny")])
    assert [m.model for m in models.loaded()] == ["whisper-tiny"]
    with models.use("faster-whisper", "whisper-tiny"):
        pass
    assert len(backend.loads) == 1
