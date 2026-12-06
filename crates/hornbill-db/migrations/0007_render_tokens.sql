-- Short-lived, read-only credentials for the chrome render engine: the
-- headless browser loads the export's media through the API as the export's
-- owner. Only sha256(token) is stored.
CREATE TABLE render_tokens (
    token_hash bytea PRIMARY KEY,
    export_id  uuid NOT NULL REFERENCES exports (id) ON DELETE CASCADE,
    owner_id   uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    expires_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX render_tokens_export_idx ON render_tokens (export_id);
