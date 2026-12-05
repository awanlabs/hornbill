-- Uploaded media (originals), their derived files, and in-progress
-- resumable (tus) uploads.

CREATE TYPE asset_kind AS ENUM ('video', 'image', 'audio');
CREATE TYPE asset_status AS ENUM ('processing', 'ready', 'failed');

-- One row per original. Content-addressed: the same bytes uploaded twice by
-- the same owner are one asset.
CREATE TABLE assets (
    id                uuid PRIMARY KEY,
    owner_id          uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    checksum          text NOT NULL CHECK (checksum ~ '^[0-9a-f]{64}$'),
    original_path     text NOT NULL,
    original_filename text NOT NULL,
    mime              text NOT NULL,
    kind              asset_kind NOT NULL,
    size_bytes        bigint NOT NULL CHECK (size_bytes >= 0),
    status            asset_status NOT NULL DEFAULT 'processing',
    error             text,
    -- Filled in by the media.probe job.
    duration_ms       bigint CHECK (duration_ms >= 0),
    width             integer CHECK (width > 0),
    height            integer CHECK (height > 0),
    fps_num           integer CHECK (fps_num > 0),
    fps_den           integer CHECK (fps_den > 0),
    codec             text,
    has_audio         boolean,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (owner_id, checksum)
);

CREATE INDEX assets_owner_created_idx ON assets (owner_id, created_at DESC);

-- Files derived from an original by the media worker.
CREATE TABLE asset_files (
    asset_id   uuid NOT NULL REFERENCES assets (id) ON DELETE CASCADE,
    kind       text NOT NULL CHECK (kind IN ('proxy', 'thumbnail', 'waveform', 'filmstrip')),
    path       text NOT NULL,
    mime       text NOT NULL,
    size_bytes bigint NOT NULL CHECK (size_bytes >= 0),
    width      integer CHECK (width > 0),
    height     integer CHECK (height > 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (asset_id, kind)
);

-- Resumable uploads in progress (tus). The bytes are staged at
-- uploads/{id} under the storage root until the upload completes.
CREATE TABLE uploads (
    id             uuid PRIMARY KEY,
    owner_id       uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    length         bigint NOT NULL CHECK (length >= 0),
    received_bytes bigint NOT NULL DEFAULT 0,
    filename       text NOT NULL,
    mime           text NOT NULL,
    -- Set when the upload has been turned into an asset.
    asset_id       uuid REFERENCES assets (id) ON DELETE SET NULL,
    expires_at     timestamptz NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now(),
    CHECK (received_bytes BETWEEN 0 AND length)
);

CREATE INDEX uploads_expiry_idx ON uploads (expires_at) WHERE asset_id IS NULL;

ALTER TABLE projects
    ADD CONSTRAINT projects_cover_asset_fk
    FOREIGN KEY (cover_asset_id) REFERENCES assets (id) ON DELETE SET NULL;
