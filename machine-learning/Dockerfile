# syntax=docker/dockerfile:1
#
# Hornbill machine-learning service. One Dockerfile, two images (like
# Immich's machine-learning tags):
#
#   docker build -t hornbill-machine-learning machine-learning                      # CPU
#   docker build --build-arg DEVICE=cuda -t hornbill-machine-learning:cuda machine-learning
#
# The CUDA image gets the CUDA/cuDNN runtime from NVIDIA's pip wheels
# (cuBLAS 12, cuDNN 9), which CTranslate2 and ONNX Runtime load at runtime;
# the host only needs the NVIDIA driver and container toolkit.

ARG DEVICE=cpu

FROM python:3.12-slim-bookworm AS build
ARG DEVICE
COPY --from=ghcr.io/astral-sh/uv:0.10 /uv /usr/local/bin/uv
ENV UV_COMPILE_BYTECODE=1 \
    UV_LINK_MODE=copy \
    UV_PYTHON_DOWNLOADS=never
WORKDIR /app
COPY pyproject.toml uv.lock .python-version ./
RUN --mount=type=cache,target=/root/.cache/uv \
    uv sync --frozen --no-dev --no-install-project --extra "${DEVICE}"
COPY src ./src
RUN --mount=type=cache,target=/root/.cache/uv \
    uv sync --frozen --no-dev --extra "${DEVICE}"

FROM python:3.12-slim-bookworm AS runtime
ARG DEVICE
RUN useradd --system --uid 10001 --create-home hornbill \
    && mkdir -p /cache && chown hornbill:hornbill /cache
COPY --from=build --chown=hornbill:hornbill /app /app
ENV PATH=/app/.venv/bin:$PATH \
    HORNBILL_ML_CACHE_DIR=/cache \
    HF_HOME=/cache/hf \
    HORNBILL_ML_DEVICE=auto \
    LD_LIBRARY_PATH=/app/.venv/lib/python3.12/site-packages/nvidia/cublas/lib:/app/.venv/lib/python3.12/site-packages/nvidia/cudnn/lib \
    HORNBILL_ML_IMAGE_DEVICE=${DEVICE}
USER hornbill
WORKDIR /app
VOLUME ["/cache"]
EXPOSE 3003
CMD ["hornbill-ml"]
