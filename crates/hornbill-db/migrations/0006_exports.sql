-- Server export: exports, GPU concurrency slots for the job queue, and a
-- worker capability registry (feeds /api/health's gpu field).

-- Concurrency keys. A job with a concurrency_key (e.g. 'gpu') can only be
-- claimed by a worker that holds a slot for that key (e.g. 'gpu:haziq-homelab'),
-- and only while fewer than max_running jobs run in that slot. The slot is
-- recorded on the job when it is claimed.
ALTER TABLE jobs
    ADD COLUMN concurrency_key  text,
    ADD COLUMN concurrency_slot text;

CREATE INDEX jobs_running_slot_idx ON jobs (concurrency_slot) WHERE status = 'running';

-- Slots without a row allow one running job.
CREATE TABLE concurrency_limits (
    slot        text PRIMARY KEY,
    max_running integer NOT NULL CHECK (max_running > 0)
);

-- Workers report what they can do while they run.
CREATE TABLE workers (
    id           text PRIMARY KEY,
    role         text NOT NULL,
    capabilities jsonb NOT NULL DEFAULT '{}'::jsonb,
    started_at   timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz NOT NULL DEFAULT now()
);

CREATE TYPE export_status AS ENUM ('queued', 'rendering', 'ready', 'failed', 'cancelled');
CREATE TYPE render_engine AS ENUM ('chrome', 'native', 'auto');
CREATE TYPE video_encoder AS ENUM ('auto', 'nvenc', 'cpu');

CREATE TABLE exports (
    id               uuid PRIMARY KEY,
    owner_id         uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    project_id       uuid NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    -- The revision that is rendered, and a copy of its document: revisions
    -- are pruned on save, and later saves must not change the export.
    project_version  integer NOT NULL CHECK (project_version >= 1),
    document         jsonb NOT NULL,
    preset           jsonb NOT NULL,
    -- NULL: use the render worker's configured default
    -- (HORNBILL_RENDER_ENGINE / HORNBILL_RENDER_ENCODER).
    engine_requested render_engine,
    encoder_requested video_encoder,
    engine_used      render_engine,
    encoder_used     video_encoder,
    status           export_status NOT NULL DEFAULT 'queued',
    progress         real CHECK (progress BETWEEN 0 AND 1),
    output_path      text,
    size_bytes       bigint,
    error            text,
    job_id           uuid REFERENCES jobs (id) ON DELETE SET NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    finished_at      timestamptz
);

CREATE INDEX exports_owner_idx ON exports (owner_id, created_at DESC);
CREATE INDEX exports_project_idx ON exports (project_id, created_at DESC);
