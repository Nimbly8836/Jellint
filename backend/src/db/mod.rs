use std::path::Path;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;

use crate::config::AppConfig;
use crate::domain::{
    ActivityJob, AppSettings, AutopilotSettings, CreateIndexerInput, DownloadTask, Indexer,
    JellyfinSettings, MediaItem, MediaRequest, NotificationSettings, OrganizerSettings, Profile,
    QualitySettings, Season, SubtitleSettings, TmdbSettings, TransmissionSettings, UnmatchedFile,
};
use crate::error::AppResult;

#[derive(Clone)]
pub struct Database {
    pool: SqlitePool,
}

impl Database {
    pub async fn connect(db_path: &Path) -> AppResult<Self> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let options = SqliteConnectOptions::new()
            .filename(db_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(options)
            .await?;

        sqlx::migrate!("./migrations").run(&pool).await.map_err(|e| {
            crate::error::AppError::Internal(format!("database migration failed: {e}"))
        })?;

        // Clean up any zombie 'running' jobs left over from a previous server restart/crash
        let _ = sqlx::query(
            "UPDATE activity_jobs
             SET status = 'failed',
                 error_message = COALESCE(error_message, '任务因超时或服务重启已中断'),
                 updated_at = datetime('now')
             WHERE status = 'running'",
        )
        .execute(&pool)
        .await;

        Ok(Self { pool })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    // -----------------------------------------------------------------------
    // Settings
    // -----------------------------------------------------------------------

    async fn get_setting_json<T: serde::de::DeserializeOwned>(&self, key: &str) -> AppResult<Option<T>> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT value FROM settings WHERE key = ?")
                .bind(key)
                .fetch_optional(&self.pool)
                .await?;

        match row {
            Some((raw,)) => Ok(Some(serde_json::from_str(&raw)?)),
            None => Ok(None),
        }
    }

    async fn set_setting_json<T: serde::Serialize>(&self, key: &str, value: &T) -> AppResult<()> {
        let raw = serde_json::to_string(value)?;
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now'))
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = datetime('now')",
        )
        .bind(key)
        .bind(raw)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_app_settings(&self, defaults: &AppConfig) -> AppResult<AppSettings> {
        let tmdb = self
            .get_setting_json::<TmdbSettings>("tmdb")
            .await?
            .unwrap_or_default();
        let jellyfin = self
            .get_setting_json::<JellyfinSettings>("jellyfin")
            .await?
            .unwrap_or_default();
        let transmission = self
            .get_setting_json::<TransmissionSettings>("transmission")
            .await?
            .unwrap_or_else(|| TransmissionSettings {
                download_dir: defaults.default_download_dir.to_string_lossy().into_owned(),
                ..TransmissionSettings::default()
            });
        let organizer = self
            .get_setting_json::<OrganizerSettings>("organizer")
            .await?
            .unwrap_or_else(|| OrganizerSettings {
                movies_dir: defaults.default_movies_dir.to_string_lossy().into_owned(),
                series_dir: defaults.default_series_dir.to_string_lossy().into_owned(),
                anime_dir: defaults.default_anime_dir.to_string_lossy().into_owned(),
                ..OrganizerSettings::default()
            });
        let subtitles = self
            .get_setting_json::<SubtitleSettings>("subtitles")
            .await?
            .unwrap_or_default();
        let autopilot = self
            .get_setting_json::<AutopilotSettings>("autopilot")
            .await?
            .unwrap_or_default();
        let quality = self
            .get_setting_json::<QualitySettings>("quality")
            .await?
            .unwrap_or_default();
        let notifications = self
            .get_setting_json::<NotificationSettings>("notifications")
            .await?
            .unwrap_or_default();
        crate::engine::translation_quality::sync_notification_settings(&notifications);

        Ok(AppSettings {
            tmdb,
            jellyfin,
            transmission,
            organizer,
            subtitles,
            autopilot,
            quality,
            notifications,
        })
    }

    pub async fn save_app_settings(&self, settings: &AppSettings) -> AppResult<()> {
        self.set_setting_json("tmdb", &settings.tmdb).await?;
        self.set_setting_json("jellyfin", &settings.jellyfin).await?;
        self.set_setting_json("transmission", &settings.transmission)
            .await?;
        self.set_setting_json("organizer", &settings.organizer)
            .await?;
        self.set_setting_json("subtitles", &settings.subtitles)
            .await?;
        self.set_setting_json("autopilot", &settings.autopilot)
            .await?;
        self.set_setting_json("quality", &settings.quality).await?;
        self.set_setting_json("notifications", &settings.notifications)
            .await?;
        crate::engine::translation_quality::sync_notification_settings(&settings.notifications);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Dead-torrent blacklist (auto-cleanup & retry without re-pushing dead hashes)
    // -----------------------------------------------------------------------

    pub async fn list_dead_torrent_hashes(
        &self,
    ) -> AppResult<std::collections::HashMap<String, DeadTorrentRecord>> {
        let mut map = self
            .get_setting_json::<std::collections::HashMap<String, DeadTorrentRecord>>(
                "dead_torrent_hashes",
            )
            .await?
            .unwrap_or_default();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        // Auto-expire entries older than 30 days
        map.retain(|_, rec| now.saturating_sub(rec.recorded_at) <= 30 * 86_400);
        Ok(map)
    }

    pub async fn record_dead_torrent_hash(
        &self,
        hash: &str,
        media_id: Option<i64>,
        title: &str,
        reason: &str,
    ) -> AppResult<usize> {
        let key = hash.trim().to_lowercase();
        let mut map = self.list_dead_torrent_hashes().await?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if !key.is_empty() {
            map.insert(
                key,
                DeadTorrentRecord {
                    media_id,
                    title: title.to_string(),
                    reason: reason.to_string(),
                    recorded_at: now,
                },
            );
            self.set_setting_json("dead_torrent_hashes", &map).await?;
        }
        let recent_for_media = media_id
            .map(|mid| {
                map.values()
                    .filter(|r| {
                        r.media_id == Some(mid) && now.saturating_sub(r.recorded_at) <= 7 * 86_400
                    })
                    .count()
            })
            .unwrap_or(0);
        Ok(recent_for_media)
    }

    // -----------------------------------------------------------------------
    // Profiles
    // -----------------------------------------------------------------------

    pub async fn list_profiles(&self) -> AppResult<Vec<Profile>> {
        let rows = sqlx::query_as::<_, Profile>("SELECT * FROM profiles ORDER BY id ASC")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows)
    }

    // -----------------------------------------------------------------------
    // Indexers
    // -----------------------------------------------------------------------

    pub async fn list_indexers(&self) -> AppResult<Vec<Indexer>> {
        let rows = sqlx::query_as::<_, Indexer>(
            "SELECT * FROM indexers ORDER BY priority ASC, id ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn create_indexer(&self, input: &CreateIndexerInput) -> AppResult<Indexer> {
        let id = sqlx::query_scalar::<_, i64>(
            "INSERT INTO indexers (name, kind, url, api_key, categories, enabled, priority)
             VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(&input.name)
        .bind(&input.kind)
        .bind(&input.url)
        .bind(&input.api_key)
        .bind(&input.categories)
        .bind(input.enabled)
        .bind(input.priority)
        .fetch_one(&self.pool)
        .await?;

        let row = sqlx::query_as::<_, Indexer>("SELECT * FROM indexers WHERE id = ?")
            .bind(id)
            .fetch_one(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn delete_indexer(&self, id: i64) -> AppResult<bool> {
        let res = sqlx::query("DELETE FROM indexers WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    // -----------------------------------------------------------------------
    // Media & Requests
    // -----------------------------------------------------------------------

    pub async fn list_media(&self) -> AppResult<Vec<MediaItem>> {
        let rows = sqlx::query_as::<_, MediaItem>(
            "SELECT * FROM media_items ORDER BY updated_at DESC, id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn get_media(&self, id: i64) -> AppResult<Option<MediaItem>> {
        let row = sqlx::query_as::<_, MediaItem>("SELECT * FROM media_items WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_media(
        &self,
        tmdb_id: i64,
        media_type: &str,
        title: &str,
        original_title: Option<&str>,
        year: Option<i64>,
        overview: Option<&str>,
        poster_path: Option<&str>,
        backdrop_path: Option<&str>,
        is_anime: bool,
    ) -> AppResult<MediaItem> {
        sqlx::query(
            "INSERT INTO media_items
                (tmdb_id, media_type, title, original_title, year, overview, poster_path, backdrop_path, is_anime)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(tmdb_id, media_type) DO UPDATE SET
                title = excluded.title,
                original_title = COALESCE(excluded.original_title, media_items.original_title),
                year = COALESCE(excluded.year, media_items.year),
                overview = COALESCE(excluded.overview, media_items.overview),
                poster_path = COALESCE(excluded.poster_path, media_items.poster_path),
                backdrop_path = COALESCE(excluded.backdrop_path, media_items.backdrop_path),
                is_anime = excluded.is_anime,
                updated_at = datetime('now')",
        )
        .bind(tmdb_id)
        .bind(media_type)
        .bind(title)
        .bind(original_title)
        .bind(year)
        .bind(overview)
        .bind(poster_path)
        .bind(backdrop_path)
        .bind(is_anime)
        .execute(&self.pool)
        .await?;

        let item = sqlx::query_as::<_, MediaItem>(
            "SELECT * FROM media_items WHERE tmdb_id = ? AND media_type = ?",
        )
        .bind(tmdb_id)
        .bind(media_type)
        .fetch_one(&self.pool)
        .await?;

        Ok(item)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_jellyfin_media(
        &self,
        tmdb_id: i64,
        media_type: &str,
        title: &str,
        original_title: Option<&str>,
        year: Option<i64>,
        overview: Option<&str>,
        is_anime: bool,
        jellyfin_item_id: &str,
        library_path: Option<&str>,
        subtitle_status: &str,
        subtitle_summary: Option<&str>,
        naming_compliant: bool,
        suggested_path: Option<&str>,
    ) -> AppResult<MediaItem> {
        sqlx::query(
            "INSERT INTO media_items
                (tmdb_id, media_type, title, original_title, year, overview, is_anime, status,
                 jellyfin_item_id, library_path, subtitle_status, subtitle_summary, naming_compliant, suggested_path)
             VALUES (?, ?, ?, ?, ?, ?, ?, 'available', ?, ?, ?, ?, ?, ?)
             ON CONFLICT(tmdb_id, media_type) DO UPDATE SET
                title = excluded.title,
                original_title = COALESCE(excluded.original_title, media_items.original_title),
                year = COALESCE(excluded.year, media_items.year),
                overview = COALESCE(excluded.overview, media_items.overview),
                is_anime = excluded.is_anime,
                status = 'available',
                jellyfin_item_id = excluded.jellyfin_item_id,
                library_path = excluded.library_path,
                subtitle_status = CASE WHEN media_items.subtitle_status = 'ignored' THEN 'ignored' ELSE excluded.subtitle_status END,
                subtitle_summary = CASE WHEN media_items.subtitle_status = 'ignored' THEN media_items.subtitle_summary ELSE excluded.subtitle_summary END,
                naming_compliant = excluded.naming_compliant,
                suggested_path = excluded.suggested_path,
                updated_at = datetime('now')",
        )
        .bind(tmdb_id)
        .bind(media_type)
        .bind(title)
        .bind(original_title)
        .bind(year)
        .bind(overview)
        .bind(is_anime)
        .bind(jellyfin_item_id)
        .bind(library_path)
        .bind(subtitle_status)
        .bind(subtitle_summary)
        .bind(naming_compliant)
        .bind(suggested_path)
        .execute(&self.pool)
        .await?;

        let item = sqlx::query_as::<_, MediaItem>(
            "SELECT * FROM media_items WHERE tmdb_id = ? AND media_type = ?",
        )
        .bind(tmdb_id)
        .bind(media_type)
        .fetch_one(&self.pool)
        .await?;
        Ok(item)
    }

    pub async fn mark_media_renamed(&self, id: i64, new_path: &str) -> AppResult<MediaItem> {
        sqlx::query(
            "UPDATE media_items
             SET library_path = ?, naming_compliant = 1, suggested_path = ?, updated_at = datetime('now')
             WHERE id = ?",
        )
        .bind(new_path)
        .bind(new_path)
        .bind(id)
        .execute(&self.pool)
        .await?;

        let item = sqlx::query_as::<_, MediaItem>("SELECT * FROM media_items WHERE id = ?")
            .bind(id)
            .fetch_one(&self.pool)
            .await?;
        Ok(item)
    }

    pub async fn list_seasons(&self, media_id: i64) -> AppResult<Vec<Season>> {
        let rows = sqlx::query_as::<_, Season>(
            "SELECT * FROM seasons WHERE media_id = ? ORDER BY season_number ASC",
        )
        .bind(media_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn upsert_season(
        &self,
        media_id: i64,
        season_number: i64,
        episode_offset: i64,
        rss_url: Option<&str>,
        fansub_filter: Option<&str>,
    ) -> AppResult<Season> {
        sqlx::query(
            "INSERT INTO seasons (media_id, season_number, episode_offset, rss_url, fansub_filter)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(media_id, season_number) DO UPDATE SET
                episode_offset = excluded.episode_offset,
                rss_url = excluded.rss_url,
                fansub_filter = excluded.fansub_filter,
                updated_at = datetime('now')",
        )
        .bind(media_id)
        .bind(season_number)
        .bind(episode_offset)
        .bind(rss_url)
        .bind(fansub_filter)
        .execute(&self.pool)
        .await?;

        let row = sqlx::query_as::<_, Season>(
            "SELECT * FROM seasons WHERE media_id = ? AND season_number = ?",
        )
        .bind(media_id)
        .bind(season_number)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn list_requests(&self) -> AppResult<Vec<MediaRequest>> {
        let rows = sqlx::query_as::<_, MediaRequest>(
            "SELECT * FROM requests ORDER BY created_at DESC, id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn create_request(
        &self,
        media_id: i64,
        requested_by: &str,
        scope: &str,
        note: Option<&str>,
    ) -> AppResult<MediaRequest> {
        let id = sqlx::query_scalar::<_, i64>(
            "INSERT INTO requests (media_id, requested_by, scope, status, note)
             VALUES (?, ?, ?, 'searching', ?) RETURNING id",
        )
        .bind(media_id)
        .bind(requested_by)
        .bind(scope)
        .bind(note)
        .fetch_one(&self.pool)
        .await?;

        let row = sqlx::query_as::<_, MediaRequest>("SELECT * FROM requests WHERE id = ?")
            .bind(id)
            .fetch_one(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn get_request(&self, id: i64) -> AppResult<Option<MediaRequest>> {
        let row = sqlx::query_as::<_, MediaRequest>("SELECT * FROM requests WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn update_request_status(
        &self,
        id: i64,
        status: &str,
        note: Option<&str>,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE requests SET status = ?, note = ?, updated_at = datetime('now') WHERE id = ?",
        )
        .bind(status)
        .bind(note)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Marks open/failed/no_results requests for `media_id` as `downloading` after a manual grab
    /// pushes a torrent to Transmission, and advances `media_items.status` if not yet available.
    pub async fn mark_media_requests_downloading(
        &self,
        media_id: i64,
        raw_title: &str,
    ) -> AppResult<u64> {
        let note = format!("已手动推送至 Transmission：{raw_title}");
        let res = sqlx::query(
            "UPDATE requests
             SET status = 'downloading', note = ?, updated_at = datetime('now')
             WHERE media_id = ?
               AND status IN ('no_results', 'failed', 'searching', 'approved', 'pending', 'downloading')",
        )
        .bind(&note)
        .bind(media_id)
        .execute(&self.pool)
        .await?;

        let _ = sqlx::query(
            "UPDATE media_items
             SET status = 'downloading', updated_at = datetime('now')
             WHERE id = ? AND status NOT IN ('available', 'partial')",
        )
        .bind(media_id)
        .execute(&self.pool)
        .await;

        Ok(res.rows_affected())
    }

    // -----------------------------------------------------------------------
    // Downloads & Unmatched Files
    // -----------------------------------------------------------------------

    pub async fn list_downloads(&self) -> AppResult<Vec<DownloadTask>> {
        let rows = sqlx::query_as::<_, DownloadTask>(
            "SELECT * FROM download_tasks ORDER BY created_at DESC, id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn get_download(&self, id: i64) -> AppResult<Option<DownloadTask>> {
        let row = sqlx::query_as::<_, DownloadTask>("SELECT * FROM download_tasks WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn record_download(
        &self,
        torrent_hash: &str,
        downloader: &str,
        media_id: Option<i64>,
        season_number: Option<i64>,
        episode_number: Option<i64>,
        raw_title: &str,
        download_url: Option<&str>,
    ) -> AppResult<DownloadTask> {
        sqlx::query(
            "INSERT INTO download_tasks
                (torrent_hash, downloader, media_id, season_number, episode_number, raw_title, download_url, state)
             VALUES (?, ?, ?, ?, ?, ?, ?, 'downloading')
             ON CONFLICT(torrent_hash) DO UPDATE SET
                media_id = COALESCE(excluded.media_id, download_tasks.media_id),
                season_number = COALESCE(excluded.season_number, download_tasks.season_number),
                episode_number = COALESCE(excluded.episode_number, download_tasks.episode_number),
                updated_at = datetime('now')",
        )
        .bind(torrent_hash)
        .bind(downloader)
        .bind(media_id)
        .bind(season_number)
        .bind(episode_number)
        .bind(raw_title)
        .bind(download_url)
        .execute(&self.pool)
        .await?;

        let row = sqlx::query_as::<_, DownloadTask>(
            "SELECT * FROM download_tasks WHERE torrent_hash = ?",
        )
        .bind(torrent_hash)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn update_download_progress(
        &self,
        torrent_hash: &str,
        state: &str,
        progress: f64,
        error_message: Option<&str>,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE download_tasks
             SET state = ?, progress = ?, error_message = ?, updated_at = datetime('now')
             WHERE torrent_hash = ?",
        )
        .bind(state)
        .bind(progress)
        .bind(error_message)
        .bind(torrent_hash)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn list_unmatched(&self) -> AppResult<Vec<UnmatchedFile>> {
        let rows = sqlx::query_as::<_, UnmatchedFile>(
            "SELECT * FROM unmatched_files WHERE resolved = 0 ORDER BY created_at DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn get_unmatched_by_id(&self, id: i64) -> AppResult<Option<UnmatchedFile>> {
        let row = sqlx::query_as::<_, UnmatchedFile>(
            "SELECT * FROM unmatched_files WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn update_unmatched_suggestion(
        &self,
        id: i64,
        suggested_media_id: Option<i64>,
        suggested_season: Option<i64>,
        suggested_episode: Option<i64>,
        reason: &str,
    ) -> AppResult<UnmatchedFile> {
        sqlx::query(
            "UPDATE unmatched_files
             SET suggested_media_id = COALESCE(?, suggested_media_id),
                 suggested_season = ?,
                 suggested_episode = ?,
                 reason = ?
             WHERE id = ?",
        )
        .bind(suggested_media_id)
        .bind(suggested_season)
        .bind(suggested_episode)
        .bind(reason)
        .bind(id)
        .execute(&self.pool)
        .await?;

        self.get_unmatched_by_id(id)
            .await?
            .ok_or_else(|| crate::error::AppError::NotFound(format!("待确认记录 #{id} 不存在")))
    }

    pub async fn mark_unmatched_resolved(&self, id: i64) -> AppResult<()> {
        sqlx::query("UPDATE unmatched_files SET resolved = 1 WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Unified Activity / Task Jobs
    // -----------------------------------------------------------------------

    pub async fn start_job(&self, kind: &str, title: &str) -> AppResult<i64> {
        let ts = chrono::Local::now().format("%H:%M:%S");
        let initial_log = format!("[{ts}] 启动任务：{title}");
        let id = sqlx::query_scalar::<_, i64>(
            "INSERT INTO activity_jobs (kind, title, status, progress, summary, logs)
             VALUES (?, ?, 'running', 0.05, '准备中...', ?) RETURNING id",
        )
        .bind(kind)
        .bind(title)
        .bind(initial_log)
        .fetch_one(&self.pool)
        .await?;
        Ok(id)
    }

    pub async fn update_job_step(
        &self,
        id: i64,
        progress: f64,
        summary: &str,
        log_line: &str,
    ) -> AppResult<()> {
        let ts = chrono::Local::now().format("%H:%M:%S");
        let line = format!("\n[{ts}] {log_line}");
        sqlx::query(
            "UPDATE activity_jobs
             SET progress = ?, summary = ?, logs = logs || ?, updated_at = datetime('now')
             WHERE id = ?",
        )
        .bind(progress.clamp(0.0, 1.0))
        .bind(summary)
        .bind(line)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn finish_job(
        &self,
        id: i64,
        status: &str,
        summary: Option<&str>,
        error_message: Option<&str>,
    ) -> AppResult<()> {
        let ts = chrono::Local::now().format("%H:%M:%S");
        let tail = match (status, summary, error_message) {
            ("failed", _, Some(err)) => format!("\n[{ts}] ✗ 任务失败：{err}"),
            ("cancelled", _, _) => format!("\n[{ts}] ⏹ 任务已取消"),
            (_, Some(s), _) => format!("\n[{ts}] ✓ {s}"),
            _ => format!("\n[{ts}] 任务结束 ({status})"),
        };
        sqlx::query(
            "UPDATE activity_jobs
             SET status = ?, progress = CASE WHEN ? = 'cancelled' THEN progress ELSE 1.0 END,
                 summary = COALESCE(?, summary),
                 error_message = ?, logs = logs || ?, updated_at = datetime('now')
             WHERE id = ? AND status = 'running'",
        )
        .bind(status)
        .bind(status)
        .bind(summary)
        .bind(error_message)
        .bind(tail)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_job(&self, id: i64) -> AppResult<Option<ActivityJob>> {
        let row = sqlx::query_as::<_, ActivityJob>("SELECT * FROM activity_jobs WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn cancel_job(&self, id: i64) -> AppResult<bool> {
        let ts = chrono::Local::now().format("%H:%M:%S");
        let tail = format!("\n[{ts}] ⏹ 用户手动取消任务");
        let res = sqlx::query(
            "UPDATE activity_jobs
             SET status = 'cancelled',
                 summary = '已手动取消',
                 error_message = NULL,
                 logs = logs || ?,
                 updated_at = datetime('now')
             WHERE id = ? AND status = 'running'",
        )
        .bind(tail)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn delete_media(&self, id: i64) -> AppResult<bool> {
        // Detach/clean foreign references first so deletion never fails on FK constraints
        sqlx::query("DELETE FROM requests WHERE media_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        sqlx::query("UPDATE download_tasks SET media_id = NULL WHERE media_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        sqlx::query("UPDATE unmatched_files SET suggested_media_id = NULL WHERE suggested_media_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        sqlx::query("DELETE FROM subtitle_rejections WHERE media_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        let res = sqlx::query("DELETE FROM media_items WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn reset_job_for_retry(&self, id: i64, summary: &str) -> AppResult<bool> {
        let ts = chrono::Local::now().format("%H:%M:%S");
        let fresh_log = format!("[{ts}] ↻ 重新开始任务 #{id}：{summary}");
        let res = sqlx::query(
            "UPDATE activity_jobs
             SET status = 'running',
                 progress = 0.0,
                 summary = ?,
                 error_message = NULL,
                 logs = ?,
                 updated_at = datetime('now')
             WHERE id = ?",
        )
        .bind(summary)
        .bind(fresh_log)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn delete_job(&self, id: i64) -> AppResult<bool> {
        let res = sqlx::query("DELETE FROM activity_jobs WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn list_jobs(&self, limit: i64) -> AppResult<Vec<ActivityJob>> {
        let rows = sqlx::query_as::<_, ActivityJob>(
            "SELECT * FROM activity_jobs ORDER BY id DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn clear_finished_jobs(&self) -> AppResult<u64> {
        let res = sqlx::query("DELETE FROM activity_jobs WHERE status != 'running'")
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected())
    }

    pub async fn record_subtitle_rejection(
        &self,
        media_id: i64,
        video_fingerprint: &str,
        candidate_key: &str,
        content_sha256: Option<&str>,
        provider: &str,
        filename: &str,
        reason: &str,
        source: &str,
        verifier_version: i64,
    ) -> AppResult<()> {
        sqlx::query(
            "INSERT INTO subtitle_rejections
                (media_id, video_fingerprint, candidate_key, content_sha256, provider, filename, reason, source, verifier_version)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(video_fingerprint, candidate_key) DO UPDATE SET
                content_sha256 = COALESCE(excluded.content_sha256, subtitle_rejections.content_sha256),
                reason = excluded.reason,
                source = excluded.source,
                verifier_version = excluded.verifier_version,
                created_at = datetime('now')",
        )
        .bind(media_id)
        .bind(video_fingerprint)
        .bind(candidate_key)
        .bind(content_sha256)
        .bind(provider)
        .bind(filename)
        .bind(reason)
        .bind(source)
        .bind(verifier_version)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn list_subtitle_rejections_for_video(
        &self,
        video_fingerprint: &str,
        min_auto_version: i64,
    ) -> AppResult<Vec<SubtitleRejection>> {
        let rows = sqlx::query_as::<_, SubtitleRejection>(
            "SELECT id, media_id, video_fingerprint, candidate_key, content_sha256, provider, filename, reason, source, verifier_version, created_at
             FROM subtitle_rejections
             WHERE video_fingerprint = ?
               AND (source = 'user_rejected' OR verifier_version >= ?)
             ORDER BY id DESC",
        )
        .bind(video_fingerprint)
        .bind(min_auto_version)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn clear_subtitle_rejections_for_media(
        &self,
        media_id: i64,
        video_fingerprint: Option<&str>,
    ) -> AppResult<u64> {
        let res = if let Some(fp) = video_fingerprint.filter(|s| !s.trim().is_empty()) {
            sqlx::query("DELETE FROM subtitle_rejections WHERE media_id = ? AND video_fingerprint = ?")
                .bind(media_id)
                .bind(fp)
                .execute(&self.pool)
                .await?
        } else {
            sqlx::query("DELETE FROM subtitle_rejections WHERE media_id = ?")
                .bind(media_id)
                .execute(&self.pool)
                .await?
        };
        Ok(res.rows_affected())
    }

    pub async fn update_media_subtitle_status(
        &self,
        media_id: i64,
        subtitle_status: &str,
        subtitle_summary: Option<&str>,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE media_items SET subtitle_status = ?, subtitle_summary = ?, updated_at = datetime('now') WHERE id = ?",
        )
        .bind(subtitle_status)
        .bind(subtitle_summary)
        .bind(media_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_single_subtitle_rejection(
        &self,
        media_id: i64,
        candidate_key: &str,
    ) -> AppResult<u64> {
        let res = sqlx::query(
            "DELETE FROM subtitle_rejections WHERE media_id = ? AND candidate_key = ?",
        )
        .bind(media_id)
        .bind(candidate_key)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn record_llm_usage(
        &self,
        purpose: &str,
        model: &str,
        base_url: &str,
        media_title: Option<&str>,
        prompt_tokens: i64,
        completion_tokens: i64,
        total_tokens: i64,
        estimated: bool,
        latency_ms: i64,
        status: &str,
        error_message: Option<&str>,
    ) -> AppResult<()> {
        sqlx::query(
            "INSERT INTO llm_usage_logs
             (purpose, model, base_url, media_title, prompt_tokens, completion_tokens, total_tokens, estimated, latency_ms, status, error_message)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(purpose)
        .bind(model)
        .bind(base_url)
        .bind(media_title)
        .bind(prompt_tokens.max(0))
        .bind(completion_tokens.max(0))
        .bind(total_tokens.max(0))
        .bind(if estimated { 1 } else { 0 })
        .bind(latency_ms.max(0))
        .bind(status)
        .bind(error_message)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn list_llm_usage_logs(&self, limit: i64) -> AppResult<Vec<LlmUsageEvent>> {
        let rows = sqlx::query_as::<_, LlmUsageEvent>(
            "SELECT * FROM llm_usage_logs ORDER BY id DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn list_all_llm_usage_logs(&self) -> AppResult<Vec<LlmUsageEvent>> {
        let rows = sqlx::query_as::<_, LlmUsageEvent>(
            "SELECT * FROM llm_usage_logs ORDER BY id DESC LIMIT 10000",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn clear_llm_usage_logs(&self) -> AppResult<u64> {
        let res = sqlx::query("DELETE FROM llm_usage_logs")
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected())
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct LlmUsageEvent {
    pub id: i64,
    pub purpose: String,
    pub model: String,
    pub base_url: String,
    pub media_title: Option<String>,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub estimated: bool,
    pub latency_ms: i64,
    pub status: String,
    pub error_message: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeadTorrentRecord {
    pub media_id: Option<i64>,
    pub title: String,
    pub reason: String,
    pub recorded_at: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct SubtitleRejection {
    pub id: i64,
    pub media_id: i64,
    pub video_fingerprint: String,
    pub candidate_key: String,
    pub content_sha256: Option<String>,
    pub provider: String,
    pub filename: String,
    pub reason: String,
    pub source: String,
    pub verifier_version: i64,
    pub created_at: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn activity_jobs_migration_allows_llm_kind_and_cancelled_status() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("test.db");
        let db = Database::connect(&db_path).await.unwrap();

        let job_id = db
            .start_job("llm", "LLM 双语翻译：测试影片")
            .await
            .unwrap();
        assert!(db.cancel_job(job_id).await.unwrap());

        let job = db.get_job(job_id).await.unwrap().unwrap();
        assert_eq!(job.kind, "llm");
        assert_eq!(job.status, "cancelled");

        assert!(db.reset_job_for_retry(job_id, "重试测试").await.unwrap());
        let resumed = db.get_job(job_id).await.unwrap().unwrap();
        assert_eq!(resumed.status, "running");

        // Verify llm_usage_logs migration + record/list/clear roundtrip
        db.record_llm_usage(
            "translate",
            "gpt-6.2-sol",
            "https://example.com/v1",
            Some("测试影片"),
            450,
            320,
            770,
            false,
            1840,
            "ok",
            None,
        )
        .await
        .unwrap();
        let events = db.list_llm_usage_logs(10).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].model, "gpt-6.2-sol");
        assert_eq!(events[0].total_tokens, 770);
        assert_eq!(db.clear_llm_usage_logs().await.unwrap(), 1);
    }

    #[tokio::test]
    async fn manual_grab_transitions_no_results_request_to_downloading() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::connect(&dir.path().join("grab.db")).await.unwrap();
        let media = db
            .upsert_media(157583, "tv", "宇宙战舰大和号2205", None, Some(2024), None, None, None, true)
            .await
            .unwrap();
        let req = db
            .create_request(media.id, "admin", "all", Some("searching"))
            .await
            .unwrap();
        db.update_request_status(req.id, "no_results", Some("未搜到任何种子"))
            .await
            .unwrap();

        let updated = db
            .mark_media_requests_downloading(media.id, "[LowPower-Raws] Yamato 2205 BD 1080P")
            .await
            .unwrap();
        assert_eq!(updated, 1);

        let after_req = db.get_request(req.id).await.unwrap().unwrap();
        assert_eq!(after_req.status, "downloading");
        assert!(after_req
            .note
            .as_deref()
            .unwrap_or("")
            .contains("[LowPower-Raws] Yamato 2205 BD 1080P"));

        let after_media = db.get_media(media.id).await.unwrap().unwrap();
        assert_eq!(after_media.status, "downloading");
    }
}
