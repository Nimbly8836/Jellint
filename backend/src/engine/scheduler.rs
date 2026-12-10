use std::path::Path;
use std::time::Duration;

use reqwest::Client;

use crate::config::AppConfig;
use crate::db::Database;
use crate::engine::organizer::{
    apply_episode_offset, build_destination_path, is_sample_or_extra, is_video_file,
    place_media_file,
};
use crate::engine::parser::parse_release_title;
use crate::providers::downloader::transmission::TransmissionClient;
use crate::providers::downloader::DownloadClient;
use crate::providers::jellyfin::JellyfinClient;

/// Spawns lightweight background loops for syncing download progress, organizing completed torrents,
/// and automatically grabbing high-scoring missing subtitles when enabled.
pub fn spawn_background_jobs(db: Database, config: AppConfig, http: Client) {
    let db_dl = db.clone();
    let cfg_dl = config.clone();
    let http_dl = http.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            interval.tick().await;
            if let Err(err) = poll_downloads_once(&db_dl, &cfg_dl, &http_dl).await {
                tracing::debug!(error = %err, "download sync tick skipped or failed");
            }
        }
    });

    // Periodic full Autopilot scheduler (interval configurable via autopilot.interval_minutes)
    tokio::spawn(async move {
        let mut last_run = tokio::time::Instant::now();
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let Ok(settings) = db.get_app_settings(&config).await else {
                continue;
            };
            if !settings.autopilot.enabled {
                continue;
            }
            let interval_secs = settings.autopilot.interval_minutes.clamp(10, 1440) * 60;
            if last_run.elapsed() < Duration::from_secs(interval_secs) {
                continue;
            }
            let has_running = db
                .list_jobs(20)
                .await
                .map(|jobs| {
                    jobs.iter()
                        .any(|j| j.status == "running" && j.title.contains("全自动巡检"))
                })
                .unwrap_or(false);
            if has_running {
                continue;
            }
            last_run = tokio::time::Instant::now();
            tracing::info!(
                interval_minutes = settings.autopilot.interval_minutes,
                "triggering scheduled Autopilot cycle"
            );
            let _ = http
                .post(format!(
                    "http://127.0.0.1:{}/api/autopilot/run",
                    config.bind.port()
                ))
                .send()
                .await;
        }
    });
}

pub async fn poll_downloads_once(
    db: &Database,
    config: &AppConfig,
    http: &Client,
) -> crate::error::AppResult<()> {
    let settings = db.get_app_settings(config).await?;
    if settings.transmission.url.trim().is_empty() {
        return Ok(());
    }

    let tasks = db.list_downloads().await?;
    let active_tasks: Vec<_> = tasks
        .into_iter()
        .filter(|t| matches!(t.state.as_str(), "queued" | "downloading" | "completed"))
        .collect();
    if active_tasks.is_empty() {
        return Ok(());
    }

    let client = TransmissionClient::new(http.clone(), settings.transmission.clone());
    let torrents = client.list_torrents().await?;

    let mut organized_any = false;

    for task in active_tasks {
        let Some(torrent) = torrents.iter().find(|t| t.hash == task.torrent_hash) else {
            continue;
        };

        if !torrent.is_finished {
            db.update_download_progress(&task.torrent_hash, "downloading", torrent.percent_done, None)
                .await?;
            continue;
        }

        // Torrent finished: organize if bound to a media item
        let Some(media_id) = task.media_id else {
            db.update_download_progress(&task.torrent_hash, "completed", 1.0, None)
                .await?;
            continue;
        };

        let Some(media) = db.get_media(media_id).await? else {
            db.update_download_progress(
                &task.torrent_hash,
                "needs_review",
                1.0,
                Some("linked media item no longer exists"),
            )
            .await?;
            continue;
        };

        let seasons = db.list_seasons(media.id).await?;
        let min_bytes = settings.organizer.min_video_size_mb * 1024 * 1024;
        let mut organized_count = 0usize;

        for file in &torrent.files {
            let source_path = Path::new(&torrent.download_dir).join(&file.name);
            if file.length < min_bytes || !is_video_file(&source_path) || is_sample_or_extra(&source_path) {
                continue;
            }
            if !source_path.exists() {
                continue;
            }

            let ext = source_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("mkv");

            let (season_num, ep_num) = if media.media_type == "movie" {
                (None, None)
            } else {
                let parsed = parse_release_title(&file.name);
                let season = task
                    .season_number
                    .or_else(|| parsed.season.map(i64::from))
                    .unwrap_or(1);
                let raw_ep = task
                    .episode_number
                    .or_else(|| parsed.episode.map(i64::from));

                let offset = seasons
                    .iter()
                    .find(|s| s.season_number == season)
                    .map(|s| s.episode_offset)
                    .unwrap_or(0);

                let mapped_ep = raw_ep.and_then(|e| apply_episode_offset(e, offset));
                (Some(season), mapped_ep)
            };

            if media.media_type == "tv" && ep_num.is_none() {
                // Record ambiguous file for manual UI confirmation instead of misfiling
                let _ = sqlx::query(
                    "INSERT OR IGNORE INTO unmatched_files
                        (download_task_id, source_path, file_size, suggested_media_id, suggested_season, reason)
                     VALUES (?, ?, ?, ?, ?, ?)",
                )
                .bind(task.id)
                .bind(source_path.to_string_lossy().as_ref())
                .bind(file.length as i64)
                .bind(media.id)
                .bind(season_num)
                .bind("could not parse episode number from filename")
                .execute(db.pool())
                .await;
                continue;
            }

            let dest = build_destination_path(&settings.organizer, &media, season_num, ep_num, ext);
            place_media_file(&source_path, &dest, settings.organizer.prefer_hardlink)?;
            organized_count += 1;
        }

        if organized_count > 0 {
            db.update_download_progress(&task.torrent_hash, "organized", 1.0, None)
                .await?;
            // Mark linked media available & linked requests completed
            let _ = sqlx::query(
                "UPDATE media_items SET status = 'available', updated_at = datetime('now') WHERE id = ?",
            )
            .bind(media.id)
            .execute(db.pool())
            .await;
            let _ = sqlx::query(
                "UPDATE requests SET status = 'completed', note = '下载完成并已硬链接入库', updated_at = datetime('now') WHERE media_id = ? AND status IN ('downloading', 'searching', 'approved')",
            )
            .bind(media.id)
            .execute(db.pool())
            .await;

            // Automatically trigger subtitle grab for newly organized media
            if settings.subtitles.auto_download {
                let _ = http
                    .post(format!(
                        "http://127.0.0.1:{}/api/subtitles/auto-grab",
                        config.bind.port()
                    ))
                    .json(&serde_json::json!({ "ids": [media.id], "background": true }))
                    .send()
                    .await;
            }
            organized_any = true;
        } else {
            db.update_download_progress(
                &task.torrent_hash,
                "needs_review",
                1.0,
                Some("no video files could be automatically matched"),
            )
            .await?;
        }
    }

    if organized_any && settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
        let jf = JellyfinClient::new(http.clone(), settings.jellyfin);
        if let Err(err) = jf.refresh_library().await {
            tracing::warn!(error = %err, "failed to trigger Jellyfin library refresh");
        }
    }

    Ok(())
}
