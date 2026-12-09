-- Key-value JSON settings store (TMDB, Jellyfin, Transmission, Organizer, etc.)
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Scoring & quality profiles (General Media + Anime Fansub presets)
CREATE TABLE IF NOT EXISTS profiles (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    is_anime_default INTEGER NOT NULL DEFAULT 0,
    rules_json TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Torznab (Prowlarr/Jackett) and generic RSS indexers
CREATE TABLE IF NOT EXISTS indexers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('torznab', 'rss')),
    url TEXT NOT NULL,
    api_key TEXT,
    categories TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    priority INTEGER NOT NULL DEFAULT 50,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Unified movies & TV/anime catalog tracked by Jellint
CREATE TABLE IF NOT EXISTS media_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tmdb_id INTEGER NOT NULL,
    media_type TEXT NOT NULL CHECK (media_type IN ('movie', 'tv')),
    title TEXT NOT NULL,
    original_title TEXT,
    year INTEGER,
    overview TEXT,
    poster_path TEXT,
    backdrop_path TEXT,
    is_anime INTEGER NOT NULL DEFAULT 0,
    monitored INTEGER NOT NULL DEFAULT 1,
    status TEXT NOT NULL DEFAULT 'wanted' CHECK (status IN ('wanted', 'downloading', 'partial', 'available')),
    jellyfin_item_id TEXT,
    search_aliases_json TEXT NOT NULL DEFAULT '[]',
    profile_id INTEGER REFERENCES profiles(id) ON DELETE SET NULL,
    library_path TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (tmdb_id, media_type)
);

-- Per-season tracking (with optional anime episode_offset & dedicated RSS feed)
CREATE TABLE IF NOT EXISTS seasons (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    media_id INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    season_number INTEGER NOT NULL,
    monitored INTEGER NOT NULL DEFAULT 1,
    episode_offset INTEGER NOT NULL DEFAULT 0,
    rss_url TEXT,
    fansub_filter TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (media_id, season_number)
);

-- Per-episode state
CREATE TABLE IF NOT EXISTS episodes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    season_id INTEGER NOT NULL REFERENCES seasons(id) ON DELETE CASCADE,
    episode_number INTEGER NOT NULL,
    title TEXT,
    air_date TEXT,
    status TEXT NOT NULL DEFAULT 'missing' CHECK (status IN ('missing', 'downloading', 'available', 'ignored')),
    file_path TEXT,
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (season_id, episode_number)
);

-- Media requests (Jellyseerr-style)
CREATE TABLE IF NOT EXISTS requests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    media_id INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    requested_by TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT 'all',
    status TEXT NOT NULL DEFAULT 'approved' CHECK (status IN ('pending', 'approved', 'declined', 'completed')),
    note TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Dispatched torrent tasks bound by torrent_hash to target media
CREATE TABLE IF NOT EXISTS download_tasks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    torrent_hash TEXT NOT NULL UNIQUE,
    downloader TEXT NOT NULL DEFAULT 'transmission',
    media_id INTEGER REFERENCES media_items(id) ON DELETE SET NULL,
    season_number INTEGER,
    episode_number INTEGER,
    raw_title TEXT NOT NULL,
    download_url TEXT,
    state TEXT NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'downloading', 'completed', 'organized', 'needs_review', 'failed')),
    progress REAL NOT NULL DEFAULT 0.0,
    error_message TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Files that could not be unambiguously matched during organization
CREATE TABLE IF NOT EXISTS unmatched_files (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    download_task_id INTEGER REFERENCES download_tasks(id) ON DELETE SET NULL,
    source_path TEXT NOT NULL UNIQUE,
    file_size INTEGER NOT NULL DEFAULT 0,
    suggested_media_id INTEGER REFERENCES media_items(id) ON DELETE SET NULL,
    suggested_season INTEGER,
    suggested_episode INTEGER,
    reason TEXT NOT NULL,
    resolved INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Seed default scoring profiles
INSERT OR IGNORE INTO profiles (name, is_anime_default, rules_json) VALUES
(
    'General Media',
    0,
    '{"preferred_resolutions":["2160p","1080p"],"preferred_groups":[],"preferred_languages":["zh","chs","cht","multi"],"excluded_terms":["cam","ts","telesync","hc","hdcam"],"min_seeders":1,"prefer_hdr":true}'
),
(
    'Anime Fansub',
    1,
    '{"preferred_resolutions":["1080p","2160p"],"preferred_groups":["LoliHouse","ANi","Sakurato","Nekomoe kissaten","SweetSub","Vmoe"],"preferred_languages":["chs","cht","zh","jpn"],"excluded_terms":["raw","cam","720p"],"min_seeders":1,"prefer_hdr":false}'
);
