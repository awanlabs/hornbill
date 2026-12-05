# workers/ml — Python ML worker (planned)

Server-side captions with [faster-whisper](https://github.com/SYSTRAN/faster-whisper)
(CTranslate2, CUDA), run as its own image on the GPU node. Roadmap step 2.

- **Job kind:** `ml.transcribe`
- **Queue:** claims jobs from the same Postgres `jobs` table as the Rust workers,
  using the SQL documented in [`docs/architecture/03_job_queue.md`](../../docs/architecture/03_job_queue.md).
  There is no separate broker.
- **Output:** caption segments shaped like the browser worker's
  `transcribe(audio, language)` result, so the web editor's
  `TranscriptionProvider` can switch between `ServerWhisper` and
  `BrowserWhisper` without changing the UI.
- **Models:** `medium` or `large-v3-turbo` (int8) on 6 GB VRAM. Users speak Malay,
  English and Manglish, so prefer `medium` or larger.

Keep the Python surface limited to ML. Everything else belongs in Rust.
