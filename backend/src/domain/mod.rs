use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use utoipa::ToSchema;

// ---------------------------------------------------------------------------
// Settings Models
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Default)]
pub struct TmdbSettings {
    pub api_key: String,
    #[serde(default = "default_language")]
    pub language: String,
}

fn default_language() -> String {
    "zh-CN".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Default)]
pub struct JellyfinSettings {
    pub url: String,
    pub api_key: String,
    #[serde(default)]
    pub auto_refresh: bool,
    #[serde(default)]
    pub path_prefix: String,
    #[serde(default)]
    pub local_path_prefix: String,
    #[serde(default)]
    pub excluded_library_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TransmissionSettings {
    pub url: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub download_dir: String,
    /// Path prefix inside Transmission (e.g. `/downloads`), mapped to `local_path_prefix` on host.
    #[serde(default)]
    pub remote_path_prefix: String,
    /// Local host mount path corresponding to `remote_path_prefix` (e.g. `/mnt/NAS/download/tr`).
    #[serde(default)]
    pub local_path_prefix: String,
}

impl Default for TransmissionSettings {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:9091/transmission/rpc".to_string(),
            username: String::new(),
            password: String::new(),
            download_dir: "/downloads/complete/jellint".to_string(),
            remote_path_prefix: String::new(),
            local_path_prefix: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrganizerSettings {
    pub movies_dir: String,
    pub series_dir: String,
    pub anime_dir: String,
    #[serde(default = "default_true")]
    pub prefer_hardlink: bool,
    #[serde(default = "default_min_video_mb")]
    pub min_video_size_mb: u64,
    #[serde(default = "default_true")]
    pub skip_subtitles_for_anime: bool,
    #[serde(default = "default_movie_folder_template")]
    pub movie_folder_template: String,
    #[serde(default = "default_movie_file_template")]
    pub movie_file_template: String,
    #[serde(default = "default_series_folder_template")]
    pub series_folder_template: String,
    #[serde(default = "default_season_folder_template")]
    pub season_folder_template: String,
    #[serde(default = "default_episode_file_template")]
    pub episode_file_template: String,
}

fn default_true() -> bool {
    true
}

fn default_min_video_mb() -> u64 {
    50
}

pub fn default_movie_folder_template() -> String {
    "{title}({year})[tmdbid-{tmdb_id}]".to_string()
}

pub fn default_movie_file_template() -> String {
    "{title}({year})".to_string()
}

pub fn default_series_folder_template() -> String {
    "{title}({year})[tmdbid-{tmdb_id}]".to_string()
}

pub fn default_season_folder_template() -> String {
    "Season{season:02}".to_string()
}

pub fn default_episode_file_template() -> String {
    "{title}.S{season:02}E{episode:02}".to_string()
}

impl Default for OrganizerSettings {
    fn default() -> Self {
        Self {
            movies_dir: "/media/Movies".to_string(),
            series_dir: "/media/TV".to_string(),
            anime_dir: "/media/Anime".to_string(),
            prefer_hardlink: true,
            min_video_size_mb: 50,
            skip_subtitles_for_anime: true,
            movie_folder_template: default_movie_folder_template(),
            movie_file_template: default_movie_file_template(),
            series_folder_template: default_series_folder_template(),
            season_folder_template: default_season_folder_template(),
            episode_file_template: default_episode_file_template(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LlmModelProfile {
    #[serde(default)]
    pub name: String,
    /// Optional OpenAI-compatible Base URL; empty inherits primary `llm_base_url`.
    #[serde(default)]
    pub base_url: String,
    /// Optional API key; empty inherits primary `llm_api_key`.
    #[serde(default)]
    pub api_key: String,
    pub model: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct ResolvedLlmEndpoint {
    pub key: String,
    pub label: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AssAppearanceConfig {
    #[serde(default = "default_ass_zh_font")]
    pub chinese_font_name: String,
    #[serde(default = "default_ass_zh_size")]
    pub chinese_font_size: u32,
    #[serde(default = "default_ass_zh_color")]
    pub chinese_primary_color: String,
    #[serde(default = "default_ass_outline_color")]
    pub chinese_outline_color: String,
    #[serde(default = "default_true")]
    pub chinese_bold: bool,
    #[serde(default = "default_ass_zh_outline")]
    pub chinese_outline: u32,
    #[serde(default = "default_ass_zh_shadow")]
    pub chinese_shadow: u32,

    #[serde(default = "default_ass_orig_font")]
    pub original_font_name: String,
    #[serde(default = "default_ass_orig_size")]
    pub original_font_size: u32,
    #[serde(default = "default_ass_orig_color")]
    pub original_primary_color: String,
    #[serde(default = "default_ass_outline_color")]
    pub original_outline_color: String,
    #[serde(default)]
    pub original_bold: bool,
    #[serde(default = "default_ass_orig_outline")]
    pub original_outline: u32,
    #[serde(default = "default_ass_orig_shadow")]
    pub original_shadow: u32,

    #[serde(default = "default_ass_bilingual_margin_v")]
    pub bilingual_margin_v: u32,

    #[serde(default = "default_ass_note_font")]
    pub note_font_name: String,
    #[serde(default = "default_ass_note_size")]
    pub note_font_size: u32,
    #[serde(default = "default_ass_note_color")]
    pub note_primary_color: String,
    #[serde(default = "default_ass_outline_color")]
    pub note_outline_color: String,
    #[serde(default = "default_true")]
    pub note_bold: bool,
    #[serde(default = "default_ass_note_outline")]
    pub note_outline: u32,
    #[serde(default = "default_ass_note_shadow")]
    pub note_shadow: u32,
    #[serde(default = "default_ass_note_margin_v")]
    pub note_margin_v: u32,
}

fn default_ass_zh_font() -> String {
    "Noto Sans CJK SC".to_string()
}
fn default_ass_zh_size() -> u32 {
    64
}
fn default_ass_zh_color() -> String {
    "#FFFF80".to_string()
}
fn default_ass_outline_color() -> String {
    "#000000".to_string()
}
fn default_ass_zh_outline() -> u32 {
    3
}
fn default_ass_zh_shadow() -> u32 {
    2
}
fn default_ass_orig_font() -> String {
    "Arial".to_string()
}
fn default_ass_orig_size() -> u32 {
    46
}
fn default_ass_orig_color() -> String {
    "#FFFFFF".to_string()
}
fn default_ass_orig_outline() -> u32 {
    2
}
fn default_ass_orig_shadow() -> u32 {
    1
}
fn default_ass_bilingual_margin_v() -> u32 {
    24
}
fn default_ass_note_font() -> String {
    "Noto Sans CJK SC".to_string()
}
fn default_ass_note_size() -> u32 {
    46
}
fn default_ass_note_color() -> String {
    "#E6F4FF".to_string()
}
fn default_ass_note_outline() -> u32 {
    3
}
fn default_ass_note_shadow() -> u32 {
    2
}
fn default_ass_note_margin_v() -> u32 {
    30
}

impl Default for AssAppearanceConfig {
    fn default() -> Self {
        Self {
            chinese_font_name: default_ass_zh_font(),
            chinese_font_size: default_ass_zh_size(),
            chinese_primary_color: default_ass_zh_color(),
            chinese_outline_color: default_ass_outline_color(),
            chinese_bold: true,
            chinese_outline: default_ass_zh_outline(),
            chinese_shadow: default_ass_zh_shadow(),
            original_font_name: default_ass_orig_font(),
            original_font_size: default_ass_orig_size(),
            original_primary_color: default_ass_orig_color(),
            original_outline_color: default_ass_outline_color(),
            original_bold: false,
            original_outline: default_ass_orig_outline(),
            original_shadow: default_ass_orig_shadow(),
            bilingual_margin_v: default_ass_bilingual_margin_v(),
            note_font_name: default_ass_note_font(),
            note_font_size: default_ass_note_size(),
            note_primary_color: default_ass_note_color(),
            note_outline_color: default_ass_outline_color(),
            note_bold: true,
            note_outline: default_ass_note_outline(),
            note_shadow: default_ass_note_shadow(),
            note_margin_v: default_ass_note_margin_v(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SubtitleSettings {
    #[serde(default = "default_sub_languages")]
    pub languages: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_download: bool,
    #[serde(default = "default_min_auto_score")]
    pub min_auto_score: i32,
    #[serde(default = "default_true")]
    pub skip_if_embedded_chinese: bool,
    #[serde(default)]
    pub subdl_api_key: String,
    #[serde(default)]
    pub opensubtitles_api_key: String,
    /// Optional Assrt API token (enables Assrt provider with anime pack & bare-title fallback).
    #[serde(default)]
    pub assrt_token: String,
    /// Enable SubHD Chinese provider (supports mirrors, nested archives, WeChat session reuse).
    #[serde(default = "default_true")]
    pub subhd_enabled: bool,
    /// Dedicated HTTP/HTTPS proxy used by SubHD ONLY after direct HTTP 403/429 rate limiting.
    #[serde(default)]
    pub subhd_proxy_url: String,
    /// Optional directory holding manually verified `subhd.me.cookies.txt` (defaults to `data/cache/subhd`).
    #[serde(default)]
    pub subhd_cookie_dir: String,
    /// Optional operator relay URL notified (rate-limited to 1/5min) when SubHD asks for a 6-digit WeChat code.
    #[serde(default)]
    pub subhd_notice_url: String,
    /// Optional Bearer/secret key sent to `subhd_notice_url`.
    #[serde(default)]
    pub subhd_notice_key: String,
    /// Optional `wechat2tg` WebUI verification helper URL displayed in manual search results.
    #[serde(default)]
    pub subhd_wechat2tg_verify_url: String,
    /// Dedicated HTTP/HTTPS proxy used by R3Sub ONLY after Cloudflare HTTP 403 challenges.
    #[serde(default)]
    pub r3sub_proxy_url: String,
    /// Optional R3Sub forum email for authenticated downloads (`R3_Vid` cookie).
    #[serde(default)]
    pub r3sub_username: String,
    /// Optional R3Sub forum password.
    #[serde(default)]
    pub r3sub_password: String,
    /// Enable Zimuku Chinese provider.
    #[serde(default = "default_true")]
    pub zimuku_enabled: bool,
    /// Enable SubtitleCat human-upload-only provider (machine-translated entries are always skipped).
    #[serde(default = "default_true")]
    pub subtitlecat_enabled: bool,
    /// Enable local-sibling reuse (reuses verified subtitles from same-duration local encodes).
    #[serde(default = "default_true")]
    pub local_sibling_enabled: bool,
    #[serde(default)]
    pub convert_trad_to_simp: bool,
    #[serde(default)]
    pub llm_enabled: bool,
    #[serde(default = "default_llm_base_url")]
    pub llm_base_url: String,
    #[serde(default)]
    pub llm_api_key: String,
    #[serde(default = "default_llm_model")]
    pub llm_model: String,
    /// Additional translation/review models for automatic failover or round-robin load spreading.
    #[serde(default)]
    pub llm_fallback_models: Vec<LlmModelProfile>,
    /// Multi-model scheduling strategy: `"failover"` (priority order) or `"round_robin"` (spread RPM).
    #[serde(default = "default_llm_routing_strategy")]
    pub llm_routing_strategy: String,
    #[serde(default = "default_true")]
    pub llm_bilingual_ass: bool,
    #[serde(default = "default_true")]
    pub llm_cultural_notes: bool,
    /// Number of neighboring read-only context cues sent before and after each translation batch.
    #[serde(default = "default_llm_context_lines")]
    pub llm_context_lines: usize,
    /// Target language code for LLM translation (default `"zh-Hans"`, supports `"zh-Hant"`, `"en"`, `"ja"`, etc.).
    #[serde(default = "default_llm_target_language")]
    pub llm_target_language: String,
    /// Locally derive `.llm.zh-Hant.ass/.srt` via `opencc -c s2twp.json` right after Simplified Chinese translation.
    #[serde(default)]
    pub llm_generate_traditional_opencc: bool,
    /// Strip hearing-impaired sound/music tags (preserving sung lyrics) before and during LLM translation.
    #[serde(default)]
    pub llm_omit_hi_cues: bool,
    /// Enable built-in in-process ONNX Cue-Guard semantic displacement verifier (or external sidecar if `llm_cue_guard_url` is set).
    #[serde(default)]
    pub llm_cue_guard_enabled: bool,
    /// Optional external `bazarr-cue-guard` ONNX sidecar URL (leave blank to use Jellint's built-in Rust ONNX Cue-Guard).
    #[serde(default)]
    pub llm_cue_guard_url: String,
    /// LLM output subtitle format: `"ass"` (styled bilingual ASS) or `"srt"`.
    #[serde(default = "default_llm_output_format")]
    pub llm_output_format: String,
    /// Customizable 1080p ASS appearance styles for Target, Original, and top-center Note tracks.
    #[serde(default)]
    pub llm_ass_style: AssAppearanceConfig,
    /// Optional Webhook / Apprise / Telegram relay URL for LLM translation completion/failure alerts.
    #[serde(default)]
    pub llm_notify_webhook_url: String,
    #[serde(default = "default_true")]
    pub llm_review_enabled: bool,
    #[serde(default = "default_llm_auto_accept_score")]
    pub llm_auto_accept_score: i32,
    #[serde(default = "default_llm_review_min_score")]
    pub llm_review_min_score: i32,
    /// Enable automatic circuit breaker cooldown when upstream LLM returns HTTP 429.
    #[serde(default = "default_true")]
    pub llm_circuit_breaker_enabled: bool,
    /// Default cooldown duration in seconds after HTTP 429 (overridden by Retry-After / retryAtMs if provided).
    #[serde(default = "default_llm_cooldown_seconds")]
    pub llm_cooldown_seconds: u64,
    /// Minimum spacing in milliseconds between consecutive LLM calls to smooth RPM spikes (0 disables).
    #[serde(default = "default_llm_min_interval_ms")]
    pub llm_min_interval_ms: u64,
    /// Enable offline audio/PGS/embedded-reference timeline validation before saving downloaded subtitles.
    #[serde(default = "default_true")]
    pub timing_validation_enabled: bool,
    /// Automatically shift/stretch or piecewise-align subtitles when a stable offset/FPS/cut jump is confirmed.
    #[serde(default = "default_true")]
    pub timing_auto_shift: bool,
    /// Strict Bazarr fail-closed mode: refuse to save unverified subtitles when reference extraction fails or is inconclusive.
    #[serde(default)]
    pub timing_fail_closed: bool,
}

fn default_llm_context_lines() -> usize {
    6
}

fn default_llm_target_language() -> String {
    "zh-Hans".to_string()
}

fn default_llm_output_format() -> String {
    "ass".to_string()
}

fn default_sub_languages() -> Vec<String> {
    vec!["zh-Hans".to_string(), "zh-Hant".to_string()]
}

fn default_min_auto_score() -> i32 {
    80
}

fn default_llm_auto_accept_score() -> i32 {
    85
}

fn default_llm_review_min_score() -> i32 {
    40
}

fn default_llm_cooldown_seconds() -> u64 {
    300
}

fn default_llm_min_interval_ms() -> u64 {
    2000
}

fn default_llm_base_url() -> String {
    "https://api.openai.com/v1".to_string()
}

fn default_llm_model() -> String {
    "gpt-4o-mini".to_string()
}

fn default_llm_routing_strategy() -> String {
    "failover".to_string()
}

impl SubtitleSettings {
    /// Resolves the ordered, deduplicated list of enabled LLM endpoints (primary model(s) first,
    /// followed by enabled `llm_fallback_models` inheriting blank `base_url` / `api_key`).
    pub fn resolved_llm_endpoints(&self) -> Vec<ResolvedLlmEndpoint> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let primary_base = self.llm_base_url.trim().trim_end_matches('/').to_string();
        let primary_key = self.llm_api_key.trim().to_string();

        if !primary_base.is_empty() {
            for raw_model in self.llm_model.split([',', '\n', ';']) {
                let model = raw_model.trim();
                if model.is_empty() {
                    continue;
                }
                let key = format!("{primary_base}::{model}");
                if seen.insert(key.clone()) {
                    out.push(ResolvedLlmEndpoint {
                        key,
                        label: model.to_string(),
                        base_url: primary_base.clone(),
                        api_key: primary_key.clone(),
                        model: model.to_string(),
                    });
                }
            }
        }

        for prof in &self.llm_fallback_models {
            if !prof.enabled {
                continue;
            }
            let model = prof.model.trim();
            if model.is_empty() {
                continue;
            }
            let base = if prof.base_url.trim().is_empty() {
                primary_base.clone()
            } else {
                prof.base_url.trim().trim_end_matches('/').to_string()
            };
            if base.is_empty() {
                continue;
            }
            let api_key = if prof.api_key.trim().is_empty() {
                primary_key.clone()
            } else {
                prof.api_key.trim().to_string()
            };
            let key = format!("{base}::{model}");
            if seen.insert(key.clone()) {
                let label = if prof.name.trim().is_empty() {
                    model.to_string()
                } else {
                    format!("{} ({model})", prof.name.trim())
                };
                out.push(ResolvedLlmEndpoint {
                    key,
                    label,
                    base_url: base,
                    api_key,
                    model: model.to_string(),
                });
            }
        }

        out
    }

    pub fn has_llm_configured(&self) -> bool {
        !self.resolved_llm_endpoints().is_empty()
    }
}

impl Default for SubtitleSettings {
    fn default() -> Self {
        Self {
            languages: default_sub_languages(),
            auto_download: true,
            min_auto_score: default_min_auto_score(),
            skip_if_embedded_chinese: true,
            subdl_api_key: String::new(),
            opensubtitles_api_key: String::new(),
            assrt_token: String::new(),
            subhd_enabled: true,
            subhd_proxy_url: String::new(),
            subhd_cookie_dir: String::new(),
            subhd_notice_url: String::new(),
            subhd_notice_key: String::new(),
            subhd_wechat2tg_verify_url: String::new(),
            r3sub_proxy_url: String::new(),
            r3sub_username: String::new(),
            r3sub_password: String::new(),
            zimuku_enabled: true,
            subtitlecat_enabled: true,
            local_sibling_enabled: true,
            convert_trad_to_simp: false,
            llm_enabled: false,
            llm_base_url: default_llm_base_url(),
            llm_api_key: String::new(),
            llm_model: default_llm_model(),
            llm_fallback_models: Vec::new(),
            llm_routing_strategy: default_llm_routing_strategy(),
            llm_bilingual_ass: true,
            llm_cultural_notes: true,
            llm_context_lines: default_llm_context_lines(),
            llm_target_language: default_llm_target_language(),
            llm_generate_traditional_opencc: false,
            llm_omit_hi_cues: false,
            llm_cue_guard_enabled: false,
            llm_cue_guard_url: String::new(),
            llm_output_format: default_llm_output_format(),
            llm_ass_style: AssAppearanceConfig::default(),
            llm_notify_webhook_url: String::new(),
            llm_review_enabled: true,
            llm_auto_accept_score: default_llm_auto_accept_score(),
            llm_review_min_score: default_llm_review_min_score(),
            llm_circuit_breaker_enabled: true,
            llm_cooldown_seconds: default_llm_cooldown_seconds(),
            llm_min_interval_ms: default_llm_min_interval_ms(),
            timing_validation_enabled: true,
            timing_auto_shift: true,
            timing_fail_closed: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AutopilotSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_autopilot_interval")]
    pub interval_minutes: u64,
    #[serde(default = "default_true")]
    pub auto_sync_jellyfin: bool,
    #[serde(default = "default_true")]
    pub auto_retry_requests: bool,
    #[serde(default = "default_true")]
    pub auto_cleanup_dup_subtitles: bool,
    #[serde(default = "default_true")]
    pub auto_grab_subtitles: bool,
    #[serde(default = "default_true")]
    pub auto_llm_translate_fallback: bool,
    #[serde(default)]
    pub auto_organize_library: bool,
}

fn default_autopilot_interval() -> u64 {
    60
}

impl Default for AutopilotSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_minutes: default_autopilot_interval(),
            auto_sync_jellyfin: true,
            auto_retry_requests: true,
            auto_cleanup_dup_subtitles: true,
            auto_grab_subtitles: true,
            auto_llm_translate_fallback: true,
            auto_organize_library: false,
        }
    }
}

fn default_resolution_priority() -> Vec<String> {
    vec!["2160p".to_string(), "1080p".to_string()]
}

fn default_min_seeders() -> u32 {
    1
}

/// Download resolution & quality preference settings (priority + automatic fallback chain).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct QualitySettings {
    /// Ordered list of accepted resolutions from highest to lowest priority,
    /// e.g. `["2160p", "1080p"]` means prefer 4K and automatically fall back to 1080p.
    #[serde(default = "default_resolution_priority")]
    pub resolution_priority: Vec<String>,
    /// Optional separate resolution chain for anime; empty means follow `resolution_priority`.
    #[serde(default)]
    pub anime_resolution_priority: Vec<String>,
    /// Reject releases whose explicit resolution is outside the priority list
    /// (e.g. reject 720p/480p when only 2160p → 1080p is accepted).
    #[serde(default = "default_true")]
    pub strict_resolution: bool,
    /// Allow releases that omit a resolution tag in their title as lowest-priority fallback.
    #[serde(default = "default_true")]
    pub allow_unknown_resolution: bool,
    /// Prefer HDR / Dolby Vision within the same resolution tier.
    #[serde(default = "default_true")]
    pub prefer_hdr: bool,
    /// Minimum seeders required for a release to qualify; dead higher-res torrents fall back cleanly.
    #[serde(default = "default_min_seeders")]
    pub min_seeders: u32,
}

impl QualitySettings {
    pub fn effective_resolutions(&self, is_anime: bool) -> Vec<String> {
        let raw = if is_anime && !self.anime_resolution_priority.is_empty() {
            &self.anime_resolution_priority
        } else {
            &self.resolution_priority
        };
        let mut out = Vec::new();
        for item in raw {
            let norm = normalize_resolution_token(item);
            if !norm.is_empty() && !out.iter().any(|x: &String| x == &norm) {
                out.push(norm);
            }
        }
        if out.is_empty() {
            default_resolution_priority()
        } else {
            out
        }
    }

    pub fn human_summary(&self, is_anime: bool) -> String {
        let chain = self.effective_resolutions(is_anime);
        let labels: Vec<&str> = chain
            .iter()
            .map(|r| match r.as_str() {
                "2160p" => "4K(2160p)",
                "1080p" => "1080p",
                "720p" => "720p",
                "480p" => "480p",
                other => other,
            })
            .collect();
        if labels.len() == 1 {
            if self.strict_resolution {
                format!("仅 {}", labels[0])
            } else {
                format!("优先 {}（允许回落）", labels[0])
            }
        } else {
            format!(
                "优先 {}（{}）",
                labels.join(" → "),
                if self.strict_resolution {
                    "不接受列表外清晰度"
                } else {
                    "必要时可继续回落"
                }
            )
        }
    }
}

pub fn normalize_resolution_token(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "4k" | "uhd" | "2160" | "2160p" | "3840x2160" => "2160p".to_string(),
        "1080" | "1080p" | "1080i" | "fhd" | "1920x1080" => "1080p".to_string(),
        "720" | "720p" | "hd" | "1280x720" => "720p".to_string(),
        "480" | "480p" | "sd" | "576p" => "480p".to_string(),
        _ => String::new(),
    }
}

impl Default for QualitySettings {
    fn default() -> Self {
        Self {
            resolution_priority: default_resolution_priority(),
            anime_resolution_priority: Vec::new(),
            strict_resolution: true,
            allow_unknown_resolution: true,
            prefer_hdr: true,
            min_seeders: default_min_seeders(),
        }
    }
}

fn default_telegram_api_base() -> String {
    "https://api.telegram.org".to_string()
}

/// Native Telegram Bot notification settings for subtitle downloads, LLM translation, and SubHD alerts.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NotificationSettings {
    #[serde(default)]
    pub telegram_enabled: bool,
    #[serde(default)]
    pub telegram_bot_token: String,
    #[serde(default)]
    pub telegram_chat_id: String,
    /// Optional custom Bot API base URL (default `https://api.telegram.org`) for reverse proxies.
    #[serde(default = "default_telegram_api_base")]
    pub telegram_api_base: String,
    /// Optional HTTP/HTTPS/SOCKS5 proxy URL used only for Telegram Bot API calls.
    #[serde(default)]
    pub telegram_proxy_url: String,
    #[serde(default = "default_true")]
    pub notify_on_subtitle_download: bool,
    #[serde(default = "default_true")]
    pub notify_on_llm_translate: bool,
    #[serde(default = "default_true")]
    pub notify_on_subhd_verify: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            telegram_enabled: false,
            telegram_bot_token: String::new(),
            telegram_chat_id: String::new(),
            telegram_api_base: default_telegram_api_base(),
            telegram_proxy_url: String::new(),
            notify_on_subtitle_download: true,
            notify_on_llm_translate: true,
            notify_on_subhd_verify: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Default)]
pub struct AppSettings {
    pub tmdb: TmdbSettings,
    pub jellyfin: JellyfinSettings,
    pub transmission: TransmissionSettings,
    pub organizer: OrganizerSettings,
    #[serde(default)]
    pub subtitles: SubtitleSettings,
    #[serde(default)]
    pub autopilot: AutopilotSettings,
    #[serde(default)]
    pub quality: QualitySettings,
    #[serde(default)]
    pub notifications: NotificationSettings,
}

// ---------------------------------------------------------------------------
// Core Entities
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Default)]
pub struct ProfileRules {
    #[serde(default)]
    pub preferred_resolutions: Vec<String>,
    #[serde(default)]
    pub preferred_groups: Vec<String>,
    #[serde(default)]
    pub preferred_languages: Vec<String>,
    #[serde(default)]
    pub excluded_terms: Vec<String>,
    #[serde(default)]
    pub min_seeders: u32,
    #[serde(default)]
    pub prefer_hdr: bool,
    #[serde(default)]
    pub strict_resolution: bool,
    #[serde(default = "default_true")]
    pub allow_unknown_resolution: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, ToSchema)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub is_anime_default: bool,
    pub rules_json: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, ToSchema)]
pub struct Indexer {
    pub id: i64,
    pub name: String,
    pub kind: String, // "torznab" | "rss"
    pub url: String,
    pub api_key: Option<String>,
    pub categories: Option<String>,
    pub enabled: bool,
    pub priority: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateIndexerInput {
    pub name: String,
    pub kind: String,
    pub url: String,
    pub api_key: Option<String>,
    pub categories: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_priority")]
    pub priority: i64,
}

fn default_priority() -> i64 {
    50
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, ToSchema)]
pub struct MediaItem {
    pub id: i64,
    pub tmdb_id: i64,
    pub media_type: String, // "movie" | "tv"
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub is_anime: bool,
    pub monitored: bool,
    pub status: String, // "wanted" | "downloading" | "partial" | "available"
    pub jellyfin_item_id: Option<String>,
    pub search_aliases_json: String,
    pub profile_id: Option<i64>,
    pub library_path: Option<String>,
    #[serde(default)]
    pub subtitle_status: String, // "embedded" | "external" | "llm" | "missing" | "unknown"
    pub subtitle_summary: Option<String>,
    #[serde(default)]
    pub naming_compliant: bool,
    pub suggested_path: Option<String>,
    pub collection_id: Option<i64>,
    pub collection_name: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, ToSchema)]
pub struct Season {
    pub id: i64,
    pub media_id: i64,
    pub season_number: i64,
    pub monitored: bool,
    pub episode_offset: i64,
    pub rss_url: Option<String>,
    pub fansub_filter: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, ToSchema)]
pub struct MediaRequest {
    pub id: i64,
    pub media_id: i64,
    pub requested_by: String,
    pub scope: String,
    pub status: String,
    pub note: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, ToSchema)]
pub struct DownloadTask {
    pub id: i64,
    pub torrent_hash: String,
    pub downloader: String,
    pub media_id: Option<i64>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    pub raw_title: String,
    pub download_url: Option<String>,
    pub state: String,
    pub progress: f64,
    pub error_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, ToSchema)]
pub struct UnmatchedFile {
    pub id: i64,
    pub download_task_id: Option<i64>,
    pub source_path: String,
    pub file_size: i64,
    pub suggested_media_id: Option<i64>,
    pub suggested_season: Option<i64>,
    pub suggested_episode: Option<i64>,
    pub reason: String,
    pub resolved: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, ToSchema)]
pub struct ActivityJob {
    pub id: i64,
    pub kind: String, // "download" | "subtitle" | "organize" | "sync"
    pub title: String,
    pub status: String, // "running" | "completed" | "failed"
    pub progress: f64,
    pub summary: Option<String>,
    pub error_message: Option<String>,
    #[serde(default)]
    pub logs: String,
    pub created_at: String,
    pub updated_at: String,
}

// ---------------------------------------------------------------------------
// Search & Release Models
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReleaseCandidate {
    pub indexer_id: i64,
    pub indexer_name: String,
    pub title: String,
    pub download_url: String,
    pub info_hash: Option<String>,
    pub size_bytes: Option<u64>,
    pub seeders: Option<u32>,
    pub peers: Option<u32>,
    pub published_at: Option<String>,
    pub parsed: ParsedRelease,
    pub score: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Default)]
pub struct ParsedRelease {
    pub title: String,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_end: Option<i32>,
    pub is_season_pack: bool,
    pub resolution: Option<String>,
    pub video_codec: Option<String>,
    pub hdr: bool,
    pub release_group: Option<String>,
    pub languages: Vec<String>,
}
