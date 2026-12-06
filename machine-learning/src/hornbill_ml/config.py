"""Settings from the environment (prefix ``HORNBILL_ML_``)."""

from pathlib import Path
from typing import Literal

from pydantic import Field
from pydantic_settings import BaseSettings, SettingsConfigDict

BackendName = Literal["faster-whisper", "onnx"]
DeviceSetting = Literal["auto", "cuda", "cpu"]


class Settings(BaseSettings):
    """Service configuration.

    | Variable | Default | Meaning |
    |---|---|---|
    | ``HORNBILL_ML_BACKEND`` | ``faster-whisper`` | backend for requests that don't choose one |
    | ``HORNBILL_ML_DEVICE`` | ``auto`` | ``cuda`` if available, else ``cpu`` |
    | ``HORNBILL_ML_COMPUTE_TYPE`` | ``int8`` | CTranslate2 compute type (Pascal GPUs: int8) |
    | ``HORNBILL_ML_MODEL_TTL`` | unset | seconds an idle model stays loaded; unset = 0 on GPU
      (free VRAM for the render worker), 300 on CPU |
    | ``HORNBILL_ML_PRELOAD`` | empty | ``backend:model`` pairs loaded at startup, comma separated |
    | ``HORNBILL_ML_CACHE_DIR`` | ``/cache`` | Hugging Face model cache |
    | ``HORNBILL_ML_MAX_AUDIO_SECONDS`` | ``14400`` | longest accepted audio (4 h) |
    """

    model_config = SettingsConfigDict(env_prefix="HORNBILL_ML_")

    backend: BackendName = "faster-whisper"
    device: DeviceSetting = "auto"
    compute_type: str = "int8"
    model_ttl: float | None = Field(default=None, ge=0)
    preload: str = ""
    cache_dir: Path = Path("/cache")
    max_audio_seconds: float = Field(default=4 * 60 * 60, gt=0)
    host: str = "0.0.0.0"
    port: int = 3003

    def ttl_for(self, device: str) -> float:
        """How long an idle model stays loaded on ``device``."""
        if self.model_ttl is not None:
            return self.model_ttl
        # The GPU is shared with the render worker (3 GB on the homelab):
        # give the memory back as soon as a job is done.
        return 0.0 if device == "cuda" else 300.0

    def preload_pairs(self) -> list[tuple[str, str]]:
        """``[(backend, model), ...]`` from ``HORNBILL_ML_PRELOAD``."""
        pairs = []
        for item in self.preload.split(","):
            item = item.strip()
            if not item:
                continue
            backend, _, model = item.partition(":")
            if not model:
                raise ValueError(f"HORNBILL_ML_PRELOAD entry {item!r} is not backend:model")
            pairs.append((backend.strip(), model.strip()))
        return pairs
