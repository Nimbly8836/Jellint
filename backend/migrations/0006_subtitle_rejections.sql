CREATE TABLE IF NOT EXISTS subtitle_rejections (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    media_id INTEGER NOT NULL,
    video_fingerprint TEXT NOT NULL,
    candidate_key TEXT NOT NULL,
    content_sha256 TEXT,
    provider TEXT NOT NULL,
    filename TEXT NOT NULL,
    reason TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT 'auto_timing',
    verifier_version INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE(video_fingerprint, candidate_key)
);

CREATE INDEX IF NOT EXISTS idx_subtitle_rejections_fp ON subtitle_rejections(video_fingerprint);
CREATE INDEX IF NOT EXISTS idx_subtitle_rejections_sha ON subtitle_rejections(video_fingerprint, content_sha256);
CREATE INDEX IF NOT EXISTS idx_subtitle_rejections_media ON subtitle_rejections(media_id);
