"""Model registry: the editor's model ids, mapped to each backend's weights.

The ``onnx`` backend uses the same ``onnx-community`` Whisper exports as the
browser (transformers.js), so server and browser captions come from the same
model family.
"""

from dataclasses import dataclass


class UnknownModel(ValueError):
    """No such model, or not available for this backend."""


@dataclass(frozen=True)
class ModelSpec:
    id: str
    name: str
    repos: dict[str, str]  # backend -> Hugging Face repo


MODELS: dict[str, ModelSpec] = {
    spec.id: spec
    for spec in (
        ModelSpec(
            "whisper-tiny",
            "Tiny",
            {
                "faster-whisper": "Systran/faster-whisper-tiny",
                "onnx": "onnx-community/whisper-tiny",
            },
        ),
        ModelSpec(
            "whisper-small",
            "Small",
            {
                "faster-whisper": "Systran/faster-whisper-small",
                "onnx": "onnx-community/whisper-small",
            },
        ),
        ModelSpec(
            "whisper-medium",
            "Medium",
            {
                "faster-whisper": "Systran/faster-whisper-medium",
                "onnx": "onnx-community/whisper-medium",
            },
        ),
        ModelSpec(
            "whisper-large-v3-turbo",
            "Large v3 Turbo",
            {
                "faster-whisper": "mobiuslabsgmbh/faster-whisper-large-v3-turbo",
                "onnx": "onnx-community/whisper-large-v3-turbo",
            },
        ),
    )
}

DEFAULT_MODEL = "whisper-small"


def resolve_repo(backend: str, model: str) -> str:
    """The Hugging Face repo holding ``model`` for ``backend``."""
    spec = MODELS.get(model)
    if spec is None:
        known = ", ".join(MODELS)
        raise UnknownModel(f"unknown model {model!r} (known: {known})")
    repo = spec.repos.get(backend)
    if repo is None:
        raise UnknownModel(f"model {model!r} isn't available for the {backend} backend")
    return repo
