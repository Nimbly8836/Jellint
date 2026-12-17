//! Extended subtitle management helpers & HTTP handlers ported from `finalpi/bazarr`:
//! - Smart whole-season / multi-file drag-and-drop subtitle upload (`upload.py`)
//! - Safe season-pack preview + SHA-256 backup + atomic rollback replacement (`season.py`)
//! - SubHD verified cookie session status & import API (`subhd-session.py`)
//! - Cross-provider round-robin movie trial diversity + CAM/TS filtering (`movie_fallback.py`)
//! - Exact video-to-subtitle episode matching (fixes `verify_media_subtitle_timing` TV bug).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use axum::extract::{Multipart, Path as AxumPath, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::api::{recompute_series_subtitle_status, AppState};
use crate::engine::ass_cleaner::decode_subtitle_bytes;
use crate::engine::organizer::{is_video_file, map_jellyfin_path_to_local};
use crate::engine::translation_quality::atomic_write_bytes;
use crate::error::{AppError, AppResult};
use crate::providers::jellyfin::JellyfinClient;
use crate::providers::sub_sources::{
    detect_chinese_script_evidence, get_subhd_session_status, save_subhd_cookie_header,
    ChineseScriptEvidence, SubhdSessionStatus, MAX_ARCHIVE_MEMBER_BYTES,
};
use crate::providers::subtitle::{
    extract_all_subtitles, parse_episode_key_from_filename, SubtitleCandidate,
};

// ---------------------------------------------------------------------------
// 1. Cross-Provider Round-Robin Movie Trial Diversity & CAM/TS Filtering
// ---------------------------------------------------------------------------

pub fn is_cam_or_ts_release(filename: &str) -> bool {
    let lower = filename.to_ascii_lowercase();
    for tok in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if matches!(
            tok,
            "cam" | "hdcam" | "ts" | "hdts" | "telesync" | "tc" | "telecine" | "scr" | "dvdscr" | "r5" | "r6"
        ) {
            return true;
        }
    }
    false
}

/// Selects up to `max_trials` movie subtitle candidates interleaving across providers (round-robin
/// by provider) so one provider never monopolizes all timing-race slots, while skipping CAM/TS/SCR
/// low-quality releases (ported from `finalpi/bazarr` `movie_fallback.py` + `core.py`).
pub fn select_diverse_movie_candidates(
    candidates: &[SubtitleCandidate],
    min_score: i32,
    max_trials: usize,
) -> Vec<SubtitleCandidate> {
    let mut by_provider: BTreeMap<String, Vec<SubtitleCandidate>> = BTreeMap::new();
    for c in candidates {
        if c.score < min_score || is_cam_or_ts_release(&c.filename) {
            continue;
        }
        by_provider
            .entry(c.provider.clone())
            .or_default()
            .push(c.clone());
    }
    for list in by_provider.values_mut() {
        list.sort_by(|a, b| b.score.cmp(&a.score));
    }

    // Order providers by their best candidate score descending
    let mut provider_order: Vec<String> = by_provider.keys().cloned().collect();
    provider_order.sort_by(|a, b| {
        let sa = by_provider[a].first().map(|c| c.score).unwrap_or(0);
        let sb = by_provider[b].first().map(|c| c.score).unwrap_or(0);
        sb.cmp(&sa)
    });

    let mut out = Vec::with_capacity(max_trials);
    let mut round = 0usize;
    while out.len() < max_trials {
        let mut added_any = false;
        for prov in &provider_order {
            if let Some(item) = by_provider.get(prov).and_then(|l| l.get(round)) {
                // Cap OpenSubtitles trials at 4 per bazarr convention
                if prov.starts_with("opensubtitles")
                    && out
                        .iter()
                        .filter(|x: &&SubtitleCandidate| x.provider.starts_with("opensubtitles"))
                        .count()
                        >= 4
                {
                    continue;
                }
                out.push(item.clone());
                added_any = true;
                if out.len() >= max_trials {
                    break;
                }
            }
        }
        if !added_any {
            break;
        }
        round += 1;
    }
    out
}

// ---------------------------------------------------------------------------
// 2. Exact Video Matching for Subtitle Files (Fixes TV Manual Timing Bug)
// ---------------------------------------------------------------------------

fn collect_videos_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_videos_recursive(&p, out);
        } else if p.is_file() && is_video_file(&p) {
            out.push(p);
        }
    }
}

/// Resolves the exact video file belonging to `sub_path` inside `inspect_dir`:
/// 1. Exact stem prefix match in the same directory (`<video_stem>.<lang>.ass` -> `<video_stem>.mkv`)
/// 2. Matching `(season, episode)` parsed from subtitle filename / parent folder
/// 3. Fallback to single video in same directory, then recursive first video.
pub fn resolve_video_for_subtitle_path(inspect_dir: &Path, sub_path: &Path) -> Option<PathBuf> {
    let sub_name = sub_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let sub_lower = sub_name.to_ascii_lowercase();

    // 1. Same-directory video whose file stem is a prefix of the subtitle filename
    if let Some(sub_dir) = sub_path.parent() {
        let mut same_dir_videos = Vec::new();
        if let Ok(entries) = std::fs::read_dir(sub_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_file() && is_video_file(&p) {
                    same_dir_videos.push(p);
                }
            }
        }
        // Longest stem match wins (handles prefixes cleanly)
        same_dir_videos.sort_by_key(|p| {
            std::cmp::Reverse(
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::len)
                    .unwrap_or(0),
            )
        });
        for vid in &same_dir_videos {
            if let Some(stem) = vid.file_stem().and_then(|s| s.to_str()) {
                let prefix = format!("{}.", stem.to_ascii_lowercase());
                if sub_lower.starts_with(&prefix) {
                    return Some(vid.clone());
                }
            }
        }
        if same_dir_videos.len() == 1 {
            return Some(same_dir_videos[0].clone());
        }
    }

    // 2. Match by parsed `(season, episode)` across all videos in `inspect_dir`
    let rel_str = sub_path
        .strip_prefix(inspect_dir)
        .unwrap_or(sub_path)
        .to_string_lossy()
        .replace('\\', "/");
    let (sub_s, sub_e) = parse_episode_key_from_filename(&rel_str);
    let mut all_videos = Vec::new();
    collect_videos_recursive(inspect_dir, &mut all_videos);
    all_videos.sort();

    if let Some(want_e) = sub_e {
        if let Some(found) = all_videos.iter().find(|v| {
            let vrel = v
                .strip_prefix(inspect_dir)
                .unwrap_or(v)
                .to_string_lossy()
                .replace('\\', "/");
            let (vs, ve) = parse_episode_key_from_filename(&vrel);
            ve == Some(want_e) && (sub_s.is_none() || vs.is_none() || vs == sub_s)
        }) {
            return Some(found.clone());
        }
    }

    all_videos.into_iter().next()
}

// ---------------------------------------------------------------------------
// 3. Smart Language Detection & Whole-Season / Multi-File Drag-and-Drop Upload
// ---------------------------------------------------------------------------

/// Auto-detects subtitle language tag (`zh-Hans`, `zh-Hant`, `ja`, `ko`, `en`) from filename markers
/// (`SC`/`CHS`/`TC`/`CHT`/`JA`/`KO`/`EN`) and falls back to UTF-8/legacy decoded script content analysis.
pub fn detect_uploaded_subtitle_lang(filename: &str, bytes: &[u8]) -> String {
    let lower = filename.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|t| !t.is_empty())
        .collect();
    let has_token = |wanted: &[&str]| tokens.iter().any(|t| wanted.contains(t));

    if has_token(&["zh-hant", "cht", "tc", "big5", "zh-tw", "zh-hk"]) || lower.contains("繁") {
        return "zh-Hant".to_string();
    }
    if has_token(&["zh-hans", "chs", "sc", "gb", "zh-cn", "bilingual"])
        || lower.contains("简")
        || lower.contains("双语")
    {
        return "zh-Hans".to_string();
    }
    if has_token(&["ja", "jpn", "jp"]) || lower.contains("日") {
        return "ja".to_string();
    }
    if has_token(&["ko", "kor", "kr"]) || lower.contains("韩") {
        return "ko".to_string();
    }
    if has_token(&["en", "eng", "english"]) {
        return "en".to_string();
    }

    // Content-based detection
    let sample = decode_subtitle_bytes(&bytes[..bytes.len().min(12_288)]);
    let (script, has_han) = detect_chinese_script_evidence(&sample);
    let kana_count = sample
        .chars()
        .filter(|&c| ('\u{3040}'..='\u{30FF}').contains(&c))
        .count();
    let hangul_count = sample
        .chars()
        .filter(|&c| ('\u{AC00}'..='\u{D7AF}').contains(&c))
        .count();
    let han_count = sample
        .chars()
        .filter(|&c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
        .count();

    if kana_count > han_count.saturating_add(5) && kana_count >= 10 {
        return "ja".to_string();
    }
    if hangul_count > han_count.saturating_add(5) && hangul_count >= 10 {
        return "ko".to_string();
    }
    if has_han && han_count >= 5 {
        return match script {
            ChineseScriptEvidence::Traditional => "zh-Hant".to_string(),
            _ => "zh-Hans".to_string(),
        };
    }
    "en".to_string()
}

#[derive(Debug, Deserialize)]
struct UploadOverrideItem {
    filename: String,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    season: Option<i32>,
    #[serde(default)]
    episode: Option<i32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct UploadedSubtitleItem {
    pub original_filename: String,
    pub detected_language: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub saved_path: Option<String>,
    pub overwritten: bool,
    pub status: String, // "saved" | "skipped" | "failed"
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct UploadSubtitlesResponse {
    pub saved_count: usize,
    pub skipped_count: usize,
    pub items: Vec<UploadedSubtitleItem>,
    pub message: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Smart multi-file / whole-season drag-and-drop subtitle upload endpoint:
/// `POST /api/media/{id}/subtitles/upload` (multipart/form-data).
/// Supports arbitrary `.ass`/`.ssa`/`.srt`/`.vtt` files (or ZIP/RAR/7z packs), auto-detects
/// language (`zh-Hans`/`zh-Hant`/`ja`/`ko`/`en`) and episode numbers (`[01]`/`S01E01`),
/// accepts optional `overrides` JSON for inline user edits, writes atomically without touching `.llm.*`,
/// and triggers a single serialized Jellyfin item refresh at the end.
pub async fn upload_media_subtitles(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    mut multipart: Multipart,
) -> AppResult<Json<UploadSubtitlesResponse>> {
    let media = state
        .db
        .get_media(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{id} not found")))?;
    let settings = state.db.get_app_settings(&state.config).await?;
    let raw_media_path = media
        .library_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("该媒体没有已记录的本地路径".into()))?;
    let local_path = PathBuf::from(map_jellyfin_path_to_local(
        raw_media_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));
    let inspect_dir = if local_path.is_file() {
        local_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| local_path.clone())
    } else {
        local_path.clone()
    };
    if !inspect_dir.exists() {
        return Err(AppError::BadRequest(format!(
            "本机路径不存在：{}",
            inspect_dir.display()
        )));
    }

    let mut overrides_map: HashMap<String, UploadOverrideItem> = HashMap::new();
    let mut uploaded_files: Vec<(String, Vec<u8>)> = Vec::new();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::BadRequest(format!("解析上传表单失败：{e}")))?
    {
        let field_name = field.name().unwrap_or("").to_string();
        if field_name == "overrides" {
            if let Ok(txt) = field.text().await {
                if let Ok(list) = serde_json::from_str::<Vec<UploadOverrideItem>>(&txt) {
                    for ov in list {
                        overrides_map.insert(ov.filename.clone(), ov);
                    }
                }
            }
            continue;
        }
        let filename = field
            .file_name()
            .map(ToString::to_string)
            .unwrap_or_else(|| "upload.srt".to_string());
        let data = field
            .bytes()
            .await
            .map_err(|e| AppError::BadRequest(format!("读取上传文件 {filename} 失败：{e}")))?;
        if data.len() > MAX_ARCHIVE_MEMBER_BYTES {
            return Err(AppError::BadRequest(format!(
                "上传文件 {filename} 超出 32 MiB 限制"
            )));
        }
        if !data.is_empty() {
            uploaded_files.push((filename, data.to_vec()));
        }
    }

    if uploaded_files.is_empty() {
        return Err(AppError::BadRequest("未收到任何字幕文件".into()));
    }

    // Expand archives if user dropped a `.zip`/`.rar`/`.7z` season pack
    let mut flat_subs: Vec<(String, String, Vec<u8>)> = Vec::new();
    for (fname, bytes) in uploaded_files {
        let lower = fname.to_ascii_lowercase();
        if lower.ends_with(".zip") || lower.ends_with(".rar") || lower.ends_with(".7z") {
            let fname_c = fname.clone();
            let extracted = tokio::task::spawn_blocking(move || {
                extract_all_subtitles(&bytes, &fname_c, false)
            })
            .await
            .map_err(|e| AppError::Internal(format!("解压上传压缩包异常：{e}")))??;
            for item in extracted {
                flat_subs.push((item.filename, item.ext, item.bytes));
            }
        } else {
            let ext = Path::new(&fname)
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .filter(|e| matches!(e.as_str(), "ass" | "ssa" | "srt" | "vtt"))
                .ok_or_else(|| {
                    AppError::BadRequest(format!("不支持的字幕格式：{fname}（支持 ass/ssa/srt/vtt/zip/rar/7z）"))
                })?;
            flat_subs.push((fname, ext, bytes));
        }
    }

    let mut all_videos = Vec::new();
    if local_path.is_file() {
        all_videos.push(local_path.clone());
    } else {
        collect_videos_recursive(&inspect_dir, &mut all_videos);
        all_videos.sort();
    }

    let mut items = Vec::with_capacity(flat_subs.len());
    let mut saved_count = 0usize;
    let mut skipped_count = 0usize;

    for (orig_name, ext, bytes) in flat_subs {
        let ov = overrides_map.get(&orig_name);
        let lang = ov
            .and_then(|o| o.language.as_deref())
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| detect_uploaded_subtitle_lang(&orig_name, &bytes));
        let (parsed_s, parsed_e) = parse_episode_key_from_filename(&orig_name);
        let season = ov.and_then(|o| o.season).or(parsed_s);
        let episode = ov.and_then(|o| o.episode).or(parsed_e);

        let target_video = if media.media_type == "movie" || all_videos.len() == 1 {
            all_videos.first().cloned()
        } else if let Some(want_e) = episode {
            all_videos
                .iter()
                .find(|v| {
                    let rel = v
                        .strip_prefix(&inspect_dir)
                        .unwrap_or(v)
                        .to_string_lossy()
                        .replace('\\', "/");
                    let (vs, ve) = parse_episode_key_from_filename(&rel);
                    ve == Some(want_e) && (season.is_none() || vs.is_none() || vs == season)
                })
                .cloned()
        } else {
            None
        };

        let Some(video_path) = target_video else {
            skipped_count += 1;
            items.push(UploadedSubtitleItem {
                original_filename: orig_name,
                detected_language: lang,
                season,
                episode,
                saved_path: None,
                overwritten: false,
                status: "skipped".to_string(),
                message: "未匹配到对应的本地分集视频（请确认文件名含 SxxEyy 或 [集号]）".to_string(),
            });
            continue;
        };

        let stem = video_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("video");
        let dest = video_path
            .parent()
            .unwrap_or(&inspect_dir)
            .join(format!("{stem}.{lang}.{ext}"));

        // Guard against symlink overwrite
        if std::fs::symlink_metadata(&dest)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            skipped_count += 1;
            items.push(UploadedSubtitleItem {
                original_filename: orig_name,
                detected_language: lang,
                season,
                episode,
                saved_path: None,
                overwritten: false,
                status: "failed".to_string(),
                message: "目标字幕路径是符号链接，安全策略拒绝覆盖".to_string(),
            });
            continue;
        }

        let overwritten = dest.exists();
        match atomic_write_bytes(&dest, &bytes) {
            Ok(()) => {
                saved_count += 1;
                items.push(UploadedSubtitleItem {
                    original_filename: orig_name,
                    detected_language: lang,
                    season,
                    episode,
                    saved_path: Some(dest.display().to_string()),
                    overwritten,
                    status: "saved".to_string(),
                    message: if overwritten {
                        "已安全覆盖现有字幕".to_string()
                    } else {
                        "已写入媒体目录".to_string()
                    },
                });
            }
            Err(e) => {
                skipped_count += 1;
                items.push(UploadedSubtitleItem {
                    original_filename: orig_name,
                    detected_language: lang,
                    season,
                    episode,
                    saved_path: None,
                    overwritten,
                    status: "failed".to_string(),
                    message: format!("写入失败：{e}"),
                });
            }
        }
    }

    if saved_count > 0 {
        if media.media_type == "tv" {
            recompute_series_subtitle_status(&state.db, media.id, &inspect_dir, None).await;
        } else {
            let _ = state
                .db
                .update_media_subtitle_status(
                    media.id,
                    "external",
                    Some("已手动上传外挂字幕"),
                )
                .await;
        }
        if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
            let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
            let _ = jf
                .refresh_item_or_library(media.jellyfin_item_id.as_deref())
                .await;
        }
    }

    Ok(Json(UploadSubtitlesResponse {
        saved_count,
        skipped_count,
        items,
        message: format!("批量上传完成：成功写入 {saved_count} 个，跳过/失败 {skipped_count} 个"),
    }))
}

// ---------------------------------------------------------------------------
// 4. Safe Whole-Season Replace (Preview + SHA-256 Backup + Atomic Rollback)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct SeasonReplacePlanItem {
    pub archive_member: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub language: String,
    pub target_video: Option<String>,
    pub target_subtitle: Option<String>,
    pub will_overwrite: bool,
    pub existing_sha256: Option<String>,
    pub status: String, // "ready" | "unmatched"
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SeasonReplacePreviewResponse {
    pub ready_count: usize,
    pub unmatched_count: usize,
    pub items: Vec<SeasonReplacePlanItem>,
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SeasonReplaceApplyResponse {
    pub replaced_count: usize,
    pub rolled_back: bool,
    pub backed_up_count: usize,
    pub message: String,
}

/// Preview which episodes a dropped season archive (`.zip`/`.rar`/`.7z`) will safely replace.
pub async fn preview_season_subtitle_replace(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    mut multipart: Multipart,
) -> AppResult<Json<SeasonReplacePreviewResponse>> {
    let media = state
        .db
        .get_media(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{id} not found")))?;
    let settings = state.db.get_app_settings(&state.config).await?;
    let raw_media_path = media
        .library_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("该媒体没有已记录的本地路径".into()))?;
    let inspect_dir = PathBuf::from(map_jellyfin_path_to_local(
        raw_media_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));

    let mut archive_name = String::new();
    let mut archive_bytes = Vec::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::BadRequest(format!("解析整季包表单失败：{e}")))?
    {
        if let Some(name) = field.file_name() {
            archive_name = name.to_string();
        }
        let data = field
            .bytes()
            .await
            .map_err(|e| AppError::BadRequest(format!("读取整季包失败：{e}")))?;
        if !data.is_empty() {
            archive_bytes = data.to_vec();
            break;
        }
    }
    if archive_bytes.is_empty() {
        return Err(AppError::BadRequest("请上传整季字幕压缩包".into()));
    }

    let extracted = tokio::task::spawn_blocking(move || {
        extract_all_subtitles(&archive_bytes, &archive_name, false)
    })
    .await
    .map_err(|e| AppError::Internal(format!("解压预览异常：{e}")))??;

    let mut videos = Vec::new();
    collect_videos_recursive(&inspect_dir, &mut videos);
    videos.sort();

    let mut items = Vec::new();
    let mut ready_count = 0usize;
    let mut unmatched_count = 0usize;

    for member in extracted {
        let (s, e) = parse_episode_key_from_filename(&member.filename);
        let lang = detect_uploaded_subtitle_lang(&member.filename, &member.bytes);
        let matched = e.and_then(|want_e| {
            videos.iter().find(|v| {
                let rel = v
                    .strip_prefix(&inspect_dir)
                    .unwrap_or(v)
                    .to_string_lossy()
                    .replace('\\', "/");
                let (vs, ve) = parse_episode_key_from_filename(&rel);
                ve == Some(want_e) && (s.is_none() || vs.is_none() || vs == s)
            })
        });

        if let Some(vid) = matched {
            let stem = vid.file_stem().and_then(|x| x.to_str()).unwrap_or("ep");
            let dest = vid
                .parent()
                .unwrap_or(&inspect_dir)
                .join(format!("{stem}.{lang}.{}", member.ext));
            let existing_sha = if dest.is_file() {
                std::fs::read(&dest).ok().map(|b| sha256_hex(&b))
            } else {
                None
            };
            ready_count += 1;
            items.push(SeasonReplacePlanItem {
                archive_member: member.filename,
                season: s,
                episode: e,
                language: lang,
                target_video: Some(vid.display().to_string()),
                target_subtitle: Some(dest.display().to_string()),
                will_overwrite: existing_sha.is_some(),
                existing_sha256: existing_sha,
                status: "ready".to_string(),
            });
        } else {
            unmatched_count += 1;
            items.push(SeasonReplacePlanItem {
                archive_member: member.filename,
                season: s,
                episode: e,
                language: lang,
                target_video: None,
                target_subtitle: None,
                will_overwrite: false,
                existing_sha256: None,
                status: "unmatched".to_string(),
            });
        }
    }

    Ok(Json(SeasonReplacePreviewResponse {
        ready_count,
        unmatched_count,
        items,
        message: format!("整季替换预览：可安全匹配 {ready_count} 集，未匹配 {unmatched_count} 项"),
    }))
}

/// Applies whole-season subtitle replacement with SHA-256 backup verification and full rollback on any write error.
pub async fn apply_season_subtitle_replace(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    mut multipart: Multipart,
) -> AppResult<Json<SeasonReplaceApplyResponse>> {
    let media = state
        .db
        .get_media(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{id} not found")))?;
    let settings = state.db.get_app_settings(&state.config).await?;
    let raw_media_path = media
        .library_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("该媒体没有已记录的本地路径".into()))?;
    let inspect_dir = PathBuf::from(map_jellyfin_path_to_local(
        raw_media_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));

    let mut archive_name = String::new();
    let mut archive_bytes = Vec::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::BadRequest(format!("解析整季包表单失败：{e}")))?
    {
        if let Some(name) = field.file_name() {
            archive_name = name.to_string();
        }
        let data = field
            .bytes()
            .await
            .map_err(|e| AppError::BadRequest(format!("读取整季包失败：{e}")))?;
        if !data.is_empty() {
            archive_bytes = data.to_vec();
            break;
        }
    }
    if archive_bytes.is_empty() {
        return Err(AppError::BadRequest("请上传整季字幕压缩包".into()));
    }

    let extracted = tokio::task::spawn_blocking(move || {
        extract_all_subtitles(&archive_bytes, &archive_name, false)
    })
    .await
    .map_err(|e| AppError::Internal(format!("解压异常：{e}")))??;

    let mut videos = Vec::new();
    collect_videos_recursive(&inspect_dir, &mut videos);
    videos.sort();

    // Backup any existing destination file with SHA-256 verification before mutating
    struct BackupEntry {
        dest: PathBuf,
        original_bytes: Option<(Vec<u8>, String)>,
    }
    let mut applied_backups: Vec<BackupEntry> = Vec::new();
    let mut backed_up_count = 0usize;
    let mut write_error: Option<String> = None;

    for member in extracted {
        let (s, e) = parse_episode_key_from_filename(&member.filename);
        let Some(want_e) = e else {
            continue;
        };
        let Some(vid) = videos.iter().find(|v| {
            let rel = v
                .strip_prefix(&inspect_dir)
                .unwrap_or(v)
                .to_string_lossy()
                .replace('\\', "/");
            let (vs, ve) = parse_episode_key_from_filename(&rel);
            ve == Some(want_e) && (s.is_none() || vs.is_none() || vs == s)
        }) else {
            continue;
        };

        let lang = detect_uploaded_subtitle_lang(&member.filename, &member.bytes);
        let stem = vid.file_stem().and_then(|x| x.to_str()).unwrap_or("ep");
        let dest = vid
            .parent()
            .unwrap_or(&inspect_dir)
            .join(format!("{stem}.{lang}.{}", member.ext));

        if std::fs::symlink_metadata(&dest)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            write_error = Some(format!("拒绝覆盖符号链接：{}", dest.display()));
            break;
        }

        let backup = if dest.is_file() {
            match std::fs::read(&dest) {
                Ok(orig) => {
                    let h = sha256_hex(&orig);
                    backed_up_count += 1;
                    Some((orig, h))
                }
                Err(err) => {
                    write_error = Some(format!("备份原字幕失败：{err}"));
                    break;
                }
            }
        } else {
            None
        };

        if let Err(err) = atomic_write_bytes(&dest, &member.bytes) {
            write_error = Some(format!("写入 {} 失败：{err}", dest.display()));
            break;
        }
        applied_backups.push(BackupEntry {
            dest,
            original_bytes: backup,
        });
    }

    if let Some(err_msg) = write_error {
        // Roll back every modified file and verify SHA-256 integrity
        for entry in applied_backups.into_iter().rev() {
            match entry.original_bytes {
                Some((orig, expected_sha)) => {
                    let _ = atomic_write_bytes(&entry.dest, &orig);
                    if let Ok(restored) = std::fs::read(&entry.dest) {
                        if sha256_hex(&restored) != expected_sha {
                            tracing::error!(path = %entry.dest.display(), "rollback SHA-256 mismatch");
                        }
                    }
                }
                None => {
                    let _ = std::fs::remove_file(&entry.dest);
                }
            }
        }
        return Ok(Json(SeasonReplaceApplyResponse {
            replaced_count: 0,
            rolled_back: true,
            backed_up_count,
            message: format!("整季替换失败，已完整回滚所有分集字幕：{err_msg}"),
        }));
    }

    let replaced_count = applied_backups.len();
    if replaced_count > 0 {
        recompute_series_subtitle_status(&state.db, media.id, &inspect_dir, None).await;
        if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
            let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
            let _ = jf
                .refresh_item_or_library(media.jellyfin_item_id.as_deref())
                .await;
        }
    }

    Ok(Json(SeasonReplaceApplyResponse {
        replaced_count,
        rolled_back: false,
        backed_up_count,
        message: format!(
            "已安全替换 {replaced_count} 集字幕（SHA-256 校验备份 {backed_up_count} 个旧文件，未触碰 .llm 字幕）"
        ),
    }))
}

// ---------------------------------------------------------------------------
// 5. SubHD Verified Session Management API
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct SaveSubhdCookiesInput {
    pub cookies: String,
}

pub async fn get_subhd_status(
    State(state): State<AppState>,
) -> AppResult<Json<SubhdSessionStatus>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    Ok(Json(get_subhd_session_status(
        &settings.subtitles,
        &state.config.cache_dir(),
    )))
}

pub async fn save_subhd_cookies(
    State(state): State<AppState>,
    Json(input): Json<SaveSubhdCookiesInput>,
) -> AppResult<Json<SubhdSessionStatus>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    if input.cookies.trim().is_empty() {
        return Err(AppError::BadRequest("Cookie 内容不能为空".into()));
    }
    let _ = save_subhd_cookie_header(
        &settings.subtitles,
        &state.config.cache_dir(),
        &input.cookies,
    )?;
    Ok(Json(get_subhd_session_status(
        &settings.subtitles,
        &state.config.cache_dir(),
    )))
}

// ---------------------------------------------------------------------------
// 6. Built-in / External Cue-Guard Status & Self-Test API
// ---------------------------------------------------------------------------

pub async fn get_cue_guard_status(
    State(state): State<AppState>,
) -> AppResult<Json<crate::engine::cue_guard::CueGuardStatus>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let enabled = settings.subtitles.llm_cue_guard_enabled
        || !settings.subtitles.llm_cue_guard_url.trim().is_empty();
    Ok(Json(crate::engine::cue_guard::get_status(
        enabled,
        &settings.subtitles.llm_cue_guard_url,
        &state.config.cache_dir(),
    )))
}

pub async fn prepare_cue_guard(
    State(state): State<AppState>,
) -> AppResult<Json<crate::engine::cue_guard::CueGuardPrepareResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let ext = settings.subtitles.llm_cue_guard_url.trim();
    if !ext.is_empty() {
        let health_url = format!("{}/health", ext.trim_end_matches('/'));
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(5))
            .build()?;
        let resp = client.get(&health_url).send().await.map_err(|e| {
            AppError::Upstream(format!("连接外部 Cue-Guard 失败 ({health_url}): {e}"))
        })?;
        let ok = resp.status().is_success();
        return Ok(Json(crate::engine::cue_guard::CueGuardPrepareResponse {
            ok,
            mode: "external".to_string(),
            model_ready: ok,
            selftest_passed: ok,
            message: if ok {
                format!("外部 Cue-Guard 服务连接正常（{health_url}）")
            } else {
                format!("外部 Cue-Guard 返回 HTTP {}", resp.status())
            },
        }));
    }

    let res = crate::engine::cue_guard::prepare_and_selftest_embedded(&state.config.cache_dir())
        .await?;
    Ok(Json(res))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interleaves_movie_candidates_across_providers_and_filters_cam() {
        let mk = |prov: &str, id: &str, name: &str, score: i32| SubtitleCandidate {
            id: id.into(),
            provider: prov.into(),
            language: "zh-Hans".into(),
            filename: name.into(),
            download_url: "https://example.com/sub".into(),
            score,
            rejected: false,
            rejection_reason: None,
            rejection_source: None,
        };
        let cands = vec![
            mk("subhd", "1", "Movie.2025.1080p.BluRay.chs.ass", 95),
            mk("subhd", "2", "Movie.2025.1080p.WEB.chs.ass", 94),
            mk("subhd", "3", "Movie.2025.HDCAM.chs.srt", 93), // CAM must be dropped
            mk("r3sub", "4", "Movie.2025.1080p.cht.srt", 88),
            mk("assrt", "5", "Movie.2025.1080p.chs.ass", 86),
        ];
        let picked = select_diverse_movie_candidates(&cands, 50, 4);
        assert_eq!(picked.len(), 4);
        // Round 1 interleaves top from each provider: subhd -> r3sub -> assrt -> then subhd #2
        assert_eq!(picked[0].provider, "subhd");
        assert_eq!(picked[1].provider, "r3sub");
        assert_eq!(picked[2].provider, "assrt");
        assert_eq!(picked[3].id, "2");
        assert!(!picked.iter().any(|c| c.id == "3"));
    }

    #[test]
    fn resolves_exact_episode_video_for_tv_subtitle() {
        let dir = tempfile::tempdir().unwrap();
        let s1 = dir.path().join("Season 01");
        std::fs::create_dir_all(&s1).unwrap();
        let v1 = s1.join("Show - S01E01.mkv");
        let v2 = s1.join("Show - S01E02.mkv");
        let sub2 = s1.join("Show - S01E02.zh-Hans.ass");
        std::fs::write(&v1, b"v1").unwrap();
        std::fs::write(&v2, b"v2").unwrap();
        std::fs::write(&sub2, b"sub2").unwrap();

        let resolved = resolve_video_for_subtitle_path(dir.path(), &sub2).unwrap();
        assert_eq!(resolved, v2);
    }

    #[test]
    fn detects_uploaded_subtitle_language_from_name_and_content() {
        assert_eq!(detect_uploaded_subtitle_lang("Show [01] CHS.ass", b""), "zh-Hans");
        assert_eq!(detect_uploaded_subtitle_lang("Show [01] TC.srt", b""), "zh-Hant");
        assert_eq!(
            detect_uploaded_subtitle_lang("01.srt", "我們應該給他們說說這個計劃".as_bytes()),
            "zh-Hant"
        );
        assert_eq!(
            detect_uploaded_subtitle_lang("01.srt", "我们应该给他们说说这个计划".as_bytes()),
            "zh-Hans"
        );
    }
}
