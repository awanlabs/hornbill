"""Hornbill machine-learning service: speech-to-text for captions.

Stateless HTTP inference, modelled on Immich's machine-learning service. The
Rust `hornbill-ml` worker owns the job queue, the GPU slot and storage, and
calls this service; nothing here touches the database.
"""

__version__ = "0.1.0-alpha.2"
