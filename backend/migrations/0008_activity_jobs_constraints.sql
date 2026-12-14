-- Widen activity_jobs constraints to allow `cancelled` status and dedicated `llm` job kind
CREATE TABLE IF NOT EXISTS activity_jobs_v2 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('download', 'subtitle', 'llm', 'organize', 'sync')),
    title TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'running' CHECK (status IN ('running', 'completed', 'failed', 'cancelled')),
    progress REAL NOT NULL DEFAULT 0.0,
    summary TEXT,
    error_message TEXT,
    logs TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

INSERT INTO activity_jobs_v2 (id, kind, title, status, progress, summary, error_message, logs, created_at, updated_at)
SELECT
    id,
    CASE
        WHEN title LIKE 'LLM 双语翻译%' OR title LIKE 'LLM 英文兜底翻译%' OR title LIKE 'LLM 翻译%' THEN 'llm'
        ELSE kind
    END,
    title,
    status,
    progress,
    summary,
    error_message,
    COALESCE(logs, ''),
    created_at,
    updated_at
FROM activity_jobs;

DROP TABLE activity_jobs;
ALTER TABLE activity_jobs_v2 RENAME TO activity_jobs;

CREATE INDEX IF NOT EXISTS idx_activity_jobs_created_at ON activity_jobs(created_at DESC);
