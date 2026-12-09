-- Track subtitle & naming audit metadata for existing Jellyfin library items
ALTER TABLE media_items ADD COLUMN subtitle_status TEXT NOT NULL DEFAULT 'unknown';
ALTER TABLE media_items ADD COLUMN subtitle_summary TEXT;
ALTER TABLE media_items ADD COLUMN naming_compliant INTEGER NOT NULL DEFAULT 0;
ALTER TABLE media_items ADD COLUMN suggested_path TEXT;
