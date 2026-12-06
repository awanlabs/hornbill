# ADR-013: Selectable render engines; the chrome engine reuses the editor

- **Status:** Accepted (2026-12-06)

## Context

Server export must produce the same video as the browser export. The
editor's rendering lives in the web app: the scene builder (TS) turns the
timeline into frame descriptors, the WASM compositor (Rust, wgpu on WebGL2)
draws them, and the audio mix comes from Web Audio. A Rust-only renderer is
the long-term goal, but it means porting the scene building, text, effects
and transitions. Until that's done it can't render every project.

## Decision

- The render worker has **engines** behind one trait (Strategy):
  - `chrome` is the default
  - `native` is experimental: it refuses documents it can't render faithfully
  - `auto` picks native when it supports the document, otherwise chrome
- It's set per worker (`HORNBILL_RENDER_ENGINE`, Helm `render.engine`) and can
  be overridden per export.
- **The chrome engine runs the editor's own renderer in headless Chromium:**
  - The worker starts a local HTTP **bridge** on `127.0.0.1` (random port,
    random secret) and opens `{web}/render/{exportId}#worker=…&secret=…&token=…`.
  - The page fetches the job (the export's document snapshot and preset) from
    the bridge.
  - It loads the media **originals** through the API with a **render token**,
    then composes `buildScene` + `CanvasRenderer` + `createTimelineAudioBuffer`,
    as the browser exporter does.
  - It posts raw RGBA frames and a WAV to the bridge. The worker pipes them
    into ffmpeg (NVENC or x264).
- **Render tokens:** created by the worker per export (`render_tokens`, sha256
  only). The API treats them as the export's owner, **GET/HEAD only**. They
  stop working when the export finishes or after 6 hours, and are revoked
  after the render.
- Secrets travel in the URL fragment, which is never sent to the web server.
- Chromium renders WebGL with SwiftShader (CPU) by default; `gpu` (Vulkan) is
  opt-in. The worker detects stalls (120 s without a frame), browser crashes,
  short frame counts and page errors. Page errors are permanent unless the
  page marks them as network trouble.

## Consequences

- Output matches the browser export, because it's literally the same code.
  The first real run rendered video (trim, retime and blur correct), image,
  text, sticker, graphic and audio.
- The render worker needs Chromium, so `hornbill-render` is its own image
  (amends ADR-004): the server image stays slim.
- The render page has to set up what the editor sets up at boot (effect,
  mask, sticker and graphic definitions, the GPU renderer, fonts). A new boot
  step in the editor must be mirrored there, or the render page fails loudly
  with "Unknown …".
- Speed: on a laptop CPU (SwiftShader) 640×360 renders at about 15 fps. 1080p
  on the homelab, and GPU mode, still need measuring (the spike).
- Raw frames cross a loopback HTTP connection (8 MB per 1080p frame). Fine
  locally; it's the main cost to watch.

## Alternatives considered

- **Native renderer only:** right long-term, wrong first step. It can't
  render every project yet, and silently wrong output is worse than slower.
- **Puppeteer/CDP screenshots:** base64 frames over the DevTools socket are
  far slower than raw POSTs, and it needs a Node runtime or a CDP client crate.
- **Encode in the browser (WebCodecs) and upload:** no NVENC in headless
  Chromium, and it would duplicate the browser path.
