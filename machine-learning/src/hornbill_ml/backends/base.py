"""The backend interface (Strategy). A backend loads models; a loaded model
transcribes. Everything above this layer is backend-agnostic."""

from dataclasses import dataclass
from pathlib import Path
from typing import Protocol

from ..audio import Audio
from ..domain import ProgressFn, StopFn, TranscribeRequest, Transcript


class Transcriber(Protocol):
    """A loaded model."""

    def transcribe(
        self,
        audio: Audio,
        request: TranscribeRequest,
        *,
        on_progress: ProgressFn,
        should_stop: StopFn,
    ) -> Transcript: ...

    def close(self) -> None:
        """Release the model (and GPU memory)."""


@dataclass(frozen=True)
class BackendInfo:
    name: str
    word_timestamps: bool
    experimental: bool


@dataclass(frozen=True)
class LoadOptions:
    device: str  # "cuda" | "cpu"
    compute_type: str
    cache_dir: Path


class Backend(Protocol):
    info: BackendInfo

    def available(self) -> bool:
        """Whether this backend's runtime is installed."""

    def cuda_available(self) -> bool:
        """Whether this backend can use a CUDA GPU here."""

    def load(self, repo: str, options: LoadOptions) -> Transcriber: ...
