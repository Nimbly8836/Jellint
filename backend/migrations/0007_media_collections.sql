ALTER TABLE media_items ADD COLUMN collection_id INTEGER;
ALTER TABLE media_items ADD COLUMN collection_name TEXT;

CREATE INDEX IF NOT EXISTS idx_media_items_collection ON media_items(collection_name);
