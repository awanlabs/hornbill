"""Loaded models: load on first use, keep while in use, unload when idle
(Immich's model TTL). On a shared GPU the default TTL is 0, so VRAM is free
for the render worker as soon as a job ends. One inference runs at a time."""

import logging
import threading
import time
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path

from .backends import Backend, LoadOptions, Transcriber
from .models import resolve_repo

log = logging.getLogger(__name__)


class UnknownBackend(ValueError):
    pass


class BackendUnavailable(RuntimeError):
    pass


@dataclass
class _Loaded:
    transcriber: Transcriber
    device: str
    last_used: float
    in_use: bool = False


@dataclass(frozen=True)
class LoadedModel:
    backend: str
    model: str
    device: str


class ModelManager:
    def __init__(
        self,
        backends: dict[str, Backend],
        *,
        device: str,
        compute_type: str,
        cache_dir: Path,
        ttl_for: Callable[[str], float],
        clock: Callable[[], float] = time.monotonic,
    ) -> None:
        self._backends = backends
        self._device = device
        self._compute_type = compute_type
        self._cache_dir = cache_dir
        self._ttl_for = ttl_for
        self._clock = clock
        self._loaded: dict[tuple[str, str], _Loaded] = {}
        self._state = threading.Lock()  # guards _loaded
        self._inference = threading.Lock()  # one model running at a time

    def backend(self, name: str) -> Backend:
        backend = self._backends.get(name)
        if backend is None:
            raise UnknownBackend(f"unknown backend {name!r} (known: {', '.join(self._backends)})")
        if not backend.available():
            raise BackendUnavailable(f"the {name} backend isn't installed in this image")
        return backend

    def device_for(self, backend: Backend) -> str:
        if self._device == "auto":
            return "cuda" if backend.cuda_available() else "cpu"
        return self._device

    @contextmanager
    def use(self, backend_name: str, model: str) -> Iterator[Transcriber]:
        """Load (or reuse) a model and hold the inference lock while in use."""
        backend = self.backend(backend_name)
        repo = resolve_repo(backend_name, model)  # validate before waiting for the lock
        with self._inference:
            entry = self._acquire(backend_name, model, backend, repo)
            try:
                yield entry.transcriber
            finally:
                self._release(backend_name, model)

    def _acquire(self, backend_name: str, model: str, backend: Backend, repo: str) -> _Loaded:
        key = (backend_name, model)
        with self._state:
            entry = self._loaded.get(key)
        if entry is None:
            device = self.device_for(backend)
            log.info("loading %s model %s (%s) on %s", backend_name, model, repo, device)
            options = LoadOptions(
                device=device, compute_type=self._compute_type, cache_dir=self._cache_dir
            )
            entry = _Loaded(
                transcriber=backend.load(repo, options), device=device, last_used=self._clock()
            )
            with self._state:
                self._loaded[key] = entry
        entry.in_use = True
        return entry

    def _release(self, backend_name: str, model: str) -> None:
        key = (backend_name, model)
        with self._state:
            entry = self._loaded.get(key)
            if entry is None:
                return
            entry.in_use = False
            entry.last_used = self._clock()
            unload_now = self._ttl_for(entry.device) <= 0
            if unload_now:
                del self._loaded[key]
        if unload_now:
            log.info("unloading %s model %s (TTL 0)", backend_name, model)
            entry.transcriber.close()

    def sweep(self) -> int:
        """Unload models idle longer than their TTL. Returns how many."""
        now = self._clock()
        expired: list[tuple[tuple[str, str], _Loaded]] = []
        with self._state:
            for key, entry in list(self._loaded.items()):
                if not entry.in_use and now - entry.last_used >= self._ttl_for(entry.device):
                    expired.append((key, entry))
                    del self._loaded[key]
        for key, entry in expired:
            log.info("unloading idle %s model %s", *key)
            entry.transcriber.close()
        return len(expired)

    def preload(self, pairs: list[tuple[str, str]]) -> None:
        """Load models at startup (they still follow the TTL)."""
        for backend_name, model in pairs:
            backend = self.backend(backend_name)
            with self._inference:
                self._acquire(backend_name, model, backend, resolve_repo(backend_name, model))
            with self._state:
                self._loaded[(backend_name, model)].in_use = False

    def loaded(self) -> list[LoadedModel]:
        with self._state:
            return [
                LoadedModel(backend=key[0], model=key[1], device=entry.device)
                for key, entry in self._loaded.items()
            ]

    def close(self) -> None:
        with self._state:
            entries = list(self._loaded.values())
            self._loaded.clear()
        for entry in entries:
            entry.transcriber.close()
