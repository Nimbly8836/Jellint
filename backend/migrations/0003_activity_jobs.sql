-- Unified task / activity log for download, subtitle, organize, and sync operations
CREATE TABLE IF NOT EXISTS activity_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('download', 'subtitle', 'organize', 'sync')),
    title TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'running' CHECK (status IN ('running', 'completed', 'failed')),
    progress REAL NOT NULL DEFAULT 0.0,
    summary TEXT,
    error_message TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_activity_jobs_created_at ON activity_jobs(created_at DESC);
