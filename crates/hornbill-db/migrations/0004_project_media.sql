-- Which assets a project uses, keyed by the editor's own media ids (the ids
-- referenced from the timeline document). Deleting either side removes the
-- link; an asset can be used by several projects.
CREATE TABLE project_media (
    project_id uuid NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    media_id   text NOT NULL CHECK (length(media_id) BETWEEN 1 AND 200),
    asset_id   uuid NOT NULL REFERENCES assets (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, media_id)
);

CREATE INDEX project_media_asset_idx ON project_media (asset_id);
