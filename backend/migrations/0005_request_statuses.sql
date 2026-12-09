-- Allow richer request lifecycle states (searching, downloading, no_results, failed)
CREATE TABLE IF NOT EXISTS requests_v2 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    media_id INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    requested_by TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT 'all',
    status TEXT NOT NULL DEFAULT 'searching',
    note TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

INSERT INTO requests_v2 (id, media_id, requested_by, scope, status, note, created_at, updated_at)
SELECT id, media_id, requested_by, scope, status, note, created_at, updated_at FROM requests;

DROP TABLE requests;
ALTER TABLE requests_v2 RENAME TO requests;
