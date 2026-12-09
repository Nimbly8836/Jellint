# Jellint Architecture

Jellint unifies media discovery, request management, torrent/RSS search, download tracking, hardlink-based organization, and subtitle fetching into a single Rust backend (`backend/`) and React SPA frontend (`frontend/`).

## Design Goals

1. **Single Unified Pipeline** — Movies, TV series, and Anime share the same lifecycle: `Discover → Request/Subscribe → Search (Torznab/RSS) → Download (Transmission) → Organize (Hardlink + Jellyfin naming) → Subtitles → Refresh Jellyfin`.
2. **Delegate Anti-Bot & Site Maintenance** — Instead of rebuilding Prowlarr or FlareSolverr, Jellint speaks standard **Torznab/Newznab** (for Prowlarr & Jackett) plus direct **RSS** feeds (ideal for Mikan / Nyaa / DMHY anime fansubs).
3. **First-Class Anime Without Bloating General Use** — TMDB is the single primary metadata source. Seasons support optional `episode_offset` (e.g., mapping absolute fansub episodes `13–24` to TMDB Season 2 `E01–E12`), `search_aliases`, and per-season RSS + fansub filters.
4. **Zero-Guess Post-Processing** — Every dispatched download records `torrent_hash -> (media_id, season_number, episode_number)` in SQLite. Ambiguous files are queued for one-click manual matching in the UI instead of silently misfiled.
5. **Pluggable Downloaders** — Built around an async `DownloadClient` trait. **Transmission RPC** ships first; qBittorrent / Aria2 plug into the same trait later.

## Repository Layout

```text
Jellint/
├── backend/                  # Rust (axum + sqlx/SQLite + tokio + utoipa)
│   ├── migrations/           # SQLite schema migrations
│   └── src/
│       ├── api/              # HTTP routes, OpenAPI spec, DTOs
│       ├── config.rs         # Env & runtime configuration
│       ├── db/               # SQLite pool & repositories
│       ├── domain/           # Core models (Media, Season, Episode, Download, Request)
│       ├── providers/        # External integrations:
│       │   ├── tmdb.rs       # Discovery, search, details, seasons
│       │   ├── jellyfin.rs   # Auth passthrough, library sync, refresh trigger
│       │   ├── torznab.rs    # Prowlarr / Jackett Torznab XML client
│       │   ├── rss.rs        # Generic RSS feed parser (anime fansubs)
│       │   ├── downloader/   # DownloadClient trait + Transmission RPC implementation
│       │   └── subtitle.rs   # Lightweight subtitle provider abstraction
│       └── engine/           # Pure business logic:
│           ├── parser.rs     # Release name parser (movies, TV, anime, fansubs)
│           ├── scorer.rs     # Quality / language / fansub scoring
│           ├── organizer.rs  # Hardlink & Jellyfin naming ([tmdbid-xxx])
│           └── scheduler.rs  # Background jobs (downloads, RSS, Jellyfin sync)
├── frontend/                 # Vite + React + TypeScript + Tailwind + shadcn/ui
│   └── src/
│       ├── components/       # Shared UI & layout components
│       ├── lib/              # Typed API client & utilities
│       └── pages/            # Discover, Requests, Downloads, Library, Settings
└── docs/
    └── architecture.md
```

## Core Data Model (SQLite)

- `settings` — Key-value JSON store for external service configs (TMDB, Jellyfin, Transmission, naming templates, organizer paths).
- `profiles` — Reusable scoring rules (presets: `General Media`, `Anime Fansub`).
- `indexers` — Configured `torznab` (Prowlarr/Jackett) and `rss` sources.
- `media_items` — Unified Movies & TV (`tmdb_id`, `media_type`, `is_anime`, `search_aliases`, `jellyfin_item_id`, `profile_id`).
- `seasons` — Per-season tracking (`monitored`, `episode_offset`, `rss_url`, `fansub_filter`).
- `episodes` — Per-episode state (`missing | downloading | available | ignored`, `file_path`).
- `requests` — User media requests (`requested_by`, `scope`, `status`).
- `download_tasks` — Active/completed downloads bound by `torrent_hash` to target media/season/episode.
- `unmatched_files` — Files that could not be unambiguously matched during organization, awaiting manual confirmation in UI.

## Naming & Organization Conventions

Default Jellyfin-compatible templates (hardlink first, copy fallback across filesystems):

- **Movie**: `{MoviesDir}/{Title} ({Year}) [tmdbid-{TmdbId}]/{Title} ({Year}) [tmdbid-{TmdbId}].{ext}`
- **Series**: `{SeriesDir}/{Title} ({Year}) [tmdbid-{TmdbId}]/Season {Season:02}/{Title} - S{Season:02}E{Episode:02}.{ext}`
- **Anime**: Uses `{AnimeDir}` when `is_anime = true` (falls back to `{SeriesDir}` if unset).

Including `[tmdbid-{TmdbId}]` lets Jellyfin identify items accurately without requiring NFO generation.

## Built-in Subtitle Engine (No External Bazarr Needed)

Instead of integrating an external Bazarr instance, Jellint builds the highest-value capabilities inspired by [`finalpi/bazarr`](https://github.com/finalpi/bazarr) directly into Rust:

- **Chinese & Anime Providers**: Built-in `SubtitleProvider` trait starting with **Assrt**, extensible to **SubDL**, **AnimeTosho**, **Tsukihime**, **SubtitleCat** (human uploads only), and **OpenSubtitles**.
- **Embedded Chinese Awareness & Anime ASS Cleaner (`engine/ass_cleaner.rs`)**: Detects embedded Chinese tracks to avoid overwriting quality fansub tracks; when extracting embedded ASS for translation, strips `\p1+` vector drawings, `\pos`/`\move` animated signs, OP/ED/Karaoke styles, and consecutive frame-by-frame duplicates.
- **Context-Aware LLM Fallback Translation**: OpenAI-compatible / Ollama batch translation generating 1080p styled bilingual `.ass` (`Target`, `Original`, and optional top-center `Note` for puns/cultural references), saved as low-priority `.llm.<lang>.ass` so external human subtitles can still upgrade it later.
- **Source Badges & Whole-Season Upload**: UI tracks `EMBEDDED` / `EXTERNAL` / `LLM` / `MISSING` states and supports batch drag-and-drop season uploads with automatic `[01]`/`S01E01` & `CHS`/`CHT` detection.

## Roadmap

- **Phase 1 (MVP Core Loop)**: Settings & health check, Jellyfin auth + library sync, TMDB discovery/details, Torznab/RSS search, manual grab to Transmission, completion watcher + hardlink organizer + Jellyfin refresh.
- **Phase 2 (Automation, Anime & Built-in Subtitles)**: Release parser + weighted scorer, scheduled missing-episode search, per-season anime RSS subscriptions + `episode_offset`, unmatched file manual-resolution UI, built-in Assrt/SubDL/AnimeTosho/Tsukihime subtitle fetching + ASS cleaner + OpenAI/Ollama bilingual ASS translation + whole-season drag-and-drop upload.
- **Phase 3 (Polish & Extensions)**: Multi-user request approval workflow, offline audio/embedded timing validation hook, qBittorrent / Aria2 downloader backends, notifications (Telegram / Webhook).
