"""Entrypoint: ``python -m hornbill_ml.main`` (or the ``hornbill-ml`` script)."""

import asyncio
import contextlib
import logging
import os
from collections.abc import AsyncIterator

import uvicorn
from fastapi import FastAPI

from .api import create_app
from .backends import default_backends
from .config import Settings
from .manager import ModelManager

SWEEP_SECONDS = 30.0


def build(settings: Settings) -> FastAPI:
    # Both backends download from Hugging Face; keep everything in one cache.
    os.environ.setdefault("HF_HOME", str(settings.cache_dir / "hf"))
    manager = ModelManager(
        default_backends(),
        device=settings.device,
        compute_type=settings.compute_type,
        cache_dir=settings.cache_dir,
        ttl_for=settings.ttl_for,
    )
    app = create_app(settings, manager)

    @contextlib.asynccontextmanager
    async def lifespan(_: FastAPI) -> AsyncIterator[None]:
        await asyncio.to_thread(manager.preload, settings.preload_pairs())

        async def sweep() -> None:
            while True:
                await asyncio.sleep(SWEEP_SECONDS)
                await asyncio.to_thread(manager.sweep)

        task = asyncio.create_task(sweep())
        try:
            yield
        finally:
            task.cancel()
            manager.close()

    app.router.lifespan_context = lifespan
    return app


def run() -> None:
    logging.basicConfig(
        level=logging.INFO, format="%(asctime)s %(levelname)s %(name)s: %(message)s"
    )
    settings = Settings()
    uvicorn.run(build(settings), host=settings.host, port=settings.port, log_level="info")


if __name__ == "__main__":
    run()
