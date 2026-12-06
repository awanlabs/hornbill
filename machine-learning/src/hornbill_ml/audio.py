"""WAV input. Callers send 16 kHz audio (the editor's mix, or ffmpeg output
from the worker); anything else is refused rather than silently resampled."""

import io
import wave
from dataclasses import dataclass

import numpy as np

SAMPLE_RATE = 16_000


class AudioError(ValueError):
    """The upload isn't audio this service can use."""


@dataclass(frozen=True)
class Audio:
    samples: np.ndarray  # float32, mono, -1..1
    sample_rate: int

    @property
    def duration(self) -> float:
        return len(self.samples) / self.sample_rate


def decode_wav(data: bytes, *, max_seconds: float) -> Audio:
    """Decode PCM WAV (8/16/32-bit, any channel count) to mono float32."""
    try:
        with wave.open(io.BytesIO(data)) as wav:
            channels = wav.getnchannels()
            width = wav.getsampwidth()
            rate = wav.getframerate()
            frames = wav.readframes(wav.getnframes())
    except (wave.Error, EOFError) as error:
        raise AudioError(f"not a PCM WAV file: {error}") from error

    if rate != SAMPLE_RATE:
        raise AudioError(f"sample rate must be {SAMPLE_RATE} Hz, got {rate}")
    if width == 1:
        samples = (np.frombuffer(frames, dtype=np.uint8).astype(np.float32) - 128.0) / 128.0
    elif width == 2:
        samples = np.frombuffer(frames, dtype="<i2").astype(np.float32) / 32768.0
    elif width == 4:
        samples = np.frombuffer(frames, dtype="<i4").astype(np.float32) / 2147483648.0
    else:
        raise AudioError(f"unsupported sample width: {width * 8} bits")
    if channels > 1:
        samples = samples.reshape(-1, channels).mean(axis=1)

    audio = Audio(samples=np.ascontiguousarray(samples, dtype=np.float32), sample_rate=rate)
    if audio.duration == 0:
        raise AudioError("the audio is empty")
    if audio.duration > max_seconds:
        raise AudioError(f"audio is {audio.duration:.0f} s, longer than {max_seconds:.0f} s")
    return audio
