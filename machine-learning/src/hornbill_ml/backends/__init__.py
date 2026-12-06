"""Speech-to-text backends, by name."""

from .base import Backend, BackendInfo, LoadOptions, Transcriber
from .faster_whisper import FasterWhisperBackend
from .onnx import OnnxBackend


def default_backends() -> dict[str, Backend]:
    backends: list[Backend] = [FasterWhisperBackend(), OnnxBackend()]
    return {backend.info.name: backend for backend in backends}


__all__ = [
    "Backend",
    "BackendInfo",
    "FasterWhisperBackend",
    "LoadOptions",
    "OnnxBackend",
    "Transcriber",
    "default_backends",
]
