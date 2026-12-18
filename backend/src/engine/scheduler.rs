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
use crate::engine::reviewer::LlmReviewer;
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

    // Lazy TMDB Specials cache for this torrent when encountering ambiguous `.5` / OVA / SP files
    let mut tmdb_specials_cache: Option<(
        Vec<crate::providers::tmdb::TmdbEpisodeSummary>,
        Vec<(i64, String, i64)>,
    )> = None;
    let sibling_names: Vec<String> = torrent
        .files
        .iter()
        .map(|f| f.name.clone())
        .take(30)
        .collect();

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

        let (mut season_num, mut ep_num) = if media.media_type == "movie" {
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
            // Try automatic TMDB Specials + LLM identification before queuing for manual confirmation
            if tmdb_specials_cache.is_none() && media.tmdb_id > 0 && !settings.tmdb.api_key.trim().is_empty() {
                let tmdb = TmdbClient::new(http.clone(), settings.tmdb.clone());
                let specials = tmdb
                    .fetch_season_episodes(media.tmdb_id, 0, None)
                    .await
                    .unwrap_or_default();
                let reg_seasons = tmdb
                    .detail("tv", media.tmdb_id)
                    .await
                    .map(|d| {
                        d.seasons
                            .into_iter()
                            .filter(|s| s.season_number > 0)
                            .map(|s| (s.season_number, s.name, s.episode_count))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                tmdb_specials_cache = Some((specials, reg_seasons));
            }

            let mut suggested_s = season_num;
            let mut suggested_e = None;
            let mut unmatched_reason =
                "未能从文件名解析出正片集号（疑似 .5 特别篇/OVA，可点击「LLM 识别」自动匹配）"
                    .to_string();

            if let Some((ref specials, ref reg_seasons)) = tmdb_specials_cache {
                let reviewer =
                    LlmReviewer::new(http.clone(), settings.subtitles.clone()).with_db(db.clone());
                if let Ok(sug) = reviewer
                    .resolve_unmatched_episode(
                        &media,
                        source_path.to_string_lossy().as_ref(),
                        file.length as i64,
                        &sibling_names,
                        specials,
                        reg_seasons,
                    )
                    .await
                {
                    if sug.action == "extra" && sug.confidence >= 0.85 {
                        tracing::info!(
                            file = %file.name,
                            reason = %sug.reason,
                            "auto-skipped non-episode extra via LLM/TMDB resolver"
                        );
                        continue;
                    }
                    if sug.action == "match"
                        && sug.confidence >= 0.85
                        && sug.season.is_some()
                        && sug.episode.is_some_and(|e| e > 0)
                    {
                        tracing::info!(
                            file = %file.name,
                            season = ?sug.season,
                            episode = ?sug.episode,
                            reason = %sug.reason,
                            "auto-resolved ambiguous episode via LLM/TMDB Specials"
                        );
                        season_num = sug.season;
                        ep_num = sug.episode;
                    } else {
                        if sug.season.is_some() {
                            suggested_s = sug.season;
                        }
                        if sug.episode.is_some_and(|e| e > 0) {
                            suggested_e = sug.episode;
                        }
                        if !sug.reason.trim().is_empty() {
                            unmatched_reason = sug.reason;
                        }
                    }
                }
            }

            if ep_num.is_none() {
                // Record ambiguous file (with AI suggestion if any) for 1-click UI confirmation
                let _ = sqlx::query(
                    "INSERT OR IGNORE INTO unmatched_files
                        (download_task_id, source_path, file_size, suggested_media_id, suggested_season, suggested_episode, reason)
                     VALUES (?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(task.id)
                .bind(source_path.to_string_lossy().as_ref())
                .bind(file.length as i64)
                .bind(media.id)
                .bind(suggested_s)
                .bind(suggested_e)
                .bind(&unmatched_reason)
                .execute(db.pool())
                .await;
                continue;
            }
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

const DEAD_METADATA_SECS: i64 = 30 * 60;
const DEAD_ERROR_SECS: i64 = 30 * 60;
const DEAD_ZERO_PROGRESS_SECS: i64 = 45 * 60;
const DEAD_MID_STALL_SECS: i64 = 3 * 3600;
const MAX_AUTO_DEAD_RETRIES_PER_MEDIA: usize = 3;

/// Evaluates whether an active Jellint-managed torrent in Transmission is dead/stalled.
/// Strictly protects completed/seeding, paused/stopped, checking/queued, and actively transferring torrents.
pub fn detect_dead_torrent_reason(torrent: &TorrentInfo, now_unix: i64) -> Option<String> {
    if torrent.is_finished || torrent.percent_done >= 1.0 {
        return None;
    }
    if torrent.status != "downloading" {
        return None;
    }
    if torrent.rate_download > 0 || torrent.peers_sending_to_us > 0 {
        return None;
    }
    if torrent.added_at <= 0 || now_unix <= torrent.added_at {
        return None;
    }

    let age_secs = now_unix.saturating_sub(torrent.added_at);
    let idle_secs = if torrent.last_activity_at > 0 && torrent.last_activity_at <= now_unix {
        now_unix.saturating_sub(torrent.last_activity_at)
    } else {
        age_secs
    };

    if torrent.metadata_percent_complete < 1.0 && age_secs >= DEAD_METADATA_SECS {
        return Some(format!(
            "磁力链超过 {} 分钟无法获取元数据（死种）",
            age_secs / 60
        ));
    }

    if torrent.error_code >= 2 && age_secs >= DEAD_ERROR_SECS {
        let detail = if torrent.error_string.trim().is_empty() {
            "Tracker/本地报错"
        } else {
            torrent.error_string.trim()
        };
        return Some(format!(
            "下载器报错超过 {} 分钟且无速度（{detail}）",
            age_secs / 60
        ));
    }

    if torrent.percent_done < 0.01 && age_secs >= DEAD_ZERO_PROGRESS_SECS {
        return Some(format!(
            "进度 0% 超过 {} 分钟且无做种传输（死种）",
            age_secs / 60
        ));
    }

    if idle_secs >= DEAD_MID_STALL_SECS {
        return Some(format!(
            "卡在 {:.1}% 超过 {} 小时无任何传输（断种/死种）",
            torrent.percent_done * 100.0,
            idle_secs / 3600
        ));
    }

    None
}

async fn cleanup_dead_torrent_and_retry(
    db: &Database,
    config: &AppConfig,
    http: &Client,
    client: &TransmissionClient,
    task: &DownloadTask,
    reason: &str,
) {
    let media_title = if let Some(mid) = task.media_id {
        db.get_media(mid)
            .await
            .ok()
            .flatten()
            .map(|m| m.title)
            .unwrap_or_else(|| task.raw_title.clone())
    } else {
        task.raw_title.clone()
    };

    tracing::warn!(
        task_id = task.id,
        hash = %task.torrent_hash,
        title = %media_title,
        reason = %reason,
        "detected dead torrent; blacklisting, cleaning from Transmission, and retrying"
    );

    // 1. Blacklist hash so the retry picks a different healthy torrent
    let dead_count = db
        .record_dead_torrent_hash(&task.torrent_hash, task.media_id, &task.raw_title, reason)
        .await
        .unwrap_or(1);

    // 2. Remove incomplete dead torrent & partial data from Transmission
    if let Err(err) = client.remove_torrent(&task.torrent_hash, true).await {
        tracing::warn!(
            hash = %task.torrent_hash,
            error = %err,
            "failed to remove dead torrent from Transmission (continuing cleanup)"
        );
    }

    // 3. Mark old download_tasks row as failed with plain-language reason
    let task_msg = format!("已自动清理死种：{reason}");
    let _ = db
        .update_download_progress(&task.torrent_hash, "failed", task.progress, Some(&task_msg))
        .await;

    // 4. Record an audit entry in activity_jobs & auto-retry linked request if within retry budget
    let job_id = db
        .start_job("download", &format!("自动清理死种并换源：{media_title}"))
        .await
        .ok();
    if let Some(jid) = job_id {
        let _ = db
            .update_job_step(
                jid,
                0.5,
                &format!("已从 Transmission 清理死种：{reason}"),
                &format!(
                    "已拉黑并清理死种「{}」（{}），当前 7 天内已跳过 {} 个死种",
                    task.raw_title, reason, dead_count
                ),
            )
            .await;
    }

    let linked_req = if let Some(mid) = task.media_id {
        db.list_requests()
            .await
            .ok()
            .and_then(|reqs| reqs.into_iter().find(|r| r.media_id == mid))
    } else {
        None
    };

    if let Some(req) = linked_req {
        if dead_count <= MAX_AUTO_DEAD_RETRIES_PER_MEDIA {
            let note = format!(
                "已自动清理死种（{reason}），正在换源重搜第 {dead_count}/{MAX_AUTO_DEAD_RETRIES_PER_MEDIA} 次..."
            );
            let _ = db
                .update_request_status(req.id, "searching", Some(&note))
                .await;
            let _ = http
                .post(format!(
                    "http://127.0.0.1:{}/api/requests/{}/search",
                    config.bind.port(),
                    req.id
                ))
                .send()
                .await;
            if let Some(jid) = job_id {
                let _ = db
                    .finish_job(
                        jid,
                        "completed",
                        Some(&format!(
                            "已清理死种并自动触发换源重搜（{dead_count}/{MAX_AUTO_DEAD_RETRIES_PER_MEDIA}）"
                        )),
                        None,
                    )
                    .await;
            }
        } else {
            let note = format!(
                "连续自动清理 {dead_count} 个死种均无法下载（最近一次：{reason}），已停止自动重试，可点「手动挑种」换源。"
            );
            let _ = db
                .update_request_status(req.id, "no_results", Some(&note))
                .await;
            if let Some(jid) = job_id {
                let _ = db.finish_job(jid, "completed", Some(&note), None).await;
            }
        }
    } else if let Some(jid) = job_id {
        let _ = db
            .finish_job(
                jid,
                "completed",
                Some(&format!("已清理死种并拉黑哈希：{reason}（无关联请求）")),
                None,
            )
            .await;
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
    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let mut organized_any = false;

    for task in active_tasks {
        let Some(torrent) = torrents.iter().find(|t| t.hash == task.torrent_hash) else {
            continue;
        };

        // Zero-config dead-torrent self-healing: automatically remove stalled/dead downloads,
        // blacklist their hash, and trigger a fresh search for the next healthy release.
        if let Some(dead_reason) = detect_dead_torrent_reason(torrent, now_unix) {
            cleanup_dead_torrent_and_retry(db, config, http, &client, &task, &dead_reason).await;
            continue;
        }

        // Self-heal stale request status: if a torrent is actively downloading in Transmission
        // for a media item whose request still shows `no_results`/`failed`/`approved`/`pending`,
        // sync it to `downloading` automatically.
        if let Some(mid) = task.media_id {
            let note = format!("已推送至 Transmission：{}", task.raw_title);
            let _ = sqlx::query(
                "UPDATE requests
                 SET status = 'downloading', note = ?, updated_at = datetime('now')
                 WHERE media_id = ? AND status IN ('no_results', 'failed', 'approved', 'pending')",
            )
            .bind(&note)
            .bind(mid)
            .execute(db.pool())
            .await;
        }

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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_torrent(now: i64) -> TorrentInfo {
        TorrentInfo {
            hash: "abcdef1234567890".into(),
            name: "Test.Movie.2024.2160p.mkv".into(),
            download_dir: "/downloads".into(),
            percent_done: 0.0,
            is_finished: false,
            status: "downloading".into(),
            total_size: 10_000_000_000,
            rate_download: 0,
            rate_upload: 0,
            added_at: now - 50 * 60,
            last_activity_at: 0,
            peers_connected: 0,
            peers_sending_to_us: 0,
            error_code: 0,
            error_string: String::new(),
            metadata_percent_complete: 1.0,
            files: vec![],
        }
    }

    #[test]
    fn dead_torrent_detector_catches_stalled_and_protects_seeding_paused_active() {
        let now = 1_760_000_000i64;

        // 0% for 50 min -> dead
        let dead_zero = sample_torrent(now);
        assert!(detect_dead_torrent_reason(&dead_zero, now).is_some());

        // Magnet metadata stuck for 35 min -> dead
        let mut dead_meta = sample_torrent(now);
        dead_meta.added_at = now - 35 * 60;
        dead_meta.metadata_percent_complete = 0.0;
        assert!(detect_dead_torrent_reason(&dead_meta, now).is_some());

        // Mid-download stalled 4 hours -> dead
        let mut dead_mid = sample_torrent(now);
        dead_mid.percent_done = 0.42;
        dead_mid.added_at = now - 5 * 3600;
        dead_mid.last_activity_at = now - 4 * 3600;
        assert!(detect_dead_torrent_reason(&dead_mid, now).is_some());

        // Tracker/local error >= 30 min -> dead
        let mut dead_err = sample_torrent(now);
        dead_err.added_at = now - 35 * 60;
        dead_err.error_code = 2;
        dead_err.error_string = "Tracker gave HTTP 404".into();
        assert!(detect_dead_torrent_reason(&dead_err, now).is_some());

        // Protected: freshly added (10 min) -> alive
        let mut fresh = sample_torrent(now);
        fresh.added_at = now - 10 * 60;
        assert!(detect_dead_torrent_reason(&fresh, now).is_none());

        // Protected: actively downloading -> alive
        let mut active = sample_torrent(now);
        active.rate_download = 512_000;
        assert!(detect_dead_torrent_reason(&active, now).is_none());

        // Protected: paused/stopped by user -> never delete!
        let mut paused = sample_torrent(now);
        paused.status = "stopped".into();
        assert!(detect_dead_torrent_reason(&paused, now).is_none());

        // Protected: seeding / finished -> never delete!
        let mut seeding = sample_torrent(now);
        seeding.percent_done = 1.0;
        seeding.is_finished = true;
        seeding.status = "seeding".into();
        assert!(detect_dead_torrent_reason(&seeding, now).is_none());
    }
}
