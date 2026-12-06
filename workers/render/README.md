# workers/render — `hornbill-render`

Server-side export, run with `HORNBILL_ROLE=render` (ideally on the GPU node).
It claims `render.export` jobs, renders the export's document snapshot with a
**render engine**, encodes with **NVENC** (or libx264), and publishes
`exports/{id}.mp4`.

## Engines (selectable)

| Engine | What | Status |
|---|---|---|
| `chrome` | Headless Chromium runs the editor's own renderer (web app `/render/{id}`); raw frames posted to the worker, piped to ffmpeg. Output matches the browser export | Default |
| `native` | Rust compositor (wgpu) reading the document directly | Experimental. Refuses documents it can't render faithfully |
| `auto` | `native` when it supports the document, else `chrome` | |

An engine that can't run here (no Chromium, no `HORNBILL_WEB_URL`, native not
built yet) is registered as unavailable: exports that need it fail with a
clear message instead of waiting forever. How chrome works: ADR-013.

## Settings

| Variable | Default | |
|---|---|---|
| `HORNBILL_RENDER_ENGINE` | `chrome` | engine for exports that don't choose one |
| `HORNBILL_RENDER_ENCODER` | `auto` | `auto` (NVENC if it works here), `nvenc`, `cpu` |
| `HORNBILL_NODE_NAME` | hostname | names the GPU slot `gpu:<node>`; set from the Kubernetes node name |
| `HORNBILL_GPU_SLOT` | derived | explicit slot name |
| `HORNBILL_FFMPEG` | `ffmpeg` | |
| `HORNBILL_WEB_URL` | unset | the web app as seen from this worker (chrome engine) |
| `HORNBILL_CHROME` | `chromium` | Chromium binary |
| `HORNBILL_CHROME_GL` | `swiftshader` | WebGL on the CPU, or `gpu` (Vulkan) |
| `HORNBILL_CHROME_FLAGS` | empty | extra flags, e.g. `--log-level=0` to log the page's console |

GPU jobs run one at a time per machine: the worker claims through the queue's
concurrency slot `gpu:<node>`, which the ML worker shares (see
`docs/architecture/03_job_queue.md`). At startup it detects the GPU
(`nvidia-smi`), test-encodes with `h264_nvenc`, and reports both to the
`workers` table, which feeds `/api/health`.

## Selftest

```bash
hornbill-render selftest                       # every working codec, 1080p, 300 frames
hornbill-render selftest --codec nvenc --size 1280x720 --frames 600
```

Prints one JSON line per codec (fps, bytes, error) and needs no database. In
Kubernetes:

```bash
kubectl -n hornbill exec deploy/hornbill-render -- hornbill-render selftest
```

In a container, NVENC needs `NVIDIA_DRIVER_CAPABILITIES` to include `video`
(the Helm chart sets it).
