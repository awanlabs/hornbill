-- Server transcription (captions). The editor uploads its timeline mix as a
-- 16 kHz WAV; the ml worker sends it to the machine-learning service and
-- stores the segments here.
CREATE TYPE transcription_status AS ENUM ('queued', 'running', 'ready', 'failed', 'cancelled');
CREATE TYPE asr_backend AS ENUM ('faster-whisper', 'onnx');
CREATE TYPE asr_model AS ENUM ('whisper-tiny', 'whisper-small', 'whisper-medium', 'whisper-large-v3-turbo');

CREATE TABLE transcriptions (
    id                 uuid PRIMARY KEY,
    owner_id           uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    project_id         uuid REFERENCES projects (id) ON DELETE CASCADE,
    -- The uploaded WAV; removed once the transcription finishes.
    audio_path         text NOT NULL,
    audio_seconds      real NOT NULL CHECK (audio_seconds > 0),
    model              asr_model NOT NULL,
    -- NULL: the machine-learning service's default backend.
    backend_requested  asr_backend,
    backend_used       asr_backend,
    -- NULL: detect.
    language_requested text,
    language           text,
    word_timestamps    boolean NOT NULL DEFAULT false,
    status             transcription_status NOT NULL DEFAULT 'queued',
    progress           real CHECK (progress BETWEEN 0 AND 1),
    segments           jsonb,
    error              text,
    job_id             uuid REFERENCES jobs (id) ON DELETE SET NULL,
    created_at         timestamptz NOT NULL DEFAULT now(),
    finished_at        timestamptz
);

CREATE INDEX transcriptions_owner_idx ON transcriptions (owner_id, created_at DESC);
CREATE INDEX transcriptions_project_idx ON transcriptions (project_id, created_at DESC);
