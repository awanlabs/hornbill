# 06 — Client fallback (server GPU vs browser)

Server rendering and captions are the main path; the browser (WebCodecs export,
transformers.js Whisper) is the fallback. With mobile planned, the server path
must be the one that works best.

## Policy

1. **Decide before the job starts.** Call `GET /api/health` and check
   `status`, `queue.depth` and `gpu`, then choose the path up front.
2. **Fall back only on infrastructure errors:** server unreachable, timeout,
   5xx, GPU out of memory, queue full.
3. **Never fall back on input errors** (4xx: invalid project, unsupported
   codec). Show the real error instead.
4. **Mid-job failure:** retry on the server once, then *ask the user* before
   switching to the browser.
5. **Always tell the user** when the fallback is used, e.g. "Server busy,
   exporting on your device. This may be slower."
6. **Don't promise identical output.** Captions and encoders differ between the
   two paths.
7. **Measure.** Send fallback-rate metrics to Grafana.

## Shape in the web client

The UI depends on an interface; a capability check picks the implementation.
There is no `try/catch` fallback scattered through components.

```ts
interface ExportProvider { export(args: ExportArgs): Promise<ExportResult> }
// ServerNvenc | BrowserWebCodecs

interface TranscriptionProvider { transcribe(args: TranscribeArgs): Promise<Segment[]> }
// ServerWhisper | BrowserWhisper (existing worker: init(modelId) → transcribe(audio, language))
```

This relies on the server's status codes being exact; see
[04 API contract](04_api_contract.md#errors).
