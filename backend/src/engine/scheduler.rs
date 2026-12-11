use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Client;

use crate::config::AppConfig;
use crate::db::Database;
use crate::domain::{AppSettings, DownloadTask};
use crate::engine::organizer::{
    apply_episode_offset, build_destination_path, is_sample_or_extra, is_video_file,
    map_remote_path_to_local, place_media_file, LinkMode,
};
use crate::engine::parser::parse_release_title;
use crate::providers::downloader::transmission::TransmissionClient;
use crate::providers::downloader::{DownloadClient, TorrentInfo};
use crate::providers::jellyfin::JellyfinClient;
use crate::providers::tmdb::TmdbClient;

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

fn normalize_match_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Attempts to resolve and persist `download_tasks.media_id` for manually grabbed torrents:
/// 1) Matches parsed release title/year against existing `media_items` (preferring `wanted` / unlinked rows).
/// 2) Falls back to TMDB search + upsert if configured.
async fn resolve_or_bind_media_for_download(
    db: &Database,
    http: &Client,
    settings: &AppSettings,
    task: &DownloadTask,
    torrent: &TorrentInfo,
) -> crate::error::AppResult<Option<i64>> {
    let parsed_raw = parse_release_title(&task.raw_title);
    let parsed_tor = parse_release_title(&torrent.name);
    let title_query = if !parsed_raw.title.trim().is_empty() {
        parsed_raw.title.trim().to_string()
    } else {
        parsed_tor.title.trim().to_string()
    };
    if title_query.is_empty() {
        return Ok(None);
    }

    let parsed_year = parsed_raw.year.or(parsed_tor.year).map(i64::from);
    let looks_tv = parsed_raw.season.is_some()
        || parsed_raw.episode.is_some()
        || parsed_raw.is_season_pack
        || parsed_tor.season.is_some()
        || parsed_tor.episode.is_some()
        || parsed_tor.is_season_pack
        || torrent
            .files
            .iter()
            .filter(|f| is_video_file(Path::new(&f.name)) && !is_sample_or_extra(Path::new(&f.name)))
            .count()
            > 1;

    let norm_query = normalize_match_key(&title_query);
    if !norm_query.is_empty() {
        let all_media = db.list_media().await.unwrap_or_default();
        let mut best: Option<(i32, i64)> = None;
        for m in &all_media {
            let mut score = 0i32;
            let nt = normalize_match_key(&m.title);
            let no = m
                .original_title
                .as_deref()
                .map(normalize_match_key)
                .unwrap_or_default();
            if nt == norm_query || (!no.is_empty() && no == norm_query) {
                score += 100;
            } else if (!nt.is_empty() && (nt.contains(&norm_query) || norm_query.contains(&nt)))
                || (!no.is_empty() && (no.contains(&norm_query) || norm_query.contains(&no)))
            {
                score += 65;
            } else {
                continue;
            }
            if let (Some(py), Some(my)) = (parsed_year, m.year) {
                if py == my {
                    score += 30;
                } else if (py - my).abs() > 2 {
                    score -= 40;
                }
            }
            if (looks_tv && m.media_type == "tv") || (!looks_tv && m.media_type == "movie") {
                score += 20;
            }
            if m.status == "wanted" || m.library_path.is_none() {
                score += 15;
            }
            if score >= 80 && best.is_none_or(|(bs, _)| score > bs) {
                best = Some((score, m.id));
            }
        }

        if let Some((_, media_id)) = best {
            let _ = sqlx::query("UPDATE download_tasks SET media_id = ? WHERE id = ?")
                .bind(media_id)
                .bind(task.id)
                .execute(db.pool())
                .await;
            tracing::info!(
                task_id = task.id,
                media_id,
                title = %title_query,
                "auto-bound manual download task to existing media item"
            );
            return Ok(Some(media_id));
        }
    }

    // Fallback: search TMDB if API key is configured
    if !settings.tmdb.api_key.trim().is_empty() {
        let tmdb = TmdbClient::new(http.clone(), settings.tmdb.clone());
        if let Ok(results) = tmdb.search_multi(&title_query, 1).await {
            let expected_type = if looks_tv { "tv" } else { "movie" };
            let chosen = results
                .iter()
                .find(|r| {
                    r.media_type == expected_type
                        && parsed_year.is_none_or(|py| {
                            r.release_date
                                .as_deref()
                                .and_then(|d| d.get(0..4))
                                .and_then(|y| y.parse::<i64>().ok())
                                .is_none_or(|ry| (ry - py).abs() <= 1)
                        })
                })
                .or_else(|| results.first());

            if let Some(hit) = chosen {
                let year = hit
                    .release_date
                    .as_deref()
                    .and_then(|d| d.get(0..4))
                    .and_then(|y| y.parse::<i64>().ok());
                if let Ok(media) = db
                    .upsert_media(
                        hit.tmdb_id,
                        &hit.media_type,
                        &hit.title,
                        hit.original_title.as_deref(),
                        year,
                        Some(&hit.overview),
                        hit.poster_path.as_deref(),
                        hit.backdrop_path.as_deref(),
                        hit.is_anime,
                    )
                    .await
                {
                    let _ = sqlx::query("UPDATE download_tasks SET media_id = ? WHERE id = ?")
                        .bind(media.id)
                        .bind(task.id)
                        .execute(db.pool())
                        .await;
                    tracing::info!(
                        task_id = task.id,
                        media_id = media.id,
                        tmdb_id = hit.tmdb_id,
                        title = %hit.title,
                        "auto-bound manual download task via TMDB lookup"
                    );
                    return Ok(Some(media.id));
                }
            }
        }
    }

    Ok(None)
}

#[derive(Debug, Clone)]
pub struct OrganizeDownloadOutcome {
    pub state: String,
    pub organized_count: usize,
    pub link_mode: Option<LinkMode>,
    pub destination: Option<String>,
    pub message: String,
}

/// Organizes a single finished download task into the media library using Transmission
/// remote->local path mapping, updates DB media/request records, and triggers auto-grab subtitles.
pub async fn organize_download_task(
    db: &Database,
    config: &AppConfig,
    http: &Client,
    settings: &AppSettings,
    task: &DownloadTask,
    torrent: &TorrentInfo,
) -> crate::error::AppResult<OrganizeDownloadOutcome> {
    if !torrent.is_finished {
        db.update_download_progress(&task.torrent_hash, "downloading", torrent.percent_done, None)
            .await?;
        return Ok(OrganizeDownloadOutcome {
            state: "downloading".to_string(),
            organized_count: 0,
            link_mode: None,
            destination: None,
            message: format!("任务尚未下载完成（{:.1}%）", torrent.percent_done * 100.0),
        });
    }

    // Torrent finished: resolve media_id (or auto-match by title/TMDB for manual grabs!)
    let resolved_media_id = match task.media_id {
        Some(id) => Some(id),
        None => resolve_or_bind_media_for_download(db, http, settings, task, torrent).await?,
    };

    let Some(media_id) = resolved_media_id else {
        db.update_download_progress(&task.torrent_hash, "completed", 1.0, None)
            .await?;
        return Ok(OrganizeDownloadOutcome {
            state: "completed".to_string(),
            organized_count: 0,
            link_mode: None,
            destination: None,
            message: "下载已完成（未能自动匹配对应媒体条目，请在请求/发现页发起或手动入库）".to_string(),
        });
    };

    let Some(media) = db.get_media(media_id).await? else {
        let msg = "关联的媒体条目已不存在".to_string();
        db.update_download_progress(&task.torrent_hash, "needs_review", 1.0, Some(&msg))
            .await?;
        return Ok(OrganizeDownloadOutcome {
            state: "needs_review".to_string(),
            organized_count: 0,
            link_mode: None,
            destination: None,
            message: msg,
        });
    };

    let local_download_dir = map_remote_path_to_local(
        &torrent.download_dir,
        &settings.transmission.remote_path_prefix,
        &settings.transmission.local_path_prefix,
    );

    let seasons = db.list_seasons(media.id).await?;
    let min_bytes = settings.organizer.min_video_size_mb * 1024 * 1024;
    let mut organized_count = 0usize;
    let mut candidate_videos = 0usize;
    let mut missing_paths: Vec<String> = Vec::new();
    let mut last_dest: Option<PathBuf> = None;
    let mut last_mode: Option<LinkMode> = None;

    for file in &torrent.files {
        let source_path = Path::new(&local_download_dir).join(&file.name);
        if file.length < min_bytes || !is_video_file(&source_path) || is_sample_or_extra(&source_path) {
            continue;
        }
        candidate_videos += 1;
        if !source_path.exists() {
            missing_paths.push(source_path.to_string_lossy().into_owned());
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
        let src_clone = source_path.clone();
        let dest_clone = dest.clone();
        let prefer_hardlink = settings.organizer.prefer_hardlink;
        let mode = tokio::task::spawn_blocking(move || {
            place_media_file(&src_clone, &dest_clone, prefer_hardlink)
        })
        .await
        .map_err(|e| crate::error::AppError::Internal(format!("整理文件线程异常: {e}")))??;

        organized_count += 1;
        last_dest = Some(dest);
        last_mode = Some(mode);
    }

    if organized_count > 0 {
        db.update_download_progress(&task.torrent_hash, "organized", 1.0, None)
            .await?;

        // Record the organized local library path immediately so Library & Subtitle auto-grab can use it
        let recorded_library_path = last_dest.as_ref().map(|dest| {
            if media.media_type == "movie" {
                dest.to_string_lossy().into_owned()
            } else {
                // Series/Anime root folder: parent of SeasonXX
                dest.parent()
                    .and_then(|season_dir| season_dir.parent())
                    .unwrap_or(dest.as_path())
                    .to_string_lossy()
                    .into_owned()
            }
        });

        let _ = sqlx::query(
            "UPDATE media_items
             SET status = 'available',
                 library_path = COALESCE(?, library_path),
                 naming_compliant = 1,
                 suggested_path = NULL,
                 updated_at = datetime('now')
             WHERE id = ?",
        )
        .bind(recorded_library_path.as_deref())
        .bind(media.id)
        .execute(db.pool())
        .await;

        let mode_label = match last_mode {
            Some(LinkMode::Hardlink) => "硬链接",
            Some(LinkMode::Copy) => "复制",
            None => "整理",
        };
        let note = format!("下载完成并已{mode_label}入库（{organized_count} 个文件）");
        let _ = sqlx::query(
            "UPDATE requests SET status = 'completed', note = ?, updated_at = datetime('now')
             WHERE media_id = ? AND status IN ('downloading', 'searching', 'approved', 'pending', 'failed', 'no_results')",
        )
        .bind(&note)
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

        let dest_str = last_dest.map(|p| p.to_string_lossy().into_owned());
        Ok(OrganizeDownloadOutcome {
            state: "organized".to_string(),
            organized_count,
            link_mode: last_mode,
            destination: dest_str.clone(),
            message: match dest_str {
                Some(d) => format!("已{mode_label}入库 {organized_count} 个文件 → {d}"),
                None => note,
            },
        })
    } else {
        let err_msg = if !missing_paths.is_empty() {
            format!(
                "本机找不到源视频：{}（Transmission 报告目录：{}，请检查「设置 → Transmission」下载目录与路径前缀映射）",
                missing_paths[0], torrent.download_dir
            )
        } else if candidate_videos == 0 {
            format!(
                "种子内未找到符合最小体积要求（≥{} MB）的视频文件",
                settings.organizer.min_video_size_mb
            )
        } else {
            "未能自动解析剧集编号，已记录到「媒体库 → 待人工确认」".to_string()
        };

        db.update_download_progress(&task.torrent_hash, "needs_review", 1.0, Some(&err_msg))
            .await?;

        Ok(OrganizeDownloadOutcome {
            state: "needs_review".to_string(),
            organized_count: 0,
            link_mode: None,
            destination: None,
            message: err_msg,
        })
    }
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

        let outcome =
            organize_download_task(db, config, http, &settings, &task, torrent).await?;
        if outcome.organized_count > 0 {
            organized_any = true;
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
