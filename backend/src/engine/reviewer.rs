use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;

use crate::domain::{MediaItem, ReleaseCandidate, SubtitleSettings};
use crate::engine::llm_guard;
use crate::error::{AppError, AppResult};
use crate::providers::subtitle::SubtitleCandidate;
use crate::providers::tmdb::TmdbEpisodeSummary;

fn re_numbered_dup_file() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(.+?)\.(\d+)\.(ass|srt|ssa|vtt|webvtt|sub|idx)$").unwrap())
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LlmReviewVerdict {
    /// "approve" | "warn" | "reject"
    pub verdict: String,
    /// Optional 0-based index into the candidate list chosen by the LLM
    pub selected_index: Option<usize>,
    /// Concise Chinese summary explaining the decision
    pub summary: String,
    #[serde(default)]
    pub issues: Vec<String>,
    /// Relative paths inside `inspect_dir` suggested for safe cleanup (e.g. duplicate subtitles)
    #[serde(default)]
    pub cleanup_paths: Vec<String>,
    /// Internal group IDs returned by LLM when approving pre-grouped redundant files
    #[serde(default, skip_serializing)]
    pub cleanup_groups: Vec<String>,
}

/// Three-zone routing decision for deterministic score vs gray-zone LLM escalation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreZone {
    AutoAccept,
    GrayZoneNeedsLlm,
    AutoReject,
}

pub fn classify_score_zone(score: i32, min_review: i32, auto_accept: i32) -> ScoreZone {
    if score >= auto_accept {
        ScoreZone::AutoAccept
    } else if score >= min_review {
        ScoreZone::GrayZoneNeedsLlm
    } else {
        ScoreZone::AutoReject
    }
}

#[derive(Clone)]
pub struct LlmReviewer {
    http: Client,
    settings: SubtitleSettings,
    db: Option<crate::db::Database>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UnmatchedEpisodeSuggestion {
    /// "match" (hardlink to season/episode), "extra" (NCOP/NCED/CM/Menu -> ignore), or "unknown"
    pub action: String,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    #[serde(default)]
    pub confidence: f64,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub used_llm: bool,
}

/// Deterministic zero-token matcher for `.5` half-episodes (`20.5`, `21.5`, `13.5`) or
/// `OVA`/`SP` files against TMDB Season 0 (`Specials`) episode titles.
pub fn match_special_episode_deterministic(
    filename: &str,
    specials: &[TmdbEpisodeSummary],
) -> Option<UnmatchedEpisodeSuggestion> {
    if specials.is_empty() {
        return None;
    }
    static RE_HALF: OnceLock<Regex> = OnceLock::new();
    let re_half = RE_HALF.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^0-9])(\d{1,3}\.5)(?:[^0-9]|$)").unwrap()
    });
    if let Some(caps) = re_half.captures(filename) {
        let half_tok = &caps[1];
        for sp in specials {
            if sp.name.contains(half_tok) {
                return Some(UnmatchedEpisodeSuggestion {
                    action: "match".to_string(),
                    season: Some(0),
                    episode: Some(sp.episode_number as i64),
                    confidence: 0.96,
                    reason: format!(
                        "文件名含特别篇编号 {half_tok}，精准匹配 TMDB Specials S00E{:02}（{}）",
                        sp.episode_number, sp.name
                    ),
                    used_llm: false,
                });
            }
        }
    }

    static RE_SP_NUM: OnceLock<Regex> = OnceLock::new();
    let re_sp = RE_SP_NUM.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^0-9a-z])(?:ova|oad|sp|special)[\s._-]*0?(\d{1,2})(?:[^0-9a-z]|$)")
            .unwrap()
    });
    if let Some(caps) = re_sp.captures(filename) {
        if let Ok(sp_idx) = caps[1].parse::<i32>() {
            if let Some(sp) = specials.iter().find(|s| s.episode_number == sp_idx) {
                return Some(UnmatchedEpisodeSuggestion {
                    action: "match".to_string(),
                    season: Some(0),
                    episode: Some(sp.episode_number as i64),
                    confidence: 0.90,
                    reason: format!(
                        "文件名识别为特别篇/OVA 第 {sp_idx} 集，匹配 TMDB Specials S00E{:02}（{}）",
                        sp.episode_number, sp.name
                    ),
                    used_llm: false,
                });
            }
        }
    }

    None
}

impl LlmReviewer {
    pub fn new(http: Client, settings: SubtitleSettings) -> Self {
        Self {
            http,
            settings,
            db: None,
        }
    }

    pub fn with_db(mut self, db: crate::db::Database) -> Self {
        self.db = Some(db);
        self
    }

    pub fn is_ready(&self) -> bool {
        self.settings.llm_review_enabled && self.settings.has_llm_configured()
    }

    async fn call_json_review(
        &self,
        media_title: Option<&str>,
        system_prompt: &str,
        user_payload: &str,
    ) -> AppResult<LlmReviewVerdict> {
        self.call_json_typed(media_title, system_prompt, user_payload)
            .await
    }

    async fn call_json_typed<T: serde::de::DeserializeOwned>(
        &self,
        media_title: Option<&str>,
        system_prompt: &str,
        user_payload: &str,
    ) -> AppResult<T> {
        let endpoints = self.settings.resolved_llm_endpoints();
        if endpoints.is_empty() {
            return Err(AppError::BadRequest(
                "请先在「设置 → 字幕 & LLM」配置 LLM Base URL 和模型".into(),
            ));
        }

        // Check pool-level circuit breaker before issuing any HTTP request
        if let Err(msg) = llm_guard::check_available(&self.settings) {
            return Err(AppError::Upstream(msg));
        }

        let mut last_err = String::new();
        for ep in &endpoints {
            if llm_guard::check_endpoint_available(&self.settings, &ep.key).is_err() {
                continue;
            }
            let mut use_minimal = false;
            for attempt in 0..2 {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                if llm_guard::check_endpoint_available(&self.settings, &ep.key).is_err() {
                    break;
                }
                llm_guard::pace_endpoint(&self.settings, &ep.key).await;

                let body = if use_minimal {
                    json!({
                        "model": ep.model,
                        "messages": [
                            {
                                "role": "user",
                                "content": format!("{system_prompt}\n\nInput:\n{user_payload}")
                            }
                        ]
                    })
                } else {
                    json!({
                        "model": ep.model,
                        "temperature": 0.1,
                        "messages": [
                            { "role": "system", "content": system_prompt },
                            { "role": "user", "content": user_payload }
                        ]
                    })
                };

                let started = std::time::Instant::now();
                let mut req = self
                    .http
                    .post(format!("{}/chat/completions", ep.base_url))
                    .timeout(Duration::from_secs(60))
                    .json(&body);
                if !ep.api_key.is_empty() {
                    req = req.bearer_auth(&ep.api_key);
                }

                let resp = match req.send().await {
                    Ok(r) => r,
                    Err(e) => {
                        let latency_ms = started.elapsed().as_millis() as i64;
                        last_err = format!("[{}] 网络请求异常：{e}", ep.label);
                        llm_guard::record_endpoint_error(&self.settings, &ep.key, None, &last_err);
                        if let Some(ref db) = self.db {
                            let short: String = last_err.chars().take(160).collect();
                            let _ = db
                                .record_llm_usage(
                                    "review",
                                    &ep.model,
                                    &ep.base_url,
                                    media_title,
                                    0,
                                    0,
                                    0,
                                    false,
                                    latency_ms,
                                    "error",
                                    Some(&short),
                                )
                                .await;
                        }
                        break;
                    }
                };
                let latency_ms = started.elapsed().as_millis() as i64;
                let status = resp.status();
                if !status.is_success() {
                    let retry_after = resp
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .map(ToString::to_string);
                    let raw_body = resp.text().await.unwrap_or_default();

                    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                        let msg = llm_guard::trip_endpoint_on_429(
                            &self.settings,
                            &ep.key,
                            retry_after.as_deref(),
                            &raw_body,
                        );
                        last_err = format!("[{}] {msg}", ep.label);
                        if let Some(ref db) = self.db {
                            let short: String = last_err.chars().take(160).collect();
                            let _ = db
                                .record_llm_usage(
                                    "review",
                                    &ep.model,
                                    &ep.base_url,
                                    media_title,
                                    0,
                                    0,
                                    0,
                                    false,
                                    latency_ms,
                                    "rate_limited",
                                    Some(&short),
                                )
                                .await;
                        }
                        break; // Fail over to next model immediately!
                    }

                    let detail = serde_json::from_str::<Value>(&raw_body)
                        .ok()
                        .and_then(|v| {
                            v.get("error")
                                .and_then(|e| e.get("message").or(Some(e)))
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                        })
                        .unwrap_or_else(|| raw_body.trim().to_string());
                    let preview: String = detail.chars().take(220).collect();
                    last_err = if preview.is_empty() {
                        format!("[{}] LLM 审核请求返回 HTTP {status}", ep.label)
                    } else {
                        format!("[{}] LLM 审核请求返回 HTTP {status}（{preview}）", ep.label)
                    };
                    llm_guard::record_endpoint_error(
                        &self.settings,
                        &ep.key,
                        Some(status.as_u16()),
                        &last_err,
                    );
                    if let Some(ref db) = self.db {
                        let short: String = last_err.chars().take(160).collect();
                        let _ = db
                            .record_llm_usage(
                                "review",
                                &ep.model,
                                &ep.base_url,
                                media_title,
                                0,
                                0,
                                0,
                                false,
                                latency_ms,
                                "error",
                                Some(&short),
                            )
                            .await;
                    }

                    if status == reqwest::StatusCode::BAD_REQUEST && !use_minimal {
                        use_minimal = true;
                        continue;
                    }
                    if status.is_server_error() {
                        continue;
                    }
                    break;
                }

                llm_guard::record_endpoint_success(&ep.key);

                let val: Value = resp.json().await?;
                let raw = val
                    .get("choices")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(|c| c.get("message"))
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| AppError::Upstream(format!("[{}] LLM 审核返回空内容", ep.label)))?
                    .trim();

                if let Some(ref db) = self.db {
                    let usage = val.get("usage");
                    let p_opt = usage.and_then(|u| u.get("prompt_tokens")).and_then(Value::as_i64);
                    let c_opt = usage.and_then(|u| u.get("completion_tokens")).and_then(Value::as_i64);
                    let t_opt = usage.and_then(|u| u.get("total_tokens")).and_then(Value::as_i64);
                    let (pt, ct, tt, est) = if t_opt.unwrap_or(0) > 0 || p_opt.unwrap_or(0) > 0 {
                        let p = p_opt.unwrap_or(0);
                        let c = c_opt.unwrap_or(0);
                        (p, c, t_opt.unwrap_or(p + c).max(p + c), false)
                    } else {
                        let p = ((system_prompt.chars().count() + user_payload.chars().count()) as f64 / 3.5).ceil() as i64;
                        let c = (raw.chars().count() as f64 / 2.2).ceil() as i64;
                        (p, c, p + c, true)
                    };
                    let _ = db
                        .record_llm_usage(
                            "review",
                            &ep.model,
                            &ep.base_url,
                            media_title,
                            pt,
                            ct,
                            tt,
                            est,
                            latency_ms,
                            "ok",
                            None,
                        )
                        .await;
                }

                let json_slice = raw
                    .find('{')
                    .and_then(|start| raw.rfind('}').map(|end| &raw[start..=end]))
                    .unwrap_or(raw);

                let parsed: T = serde_json::from_str(json_slice).map_err(|e| {
                    let preview: String = raw.chars().take(160).collect();
                    AppError::Upstream(format!(
                        "[{}] LLM JSON 解析失败: {e} (原文: {preview})",
                        ep.label
                    ))
                })?;
                return Ok(parsed);
            }
        }

        Err(AppError::Upstream(if last_err.is_empty() {
            "LLM 审核请求失败".into()
        } else {
            last_err
        }))
    }

    /// Reviews ambiguous (gray-zone) torrent candidates for a media request.
    pub async fn review_torrents(
        &self,
        media: &MediaItem,
        candidates: &[ReleaseCandidate],
    ) -> AppResult<LlmReviewVerdict> {
        let system = "You are a strict media library auditor. Given a target movie/series/anime and up to 5 ambiguous torrent candidates, decide whether ANY candidate genuinely matches the target work (same title/translation/year, not a completely different movie, not CAM/TS). Return ONLY valid JSON: {\"verdict\":\"approve|reject\",\"selected_index\":0 or null,\"summary\":\"简短中文结论\",\"issues\":[],\"cleanup_paths\":[]}. If none truly match the target, set verdict='reject' and selected_index=null.";

        let items: Vec<_> = candidates
            .iter()
            .take(5)
            .enumerate()
            .map(|(idx, c)| {
                json!({
                    "index": idx,
                    "title": c.title,
                    "indexer": c.indexer_name,
                    "size_bytes": c.size_bytes,
                    "seeders": c.seeders,
                    "rule_score": c.score,
                })
            })
            .collect();

        let payload = serde_json::to_string(&json!({
            "target": {
                "title": media.title,
                "original_title": media.original_title,
                "year": media.year,
                "media_type": media.media_type,
                "is_anime": media.is_anime,
            },
            "candidates": items,
        }))?;

        self.call_json_review(Some(&media.title), system, &payload).await
    }

    /// Reviews ambiguous (gray-zone) subtitle candidates before auto-downloading.
    pub async fn review_subtitles(
        &self,
        media: &MediaItem,
        candidates: &[SubtitleCandidate],
    ) -> AppResult<LlmReviewVerdict> {
        let system = "You are a strict subtitle auditor. Given a target movie/series/anime and up to 5 ambiguous subtitle candidates, choose the best candidate ONLY if it genuinely belongs to the same work and is Chinese (简体/繁体/双语). Reject mismatched works (e.g. Naruto for another anime) or machine-translated junk. Return ONLY valid JSON: {\"verdict\":\"approve|reject\",\"selected_index\":0 or null,\"summary\":\"简短中文结论\",\"issues\":[],\"cleanup_paths\":[]}.";

        let items: Vec<_> = candidates
            .iter()
            .take(5)
            .enumerate()
            .map(|(idx, c)| {
                json!({
                    "index": idx,
                    "provider": c.provider,
                    "language": c.language,
                    "filename": c.filename,
                    "rule_score": c.score,
                })
            })
            .collect();

        let payload = serde_json::to_string(&json!({
            "target": {
                "title": media.title,
                "original_title": media.original_title,
                "year": media.year,
                "media_type": media.media_type,
                "library_path": media.library_path,
            },
            "candidates": items,
        }))?;

        self.call_json_review(Some(&media.title), system, &payload).await
    }

    /// Audits actual disk files inside a media folder to flag duplicate subtitles, misclassified extras/SPs,
    /// wrong episode offsets, or collection directory risks.
    /// Pre-groups repetitive numbered subtitle spam in Rust so the LLM only needs ~100 output tokens!
    pub async fn review_media_files(
        &self,
        media: &MediaItem,
        inspect_dir: &str,
        files: &[(String, u64, String, bool)],
    ) -> AppResult<LlmReviewVerdict> {
        let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut regular_files: Vec<Value> = Vec::new();

        for (rel, sz, kind, primary) in files {
            if !primary && kind != "video" {
                if let Some(caps) = re_numbered_dup_file().captures(rel) {
                    let pattern = format!("{}.<N>.{}", &caps[1], &caps[3]);
                    grouped.entry(pattern).or_default().push(rel.clone());
                    continue;
                }
            }
            if regular_files.len() < 40 {
                regular_files.push(json!({
                    "relative_path": rel,
                    "size_bytes": sz,
                    "kind": kind,
                    "is_primary": primary,
                }));
            }
        }

        // Convert groups with >= 2 numbered files into compact group IDs; singletons stay in regular_files
        let mut group_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut compact_groups: Vec<Value> = Vec::new();
        let mut group_counter = 0usize;

        for (pattern, paths) in grouped {
            if paths.len() >= 2 {
                group_counter += 1;
                let gid = format!("dup_{group_counter}");
                compact_groups.push(json!({
                    "group_id": gid,
                    "pattern": pattern,
                    "count": paths.len(),
                    "examples": paths.iter().take(3).collect::<Vec<_>>(),
                }));
                group_map.insert(gid, paths);
            } else if let Some(only) = paths.into_iter().next() {
                if regular_files.len() < 40 {
                    regular_files.push(json!({
                        "relative_path": only,
                        "kind": "subtitle",
                        "is_primary": false,
                    }));
                }
            }
        }

        let system = "You are a Jellyfin/Emby media library auditor. Inspect the compact file summary and numbered duplicate groups under a movie/series directory. Flag issues (duplicate numbered subtitle spam, misplaced SP/OVA, episode offset hints, collection risks). To recommend cleaning a duplicate group, put its `group_id` into `cleanup_groups` (do NOT list hundreds of filenames manually!). To recommend cleaning individual non-video files, put exact `relative_path` into `cleanup_paths`. NEVER suggest deleting any video file. Return ONLY valid JSON: {\"verdict\":\"approve|warn|reject\",\"selected_index\":null,\"summary\":\"简短中文体检结论\",\"issues\":[\"...\"],\"cleanup_groups\":[\"dup_1\"],\"cleanup_paths\":[]}.";

        let payload = serde_json::to_string(&json!({
            "media": {
                "title": media.title,
                "original_title": media.original_title,
                "year": media.year,
                "media_type": media.media_type,
                "is_anime": media.is_anime,
                "inspect_dir": inspect_dir,
                "total_files": files.len(),
            },
            "duplicate_groups": compact_groups,
            "files": regular_files,
        }))?;

        let mut verdict = self
            .call_json_review(Some(&media.title), system, &payload)
            .await?;

        // Expand any approved `cleanup_groups` back into exact disk relative_paths in Rust
        for gid in &verdict.cleanup_groups {
            if let Some(paths) = group_map.get(gid) {
                for p in paths {
                    if !verdict.cleanup_paths.contains(p) {
                        verdict.cleanup_paths.push(p.clone());
                    }
                }
            }
        }

        Ok(verdict)
    }

    /// Resolves an unmatched download video file (e.g. `.5` OVA specials like `Shiki - 20.5`,
    /// `SP`, `OAD`, unnumbered episodes, or non-episode extras like `NCOP`/`Menu`) using
    /// deterministic TMDB Specials matching first, then LLM reasoning with TMDB season/special metadata.
    pub async fn resolve_unmatched_episode(
        &self,
        media: &MediaItem,
        source_path: &str,
        file_size: i64,
        sibling_files: &[String],
        tmdb_specials: &[TmdbEpisodeSummary],
        tmdb_regular_seasons: &[(i64, String, i64)],
    ) -> AppResult<UnmatchedEpisodeSuggestion> {
        let filename = std::path::Path::new(source_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(source_path);

        if let Some(det) = match_special_episode_deterministic(filename, tmdb_specials) {
            return Ok(det);
        }

        if !self.settings.has_llm_configured() {
            return Ok(UnmatchedEpisodeSuggestion {
                action: "unknown".to_string(),
                season: None,
                episode: None,
                confidence: 0.0,
                reason: "尚未配置 LLM，且 TMDB Specials 标题中未直接包含该文件编号；请手动填写季/集后确认入库".to_string(),
                used_llm: false,
            });
        }

        let system = "You are a Jellyfin/TMDB anime & TV media organizer expert. Given an unmatched video file path, its sibling files in the same download folder, and the show's TMDB Season 0 (Specials) episode list plus regular season counts, identify the exact Jellyfin TMDB mapping.\n\
Rules:\n\
1. Half-episodes like `20.5`, `21.5`, `13.5`, `OVA`, `OAD`, `SP` belong to TMDB Season 0 (`season: 0`) when matching an entry in `tmdb_specials` (e.g. Shiki 20.5 -> S00E01, Shiki 21.5 -> S00E02).\n\
2. If the file is a regular episode with unusual numbering, map to the exact regular `season` (>=1) and `episode` (>=1).\n\
3. If the file is clearly a bonus/non-episode extra (NCOP, NCED, PV, CM, Menu, Creditless, Trailer, Interview, Making-of) that should NOT be imported as an episode, set `action: \"extra\"`, `season: null`, `episode: null`.\n\
4. If genuinely ambiguous, set `action: \"unknown\"` with confidence < 0.5.\n\
Return ONLY valid JSON: {\"action\":\"match|extra|unknown\",\"season\":0 or integer or null,\"episode\":integer or null,\"confidence\":0.0..1.0,\"reason\":\"简短清晰中文说明\"}";

        let specials_json: Vec<Value> = tmdb_specials
            .iter()
            .take(30)
            .map(|e| {
                json!({
                    "episode": e.episode_number,
                    "name": e.name,
                    "air_date": e.air_date,
                })
            })
            .collect();
        let seasons_json: Vec<Value> = tmdb_regular_seasons
            .iter()
            .take(25)
            .map(|(s, name, cnt)| {
                json!({
                    "season": s,
                    "name": name,
                    "episode_count": cnt,
                })
            })
            .collect();
        let siblings_sample: Vec<&String> = sibling_files.iter().take(20).collect();

        let payload = serde_json::to_string(&json!({
            "media": {
                "title": media.title,
                "original_title": media.original_title,
                "year": media.year,
                "tmdb_id": media.tmdb_id,
                "is_anime": media.is_anime,
            },
            "file": {
                "filename": filename,
                "source_path": source_path,
                "size_mb": (file_size as f64 / 1_048_576.0).round(),
            },
            "sibling_files": siblings_sample,
            "tmdb_specials_season_0": specials_json,
            "tmdb_regular_seasons": seasons_json,
        }))?;

        let mut res: UnmatchedEpisodeSuggestion = self
            .call_json_typed(Some(&media.title), system, &payload)
            .await?;
        res.used_llm = true;
        res.confidence = res.confidence.clamp(0.0, 1.0);
        if res.action != "match" && res.action != "extra" {
            res.action = "unknown".to_string();
        }
        if res.action == "match" && (res.season.is_none() || res.episode.is_none_or(|e| e <= 0)) {
            res.action = "unknown".to_string();
        }
        Ok(res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_three_score_zones_correctly() {
        assert_eq!(classify_score_zone(95, 40, 85), ScoreZone::AutoAccept);
        assert_eq!(classify_score_zone(85, 40, 85), ScoreZone::AutoAccept);
        assert_eq!(classify_score_zone(84, 40, 85), ScoreZone::GrayZoneNeedsLlm);
        assert_eq!(classify_score_zone(40, 40, 85), ScoreZone::GrayZoneNeedsLlm);
        assert_eq!(classify_score_zone(39, 40, 85), ScoreZone::AutoReject);
    }

    #[test]
    fn matches_half_episode_specials_deterministically() {
        let specials = vec![
            TmdbEpisodeSummary {
                episode_number: 1,
                name: "第20.5話 屍鬼 犯".into(),
                air_date: Some("2011-05-25".into()),
            },
            TmdbEpisodeSummary {
                episode_number: 2,
                name: "第21.5話 屍鬼 怨".into(),
                air_date: Some("2011-06-22".into()),
            },
        ];
        let m1 = match_special_episode_deterministic(
            "[Moozzi2] Shiki - 20.5 (BD 1920x1080 x.264 Flac).mkv",
            &specials,
        )
        .expect("should match 20.5");
        assert_eq!(m1.action, "match");
        assert_eq!(m1.season, Some(0));
        assert_eq!(m1.episode, Some(1));
        assert!(m1.confidence >= 0.9);

        let m2 = match_special_episode_deterministic(
            "[Moozzi2] Shiki - 21.5 (BD 1920x1080 x.264 Flac).mkv",
            &specials,
        )
        .expect("should match 21.5");
        assert_eq!(m2.season, Some(0));
        assert_eq!(m2.episode, Some(2));
    }
}
