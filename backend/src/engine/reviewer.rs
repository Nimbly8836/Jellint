use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;

use crate::domain::{MediaItem, ReleaseCandidate, SubtitleSettings};
use crate::error::{AppError, AppResult};
use crate::providers::subtitle::SubtitleCandidate;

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
}

impl LlmReviewer {
    pub fn new(http: Client, settings: SubtitleSettings) -> Self {
        Self { http, settings }
    }

    pub fn is_ready(&self) -> bool {
        self.settings.llm_review_enabled
            && !self.settings.llm_base_url.trim().is_empty()
            && !self.settings.llm_model.trim().is_empty()
    }

    async fn call_json_review(&self, system_prompt: &str, user_payload: &str) -> AppResult<LlmReviewVerdict> {
        let base = self.settings.llm_base_url.trim().trim_end_matches('/');
        if base.is_empty() || self.settings.llm_model.trim().is_empty() {
            return Err(AppError::BadRequest(
                "请先在「设置 → 字幕 & LLM」配置 LLM Base URL 和模型".into(),
            ));
        }

        let body = json!({
            "model": self.settings.llm_model,
            "temperature": 0.1,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_payload }
            ]
        });

        let mut req = self
            .http
            .post(format!("{base}/chat/completions"))
            .timeout(Duration::from_secs(45))
            .json(&body);
        if !self.settings.llm_api_key.trim().is_empty() {
            req = req.bearer_auth(self.settings.llm_api_key.trim());
        }

        let resp = req.send().await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "LLM 审核请求返回 HTTP {}",
                resp.status()
            )));
        }

        let val: Value = resp.json().await?;
        let raw = val
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Upstream("LLM 审核返回空内容".into()))?
            .trim();

        let json_slice = raw
            .find('{')
            .and_then(|start| raw.rfind('}').map(|end| &raw[start..=end]))
            .unwrap_or(raw);

        let verdict: LlmReviewVerdict = serde_json::from_str(json_slice).map_err(|e| {
            let preview: String = raw.chars().take(160).collect();
            AppError::Upstream(format!("LLM 审核 JSON 解析失败: {e} (原文: {preview})"))
        })?;
        Ok(verdict)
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

        self.call_json_review(system, &payload).await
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

        self.call_json_review(system, &payload).await
    }

    /// Audits actual disk files inside a media folder to flag duplicate subtitles, misclassified extras/SPs,
    /// wrong episode offsets, or collection directory risks.
    pub async fn review_media_files(
        &self,
        media: &MediaItem,
        inspect_dir: &str,
        files: &[(String, u64, String, bool)],
    ) -> AppResult<LlmReviewVerdict> {
        let system = "You are a Jellyfin/Emby media library auditor. Inspect the actual disk files under a movie or series directory and flag anomalies: duplicate/spam subtitles (e.g. .chi.0.ass ... .chi.100.ass — keep the cleanest 1-2 subtitles like .chi.ass/.chi.srt and list redundant numbered copies in cleanup_paths), misplaced SP/OVA/extra videos, anime episode offset issues, or mixed collection folders. NEVER put the primary video file in cleanup_paths! Only put exact relative_path strings from the provided file list into cleanup_paths. Return ONLY valid JSON: {\"verdict\":\"approve|warn|reject\",\"selected_index\":null,\"summary\":\"简短中文体检结论\",\"issues\":[\"...\"],\"cleanup_paths\":[\"exact_relative_path\"]}.";

        // Send up to 160 file entries (keeping prompt compact while covering huge subtitle spam dirs)
        let compact_files: Vec<_> = files
            .iter()
            .take(160)
            .map(|(rel, sz, kind, primary)| {
                json!({
                    "relative_path": rel,
                    "size_bytes": sz,
                    "kind": kind,
                    "is_primary": primary,
                })
            })
            .collect();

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
            "files": compact_files,
        }))?;

        self.call_json_review(system, &payload).await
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
}
