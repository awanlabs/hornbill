-- Thumbnail for project listings, copied from document.metadata.thumbnail on
-- every save (a data URL today; moves to asset storage with uploads).
ALTER TABLE projects ADD COLUMN thumbnail text;
