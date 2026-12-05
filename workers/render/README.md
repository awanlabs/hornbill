# workers/render — `hornbill-render`

Final export on the GPU, run with `HORNBILL_ROLE=render` on the GPU node. It
registers no handlers yet: the binary connects, idles and shuts down cleanly so
deployment wiring can be tested early.

## Plan

- **Phase 1 (roadmap step 3):** handle `render.export` by driving the web
  editor's scene exporter in headless Chrome and piping frames to
  `ffmpeg -c:v h264_nvenc`. Progress goes to `jobs.progress`; results to an
  `exports` table.
- **Phase 2 (roadmap step 5):** replace headless Chrome with the native wgpu
  compositor from `rust/crates/` (the same code the browser runs via WASM),
  reading the `hornbill-timeline` document directly.

The GTX 1060 is shared with the ml worker; run one GPU job at a time (a queue
concurrency key is planned, see `docs/architecture/03_job_queue.md`).
