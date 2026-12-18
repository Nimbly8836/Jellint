pub mod auth;
pub mod subtitle_ext;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use utoipa::{OpenApi, ToSchema};

use crate::config::AppConfig;
use crate::db::Database;
use crate::domain::{
    ActivityJob, AppSettings, CreateIndexerInput, DownloadTask, Indexer, MediaItem, MediaRequest,
    Profile, ProfileRules, QualitySettings, ReleaseCandidate, Season, UnmatchedFile,
};
use crate::engine::ass_cleaner::{
    decode_subtitle_bytes, llm_subtitle_filename, llm_subtitle_filename_with_ext,
    parse_subtitle_bytes_to_cues, parse_subtitle_preview, render_bilingual_ass_styled,
    render_bilingual_srt, strip_hi_from_cues, DialogueCue, SubtitlePreviewCue,
};
use crate::engine::translation_quality::{
    atomic_write_bytes, convert_simp_to_trad_text, is_chinese_target,
    send_llm_translation_notification, TranslationMediaContext,
};
use crate::engine::collection::{
    build_franchise_collections, canonical_franchise_stem_key, extract_franchise_stem,
    filter_franchise_candidates, format_collection_display_name, CollectionPlanResponse,
    PlannedCollection,
};
use crate::engine::identity::{
    archive_abnormal_season_dirs, detect_episode_title_language,
    detect_franchise_collection_or_abnormal_seasons, execute_franchise_pack_split,
    extract_dominant_filename_title, extract_dominant_filename_year, extract_folder_tmdbid,
    infer_library_anime_hint, is_ad_spam_video, is_title_strongly_mismatched,
    move_root_episodes_to_season_dir, purge_stale_identity_sidecars,
    root_episodes_without_explicit_season, scan_franchise_pack_subworks,
    score_identity_tmdb_candidate, score_root_episodes_against_season, write_tvshow_nfo,
    IdentityAuditIssue, IdentityAuditReport, SplitPackExecuteResponse, SplitPackPlanItem,
    SplitPackPreviewResponse,
};
use crate::engine::llm_guard;
use crate::engine::organizer::{
    apply_episode_offset, audit_existing_naming, build_destination_path, cleanup_empty_dirs,
    infer_season_from_path, is_sample_or_extra, is_video_file, map_jellyfin_path_to_local,
    sanitize_filename,
};
use crate::engine::parser::parse_release_title;
use crate::engine::reviewer::{classify_score_zone, LlmReviewVerdict, LlmReviewer, ScoreZone};
use crate::engine::scorer::{
    apply_quality_settings_to_rules, compare_candidates_by_quality_and_score,
    extract_candidate_info_hash, resolution_priority_rank, score_candidate,
};
use crate::engine::timing::{
    extract_or_load_reference, try_accept_with_pack_consensus, validate_and_align_subtitle,
    TimingSegment, TimingVerdict,
};
use crate::error::{AppError, AppResult};
use crate::providers::downloader::transmission::TransmissionClient;
use crate::providers::downloader::{AddTorrentRequest, AddedTorrent, DownloadClient, TorrentInfo};
use crate::providers::jellyfin::{JellyfinClient, JellyfinLibrary};
use crate::providers::rss::fetch_rss;
use crate::providers::sub_sources::{
    find_local_sibling_chinese_subtitle, AssrtProvider, SubhdProvider, SubtitleCatProvider,
    ZimukuProvider,
};
use crate::providers::subtitle::{
    canonical_subtitle_rejection_key, clean_subtitle_search_variants, convert_trad_to_simp_bytes,
    extract_all_subtitles, extract_best_subtitle, extract_embedded_text_cues_with_lang_and_pid,
    extract_sub_series_title_from_path, load_cached_cues, normalize_lang_tag,
    parse_episode_key_from_filename, save_cached_cues, score_title_relevance, subtitle_cache_path,
    AnimeToshoProvider, ExtractedSubtitleFile, KitsunekkoProvider, OpenAiSubtitleTranslator,
    OpenSubtitlesProvider, OpenSubtitlesPublicProvider, R3SubProvider, SubDlProvider,
    SubtitleCandidate, SubtitleProvider, SubtitleSearchQuery, TsukiHimeProvider, XunleiProvider,
};
use crate::providers::tmdb::{
    TmdbClient, TmdbDetail, TmdbDiscoverFilter, TmdbMultilingualTitles, TmdbPersonFilmography,
    TmdbPersonSummary, TmdbSummary,
};
use crate::providers::torznab::{
    search_torznab, search_torznab_with_scope, TorznabSearchScope,
};

struct RunningJobControl {
    abort_handle: tokio::task::AbortHandle,
    child_pid: Arc<AtomicU32>,
}

/// Tracks active background jobs so users can cancel them (aborting Tokio task + killing child ffmpeg).
#[derive(Clone, Default)]
pub struct JobControlRegistry {
    inner: Arc<Mutex<HashMap<i64, RunningJobControl>>>,
}

impl JobControlRegistry {
    pub fn register(
        &self,
        job_id: i64,
        abort_handle: tokio::task::AbortHandle,
        child_pid: Arc<AtomicU32>,
    ) {
        if let Ok(mut map) = self.inner.lock() {
            map.insert(
                job_id,
                RunningJobControl {
                    abort_handle,
                    child_pid,
                },
            );
        }
    }

    pub fn unregister(&self, job_id: i64) {
        if let Ok(mut map) = self.inner.lock() {
            map.remove(&job_id);
        }
    }

    /// Aborts the background Tokio task and kills any tracked child process (e.g. `ffmpeg`).
    pub fn cancel(&self, job_id: i64) -> bool {
        let entry = self.inner.lock().ok().and_then(|mut m| m.remove(&job_id));
        let Some(ctrl) = entry else {
            return false;
        };
        ctrl.abort_handle.abort();
        let pid = ctrl.child_pid.swap(0, Ordering::SeqCst);
        if pid > 0 {
            let _ = std::process::Command::new("kill")
                .args(["-9", &pid.to_string()])
                .status();
        }
        true
    }
}

#[derive(Clone, Default)]
pub struct MediaDiskStat {
    pub exists: bool,
    pub total_bytes: u64,
    pub video_files: u32,
    pub subtitle_files: u32,
    pub formats: HashMap<String, u32>,
}

type DiskStatsSnapshot = (std::time::Instant, HashMap<i64, MediaDiskStat>);

#[derive(Clone)]
pub struct AppState {
    pub config: AppConfig,
    pub db: Database,
    pub http: Client,
    pub jobs: JobControlRegistry,
    pub disk_stats_cache: Arc<Mutex<Option<DiskStatsSnapshot>>>,
    pub imdb_id_cache: Arc<Mutex<HashMap<(String, i64), Option<String>>>>,
    pub multilingual_titles_cache:
        Arc<Mutex<HashMap<(String, i64), Option<TmdbMultilingualTitles>>>>,
    pub subtitle_autopilot_cursor: Arc<AtomicUsize>,
}

impl AppState {
    pub fn new(config: AppConfig, db: Database, http: Client) -> Self {
        Self {
            config,
            db,
            http,
            jobs: JobControlRegistry::default(),
            disk_stats_cache: Arc::new(Mutex::new(None)),
            imdb_id_cache: Arc::new(Mutex::new(HashMap::new())),
            multilingual_titles_cache: Arc::new(Mutex::new(HashMap::new())),
            subtitle_autopilot_cursor: Arc::new(AtomicUsize::new(0)),
        }
    }
}

/// Increment when timing-verifier accuracy improves so old automatic timing rejections auto-expire
/// while `user_rejected` manual blacklists stay active forever.
const SUBTITLE_VERIFIER_VERSION: i64 = 2;

fn compute_video_fingerprint(video_path: &std::path::Path) -> Option<String> {
    let meta = std::fs::metadata(video_path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Some(format!(
        "{}|{}|{mtime}",
        video_path.to_string_lossy(),
        meta.len()
    ))
}

/// Deterministic 128-bit content hash (zero extra crate deps) to catch identical bad subtitles
/// re-uploaded across different providers under different IDs.
fn subtitle_content_hash(bytes: &[u8]) -> String {
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x100000001b3u64.wrapping_mul(0x9e3779b97f4a7c15);
    for (i, &b) in bytes.iter().enumerate() {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x100000001b3);
        h2 ^= (b as u64).wrapping_add((i as u64).rotate_left(7));
        h2 = h2.wrapping_mul(0x9e3779b97f4a7c15);
    }
    format!("{:016x}{:016x}:{:x}", h1, h2, bytes.len())
}

async fn resolve_multilingual_titles(
    state: &AppState,
    settings: &AppSettings,
    media_type: &str,
    tmdb_id: i64,
) -> Option<TmdbMultilingualTitles> {
    if tmdb_id <= 0 {
        return None;
    }
    let key = (
        if media_type == "tv" { "tv" } else { "movie" }.to_string(),
        tmdb_id,
    );
    if let Ok(cache) = state.multilingual_titles_cache.lock() {
        if let Some(hit) = cache.get(&key) {
            return hit.clone();
        }
    }
    let tmdb = TmdbClient::new(state.http.clone(), settings.tmdb.clone());
    let resolved = tmdb.fetch_multilingual_titles(&key.0, tmdb_id).await;
    if let Some(ref info) = resolved {
        if let Some(ref imdb) = info.imdb_id {
            if let Ok(mut imdb_cache) = state.imdb_id_cache.lock() {
                imdb_cache.insert(key.clone(), Some(imdb.clone()));
            }
        }
    }
    if let Ok(mut cache) = state.multilingual_titles_cache.lock() {
        cache.insert(key, resolved.clone());
    }
    resolved
}

fn is_latin_query_str(s: &str) -> bool {
    let latin = s.chars().filter(|c| c.is_ascii_alphabetic()).count();
    let non_ascii = s
        .chars()
        .filter(|c| !c.is_ascii() && c.is_alphanumeric())
        .count();
    latin >= 3 && latin >= non_ascii * 2
}

fn has_cjk_without_kana(s: &str) -> bool {
    let has_han = s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    let has_kana = s
        .chars()
        .any(|c| ('\u{3040}'..='\u{309F}').contains(&c) || ('\u{30A0}'..='\u{30FF}').contains(&c));
    has_han && !has_kana
}

/// Builds `(primary_title, alt_titles)` from user/media titles + TMDB multilingual metadata.
/// - Strips `(YYYY)` / `[tmdbid-...]` noise and generates punctuation-normalized search variants.
/// - When `lang_mode == "en"`, promotes the TMDB English title (e.g. `Final Yamato`) to primary.
/// - Otherwise promotes Chinese (Han without Japanese Kana) titles ahead of raw Japanese Kana
///   original titles so Chinese subtitle providers get the cleanest Chinese title first.
fn build_multilingual_query_titles(
    user_title: &str,
    extra_titles: &[&str],
    multi: Option<&TmdbMultilingualTitles>,
    lang_mode: &str,
) -> (String, Vec<String>) {
    let mut pool: Vec<String> = Vec::new();
    let mut push_with_variants = |s: &str| {
        for v in clean_subtitle_search_variants(s) {
            if !pool.iter().any(|x| x.eq_ignore_ascii_case(&v)) {
                pool.push(v);
            }
        }
    };

    if lang_mode == "en" {
        if let Some(m) = multi {
            if let Some(ref en) = m.en_title {
                push_with_variants(en);
            }
            for a in &m.alt_titles {
                if is_latin_query_str(a) {
                    push_with_variants(a);
                }
            }
        }
        if is_latin_query_str(user_title) {
            push_with_variants(user_title);
        }
        for e in extra_titles {
            if is_latin_query_str(e) {
                push_with_variants(e);
            }
        }
        push_with_variants(user_title);
        for e in extra_titles {
            push_with_variants(e);
        }
        if let Some(m) = multi {
            if let Some(ref orig) = m.original_title {
                push_with_variants(orig);
            }
            if let Some(ref cn) = m.zh_cn_title {
                push_with_variants(cn);
            }
            if let Some(ref tw) = m.zh_tw_title {
                push_with_variants(tw);
            }
            for a in &m.alt_titles {
                push_with_variants(a);
            }
        }
    } else {
        // If user typed a non-Kana query (Chinese or English), honor it first; if user_title is
        // raw Japanese Kana (e.g. `オッドタクシー` from original_title), promote Chinese & English first!
        let user_has_kana = user_title
            .chars()
            .any(|c| ('\u{3040}'..='\u{309F}').contains(&c) || ('\u{30A0}'..='\u{30FF}').contains(&c));
        if !user_has_kana {
            push_with_variants(user_title);
        }
        for e in extra_titles {
            if has_cjk_without_kana(e) {
                push_with_variants(e);
            }
        }
        if let Some(m) = multi {
            if let Some(ref cn) = m.zh_cn_title {
                push_with_variants(cn);
            }
            if let Some(ref tw) = m.zh_tw_title {
                push_with_variants(tw);
            }
            if let Some(ref en) = m.en_title {
                push_with_variants(en);
            }
        }
        push_with_variants(user_title);
        for e in extra_titles {
            push_with_variants(e);
        }
        if let Some(m) = multi {
            if let Some(ref orig) = m.original_title {
                push_with_variants(orig);
            }
            for a in &m.alt_titles {
                push_with_variants(a);
            }
        }
    }

    let primary = pool
        .first()
        .cloned()
        .unwrap_or_else(|| user_title.trim().to_string());
    let alt_titles = if pool.len() > 1 {
        pool.into_iter().skip(1).collect()
    } else {
        vec![]
    };
    (primary, alt_titles)
}

/// Injects distinctive TMDB season arc names (e.g. Bleach S17 -> `Bleach Thousand-Year Blood War`)
/// into `alt_titles` so multi-arc anime find subtitles indexed under their arc/cour title.
fn append_season_arc_titles(
    primary: &str,
    alt_titles: &mut Vec<String>,
    multi: Option<&TmdbMultilingualTitles>,
    season: Option<i32>,
) {
    let (Some(m), Some(s)) = (multi, season) else {
        return;
    };
    let Some(arc) = m.season_names.get(&s) else {
        return;
    };
    let base_en = m.en_title.as_deref().unwrap_or(primary).trim();
    let mut additions: Vec<String> = Vec::new();
    if !base_en.is_empty() && !arc.to_ascii_lowercase().contains(&base_en.to_ascii_lowercase()) {
        additions.extend(clean_subtitle_search_variants(&format!("{base_en} {arc}")));
    }
    additions.extend(clean_subtitle_search_variants(arc));
    for cand in additions.into_iter().rev() {
        if !cand.eq_ignore_ascii_case(primary)
            && !alt_titles.iter().any(|x| x.eq_ignore_ascii_case(&cand))
        {
            alt_titles.insert(0, cand);
        }
    }
}

async fn resolve_imdb_id(
    state: &AppState,
    settings: &AppSettings,
    media_type: &str,
    tmdb_id: i64,
) -> Option<String> {
    if tmdb_id <= 0 {
        return None;
    }
    let key = (
        if media_type == "tv" { "tv" } else { "movie" }.to_string(),
        tmdb_id,
    );
    if let Ok(cache) = state.imdb_id_cache.lock() {
        if let Some(hit) = cache.get(&key) {
            return hit.clone();
        }
    }
    let tmdb = TmdbClient::new(state.http.clone(), settings.tmdb.clone());
    let resolved = tmdb.fetch_imdb_id(&key.0, tmdb_id).await;
    if let Ok(mut cache) = state.imdb_id_cache.lock() {
        cache.insert(key, resolved.clone());
    }
    resolved
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub arch: String,
    pub os: String,
    pub ffmpeg_bin: String,
    pub hwaccels: Vec<String>,
    pub active_hwaccel: Option<String>,
    pub apple_videotoolbox: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ConnectionTestResponse {
    pub ok: bool,
    pub message: String,
}

#[derive(Debug, Deserialize)]
pub struct TrendingQuery {
    #[serde(default = "default_media_type")]
    pub media_type: String,
    #[serde(default = "default_page")]
    pub page: u32,
}

fn default_media_type() -> String {
    "all".to_string()
}

fn default_page() -> u32 {
    1
}

#[derive(Debug, Deserialize)]
pub struct DiscoverSearchQuery {
    pub q: String,
    #[serde(default = "default_page")]
    pub page: u32,
}

#[derive(Debug, Deserialize)]
pub struct ReleaseSearchQuery {
    pub q: String,
    pub profile_id: Option<i64>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateMediaRequestInput {
    pub tmdb_id: i64,
    pub media_type: String,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    #[serde(default)]
    pub is_anime: bool,
    #[serde(default = "default_requester")]
    pub requested_by: String,
    #[serde(default = "default_scope")]
    pub scope: String,
    pub note: Option<String>,
}

fn default_requester() -> String {
    "admin".to_string()
}

fn default_scope() -> String {
    "all".to_string()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateSeasonConfigInput {
    pub season_number: i64,
    #[serde(default)]
    pub episode_offset: i64,
    pub rss_url: Option<String>,
    pub fansub_filter: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct GrabReleaseInput {
    pub download_url: String,
    pub raw_title: String,
    pub media_id: Option<i64>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    pub download_dir: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GrabReleaseResponse {
    pub added: AddedTorrent,
    pub task: DownloadTask,
}

#[derive(Debug, Deserialize)]
pub struct SubtitleSearchParams {
    pub title: String,
    pub tmdb_id: Option<i64>,
    pub media_id: Option<i64>,
    pub media_type: Option<String>,
    pub relative_path: Option<String>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    /// Optional language mode: "zh" (default), "en", or "all"
    pub lang: Option<String>,
    /// Optional comma-separated provider allowlist (e.g. `"subhd,assrt,r3sub"`). Empty searches all.
    pub providers: Option<String>,
    /// Optional custom search keyword without overriding canonical media titles for relevance scoring.
    pub keyword: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RejectSubtitleInput {
    pub media_id: i64,
    pub provider: String,
    pub candidate_id: String,
    pub download_url: String,
    pub filename: String,
    pub relative_path: Option<String>,
    pub episode: Option<i32>,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ClearRejectionsQuery {
    pub relative_path: Option<String>,
    pub episode: Option<i32>,
    /// Optional single candidate key to un-blacklist instead of clearing all rejections.
    pub candidate_key: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RejectSubtitleResponse {
    pub ok: bool,
    pub count: u64,
    pub message: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DownloadSubtitleInput {
    pub media_id: i64,
    pub provider: String,
    pub candidate_id: String,
    pub download_url: String,
    pub filename: String,
    pub language: String,
    pub episode: Option<i32>,
    /// Optional relative path to a specific episode video inside a TV series directory.
    #[serde(default)]
    pub relative_path: Option<String>,
    #[serde(default)]
    pub skip_timing_check: bool,
    /// When true (typically for downloaded English subtitles), immediately launch LLM bilingual translation.
    #[serde(default)]
    pub auto_translate: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DownloadSubtitleResponse {
    pub saved_path: String,
    pub saved_count: usize,
    pub bytes: usize,
    pub message: String,
    pub timing: Option<TimingVerdict>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct VerifySubtitleTimingInput {
    pub relative_path: String,
    #[serde(default)]
    pub apply: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VerifySubtitleTimingResponse {
    pub relative_path: String,
    pub applied: bool,
    pub verdict: TimingVerdict,
    pub message: String,
}

#[derive(Debug, Deserialize)]
pub struct SubtitlePreviewQuery {
    pub relative_path: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SubtitlePreviewResponse {
    pub relative_path: String,
    pub format: String,
    pub is_bilingual: bool,
    pub is_llm: bool,
    pub total_cues: usize,
    pub note_count: usize,
    pub cues: Vec<SubtitlePreviewCue>,
    pub raw_sample: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AutoGrabSubtitlesInput {
    pub ids: Option<Vec<i64>>,
    /// Optional targeted episode relative paths (when grabbing only specific missing episodes of a series).
    #[serde(default)]
    pub relative_paths: Option<Vec<String>>,
    pub min_score: Option<i32>,
    pub limit: Option<usize>,
    #[serde(default)]
    pub background: bool,
    /// Optional override for LLM translation fallback. When omitted (`None`), automatically
    /// enables LLM fallback whenever LLM base URL and model are configured in Settings.
    #[serde(default)]
    pub fallback_llm: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AutoGrabItemResult {
    pub media_id: i64,
    pub title: String,
    pub status: String, // "downloaded" | "skipped" | "failed"
    pub provider: Option<String>,
    pub score: Option<i32>,
    pub saved_path: Option<String>,
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AutoGrabSubtitlesResponse {
    pub job_id: Option<i64>,
    pub started_in_background: bool,
    pub min_score: i32,
    pub processed: usize,
    pub downloaded: usize,
    pub skipped: usize,
    pub failed: usize,
    pub queued_llm_count: usize,
    pub llm_queue_job_id: Option<i64>,
    pub items: Vec<AutoGrabItemResult>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TranslateSubtitleInput {
    pub media_id: i64,
    /// Optional relative path to translate a single specific episode inside a TV series directory.
    #[serde(default)]
    pub relative_path: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TranslateSubtitleResponse {
    pub job_id: Option<i64>,
    pub saved_path: String,
    pub cue_count: usize,
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct JellyfinSyncResponse {
    pub total_synced: usize,
    pub movies: usize,
    pub series: usize,
    pub missing_subtitles: usize,
    pub needs_rename: usize,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RenameMediaInput {
    #[serde(default = "default_true_bool")]
    pub dry_run: bool,
    pub target_path: Option<String>,
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DiskFileEntry {
    pub relative_path: String,
    pub size_bytes: u64,
    pub kind: String, // "video" | "subtitle" | "other"
    pub is_primary: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct EmbeddedSubtitleStream {
    pub index: usize,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DuplicateVideoCandidate {
    pub relative_path: String,
    pub size_bytes: u64,
    pub resolution_hint: String,
    pub has_chinese_sub: bool,
    pub recommended_keep: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DuplicateVideoGroup {
    pub key: String,
    pub label: String,
    pub candidates: Vec<DuplicateVideoCandidate>,
    pub reclaimable_bytes: u64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MediaFilesResponse {
    pub media_id: i64,
    pub title: String,
    pub media_type: String,
    pub local_path: String,
    pub inspect_dir: String,
    pub exists: bool,
    pub suggested_path: Option<String>,
    pub files: Vec<DiskFileEntry>,
    pub embedded_subtitles: Vec<EmbeddedSubtitleStream>,
    pub duplicate_groups: Vec<DuplicateVideoGroup>,
    pub reclaimable_bytes: u64,
    pub duplicate_subtitle_count: usize,
    pub duplicate_subtitle_bytes: u64,
    pub duplicate_subtitle_samples: Vec<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SetSubtitleIgnoreInput {
    pub ignored: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BatchSubtitleIgnoreInput {
    pub ids: Vec<i64>,
    pub ignored: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SubtitleIgnoreResponse {
    pub updated: usize,
    pub ignored: bool,
    pub message: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DedupeSubtitlesInput {
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DedupeMediaSummary {
    pub media_id: i64,
    pub title: String,
    pub duplicate_files: usize,
    pub reclaimable_bytes: u64,
    pub kept_files: usize,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DedupeSubtitlesResponse {
    pub dry_run: bool,
    pub affected_media: usize,
    pub duplicate_files: usize,
    pub deleted_files: usize,
    pub reclaimed_bytes: u64,
    pub message: String,
    pub details: Vec<DedupeMediaSummary>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CleanupFilesInput {
    pub relative_paths: Vec<String>,
    /// Explicitly opt in to deleting verified duplicate video versions (server enforces keeping >=1 copy per group).
    #[serde(default)]
    pub allow_duplicate_videos: bool,
    /// Optional map of deleted video relative_path -> kept video relative_path to migrate Chinese sidecar subtitles before removal.
    #[serde(default)]
    pub migrate_subs_to: HashMap<String, String>,
    /// When true, also remove leftover sibling subtitle/nfo files belonging to deleted duplicate videos.
    #[serde(default)]
    pub remove_sibling_subs: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AutopilotRunResponse {
    pub job_id: Option<i64>,
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CleanupFilesResponse {
    pub deleted: usize,
    pub skipped: usize,
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RenameMoveItem {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RenameMediaResponse {
    pub dry_run: bool,
    pub executed: bool,
    pub source_exists: bool,
    pub moves: Vec<RenameMoveItem>,
    pub message: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BatchRenameMediaInput {
    pub ids: Vec<i64>,
    #[serde(default = "default_true_bool")]
    pub dry_run: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BatchRenameItemResult {
    pub media_id: i64,
    pub title: String,
    pub ok: bool,
    pub source_exists: bool,
    pub moves: Vec<RenameMoveItem>,
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BatchRenameMediaResponse {
    pub dry_run: bool,
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub items: Vec<BatchRenameItemResult>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DownloadsOverview {
    pub tasks: Vec<DownloadTask>,
    pub live_torrents: Vec<TorrentInfo>,
    pub transmission_error: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TasksOverview {
    pub live_torrents: Vec<TorrentInfo>,
    pub transmission_error: Option<String>,
    pub download_tasks: Vec<DownloadTask>,
    pub jobs: Vec<ActivityJob>,
}

#[derive(OpenApi)]
#[openapi(
    paths(
        health,
        get_settings,
        save_settings,
        test_connection,
        discover_trending,
        discover_search,
        discover_detail,
        list_indexers,
        create_indexer,
        delete_indexer,
        search_releases,
        list_profiles,
        list_media,
        get_media_files,
        review_media_files,
        cleanup_media_files,
        verify_media_subtitle_timing,
        preview_media_subtitle,
        list_seasons,
        upsert_season,
        rename_media,
        batch_rename_media,
        list_jellyfin_libraries,
        sync_jellyfin_library,
        list_requests,
        create_request,
        retry_request_search,
        list_downloads,
        retry_organize_download,
        grab_release,
        list_tasks,
        clear_finished_jobs,
        cancel_job,
        delete_job,
        retry_job,
        run_autopilot,
        list_unmatched,
        search_subtitles,
        download_subtitle,
        auto_grab_subtitles,
        translate_subtitle,
    ),
    components(schemas(
        HealthResponse,
        ConnectionTestResponse,
        AppSettings,
        QualitySettings,
        Indexer,
        CreateIndexerInput,
        Profile,
        ProfileRules,
        MediaItem,
        DiskFileEntry,
        EmbeddedSubtitleStream,
        DuplicateVideoCandidate,
        DuplicateVideoGroup,
        MediaFilesResponse,
        SetSubtitleIgnoreInput,
        BatchSubtitleIgnoreInput,
        SubtitleIgnoreResponse,
        DedupeSubtitlesInput,
        DedupeMediaSummary,
        DedupeSubtitlesResponse,
        LlmReviewVerdict,
        CleanupFilesInput,
        CleanupFilesResponse,
        AutopilotRunResponse,
        Season,
        JellyfinLibrary,
        JellyfinSyncResponse,
        RenameMediaInput,
        RenameMoveItem,
        RenameMediaResponse,
        BatchRenameMediaInput,
        BatchRenameItemResult,
        BatchRenameMediaResponse,
        MediaRequest,
        CreateMediaRequestInput,
        UpdateSeasonConfigInput,
        DownloadTask,
        DownloadsOverview,
        OrganizeDownloadResponse,
        TasksOverview,
        ActivityJob,
        JobActionResponse,
        GrabReleaseInput,
        GrabReleaseResponse,
        UnmatchedFile,
        ReleaseCandidate,
        SubtitleCandidate,
        DownloadSubtitleInput,
        DownloadSubtitleResponse,
        VerifySubtitleTimingInput,
        VerifySubtitleTimingResponse,
        SubtitlePreviewCue,
        SubtitlePreviewResponse,
        TimingSegment,
        TimingVerdict,
        AutoGrabSubtitlesInput,
        AutoGrabItemResult,
        AutoGrabSubtitlesResponse,
        TranslateSubtitleInput,
        TranslateSubtitleResponse,
        TmdbSummary,
        TmdbDetail,
        TorrentInfo,
        AddedTorrent,
    )),
    info(
        title = "Jellint API",
        version = "0.1.0",
        description = "Unified media discovery, Torznab/RSS search, Transmission download, and Jellyfin organization API"
    )
)]
pub struct ApiDoc;

pub fn build_router(state: AppState) -> Router {
    let public_api = Router::new()
        .route("/health", get(health))
        .route("/auth/status", get(auth::auth_status))
        .route("/auth/setup", post(auth::auth_setup))
        .route("/auth/login", post(auth::auth_login))
        .route("/auth/logout", post(auth::auth_logout));

    let protected_api = Router::new()
        .route("/auth/change-password", post(auth::auth_change_password))
        .route("/dashboard/stats", get(dashboard_stats))
        .route("/openapi.json", get(openapi_json))
        .route("/settings", get(get_settings).put(save_settings))
        .route("/settings/test/{service}", post(test_connection))
        .route("/discover/trending", get(discover_trending))
        .route("/discover/browse", get(discover_browse))
        .route("/discover/search", get(discover_search))
        .route("/discover/people/search", get(discover_people_search))
        .route("/discover/person/{person_id}", get(discover_person))
        .route("/discover/recommendations", get(discover_recommendations))
        .route(
            "/discover/collection/{collection_id}",
            get(discover_collection),
        )
        .route(
            "/discover/{media_type}/{tmdb_id}/recommendations",
            get(discover_item_recommendations),
        )
        .route(
            "/discover/{media_type}/{tmdb_id}/series",
            get(discover_media_series),
        )
        .route("/discover/{media_type}/{tmdb_id}", get(discover_detail))
        .route("/indexers", get(list_indexers).post(create_indexer))
        .route("/indexers/{id}", delete(delete_indexer))
        .route("/search/releases", get(search_releases))
        .route("/profiles", get(list_profiles))
        .route("/media", get(list_media))
        .route("/media/{id}", delete(delete_media_item))
        .route("/media/{id}/image/{kind}", get(get_media_image))
        .route("/media/batch-delete", post(batch_delete_media_items))
        .route("/media/{id}/files", get(get_media_files))
        .route(
            "/media/{id}/subtitle-episodes",
            get(get_media_subtitle_episodes),
        )
        .route("/media/{id}/review", post(review_media_files))
        .route("/media/{id}/cleanup", post(cleanup_media_files))
        .route("/media/{id}/subtitle-ignore", post(set_media_subtitle_ignore))
        .route("/media/batch-subtitle-ignore", post(batch_set_media_subtitle_ignore))
        .route("/media/{id}/subtitles/dedupe", post(dedupe_media_subtitles))
        .route(
            "/media/{id}/subtitles/verify",
            post(verify_media_subtitle_timing),
        )
        .route(
            "/media/{id}/subtitles/preview",
            get(preview_media_subtitle),
        )
        .route(
            "/media/{id}/subtitles/upload",
            post(subtitle_ext::upload_media_subtitles),
        )
        .route(
            "/media/{id}/subtitles/season-replace/preview",
            post(subtitle_ext::preview_season_subtitle_replace),
        )
        .route(
            "/media/{id}/subtitles/season-replace/apply",
            post(subtitle_ext::apply_season_subtitle_replace),
        )
        .route("/media/{id}/seasons", get(list_seasons).put(upsert_season))
        .route("/media/{id}/rename", post(rename_media))
        .route("/media/batch-rename", post(batch_rename_media))
        .route("/library/audit-identity", post(audit_library_identity))
        .route("/library/fix-identity", post(fix_library_identity))
        .route("/library/collections/plan", post(plan_library_collections))
        .route(
            "/library/collections/sync-jellyfin",
            post(sync_library_collections_to_jellyfin),
        )
        .route("/library/split-pack/preview", post(preview_split_franchise_pack))
        .route("/library/split-pack/execute", post(execute_split_franchise_pack))
        .route("/jellyfin/libraries", get(list_jellyfin_libraries))
        .route("/jellyfin/sync", post(sync_jellyfin_library))
        .route("/requests", get(list_requests).post(create_request))
        .route("/requests/batch", post(create_batch_requests))
        .route("/requests/{id}", delete(delete_request))
        .route("/requests/{id}/search", post(retry_request_search))
        .route("/downloads", get(list_downloads))
        .route("/downloads/{id}/organize", post(retry_organize_download))
        .route("/downloads/grab", post(grab_release))
        .route("/tasks", get(list_tasks))
        .route("/tasks/jobs", delete(clear_finished_jobs))
        .route("/tasks/jobs/{id}", delete(delete_job))
        .route("/tasks/jobs/{id}/cancel", post(cancel_job))
        .route("/tasks/jobs/{id}/retry", post(retry_job))
        .route("/autopilot/run", post(run_autopilot))
        .route("/subtitles/search", get(search_subtitles))
        .route("/subtitles/download", post(download_subtitle))
        .route("/subtitles/reject", post(reject_subtitle_candidate))
        .route(
            "/subtitles/rejections/{media_id}",
            delete(clear_media_subtitle_rejections),
        )
        .route("/subtitles/auto-grab", post(auto_grab_subtitles))
        .route("/subtitles/dedupe-all", post(dedupe_all_subtitles))
        .route("/subtitles/translate", post(translate_subtitle))
        .route("/subtitles/subhd/status", get(subtitle_ext::get_subhd_status))
        .route("/subtitles/subhd/cookies", post(subtitle_ext::save_subhd_cookies))
        .route(
            "/subtitles/cue-guard/status",
            get(subtitle_ext::get_cue_guard_status),
        )
        .route(
            "/subtitles/cue-guard/prepare",
            post(subtitle_ext::prepare_cue_guard),
        )
        .route("/llm/usage", get(get_llm_usage).delete(clear_llm_usage))
        .route("/unmatched", get(list_unmatched))
        .route("/unmatched/ai-suggest-all", post(ai_suggest_all_unmatched))
        .route("/unmatched/{id}/ai-suggest", post(ai_suggest_unmatched))
        .route("/unmatched/{id}/resolve", post(resolve_unmatched))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::require_auth,
        ));

    let api = public_api.merge(protected_api);

    let mut router = Router::new()
        .nest("/api", api)
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state.clone());

    if let Some(dist_dir) = state.config.frontend_dist.as_ref() {
        if dist_dir.exists() {
            let index_file = dist_dir.join("index.html");
            router = router.fallback_service(
                ServeDir::new(dist_dir).not_found_service(ServeFile::new(index_file)),
            );
        }
    }

    // Background startup pass: refresh missing TV subtitle summaries so existing entries show exact missing episodes
    let boot_state = state.clone();
    tokio::spawn(async move {
        refresh_missing_tv_episode_summaries(boot_state).await;
    });

    router
}

async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

#[utoipa::path(get, path = "/api/health", responses((status = 200, body = HealthResponse)))]
async fn health() -> Json<HealthResponse> {
    let caps = crate::config::ffmpeg_runtime_capabilities();
    Json(HealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        arch: std::env::consts::ARCH.to_string(),
        os: std::env::consts::OS.to_string(),
        ffmpeg_bin: caps.ffmpeg_bin.clone(),
        hwaccels: caps.hwaccels.clone(),
        active_hwaccel: caps.active_hwaccel.clone(),
        apple_videotoolbox: caps.apple_videotoolbox,
    })
}

#[derive(Debug, Deserialize)]
struct DashboardStatsQuery {
    #[serde(default = "default_dashboard_scope")]
    scope: String,
    #[serde(default)]
    refresh: bool,
}

fn default_dashboard_scope() -> String {
    "all".to_string()
}

#[derive(Debug, Serialize)]
pub struct DashboardScopeCounts {
    pub all: usize,
    pub movie: usize,
    pub anime_movie: usize,
    pub tv: usize,
    pub anime_tv: usize,
    pub missing_subtitles: usize,
    pub needs_rename: usize,
    pub requests_pending: usize,
    pub downloads_active: usize,
    pub jobs_running: usize,
}

#[derive(Debug, Serialize)]
pub struct DashboardLabelCount {
    pub key: String,
    pub label: String,
    pub count: usize,
    pub bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct DashboardTopMedia {
    pub id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub media_type: String,
    pub is_anime: bool,
    pub size_bytes: u64,
    pub video_files: u32,
    pub subtitle_status: String,
}

#[derive(Debug, Serialize)]
pub struct DashboardTreemapItem {
    pub key: String,
    pub label: String,
    pub sublabel: String,
    pub filter_type: String,
    pub filter_sub: Option<String>,
    pub count: usize,
    pub bytes: u64,
    pub percent: f64,
}

#[derive(Debug, Serialize)]
pub struct DashboardStatsResponse {
    pub scope: String,
    pub sidebar: DashboardScopeCounts,
    pub total_media: usize,
    pub movies_count: usize,
    pub anime_movies_count: usize,
    pub series_count: usize,
    pub anime_series_count: usize,
    pub total_storage_bytes: u64,
    pub total_video_files: u64,
    pub total_subtitle_files: u64,
    pub year_min: Option<i64>,
    pub year_max: Option<i64>,
    pub recent_year_count: usize,
    pub requests_total: usize,
    pub requests_pending: usize,
    pub downloads_active: usize,
    pub jobs_running: usize,
    pub indexers_enabled: usize,
    pub unmatched_count: usize,
    pub integrity_pct: f64,
    pub present_count: usize,
    pub naming_compliant_count: usize,
    pub metadata_complete_count: usize,
    pub subtitle_coverage_pct: f64,
    pub sub_external_count: usize,
    pub sub_embedded_count: usize,
    pub sub_llm_count: usize,
    pub sub_missing_count: usize,
    pub sub_unknown_count: usize,
    pub format_distribution: Vec<DashboardLabelCount>,
    pub year_distribution: Vec<DashboardLabelCount>,
    pub top_largest: Vec<DashboardTopMedia>,
    pub treemap: Vec<DashboardTreemapItem>,
    pub recent_jobs: Vec<ActivityJob>,
    pub recent_requests: Vec<MediaRequest>,
}

fn is_subtitle_ext(ext: &str) -> bool {
    matches!(
        ext,
        "srt" | "ass" | "ssa" | "vtt" | "sup" | "sub" | "idx"
    )
}

fn normalize_video_format_label(ext: &str) -> &'static str {
    match ext {
        "mkv" => "MKV",
        "mp4" | "m4v" => "MP4",
        "ts" | "m2ts" => "TS/M2TS",
        "avi" => "AVI",
        "webm" => "WEBM",
        "iso" => "ISO",
        _ => "其他",
    }
}

fn scan_media_disk_entry(path: &std::path::Path) -> MediaDiskStat {
    let mut stat = MediaDiskStat::default();
    let Ok(meta) = std::fs::metadata(path) else {
        return stat;
    };
    stat.exists = true;

    let mut visit_file = |p: &std::path::Path, len: u64| {
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if is_video_file(p) {
            stat.total_bytes = stat.total_bytes.saturating_add(len);
            stat.video_files += 1;
            let fmt = normalize_video_format_label(&ext);
            *stat.formats.entry(fmt.to_string()).or_insert(0) += 1;
        } else if is_subtitle_ext(&ext) {
            stat.total_bytes = stat.total_bytes.saturating_add(len);
            stat.subtitle_files += 1;
        } else {
            stat.total_bytes = stat.total_bytes.saturating_add(len);
        }
    };

    if meta.is_file() {
        visit_file(path, meta.len());
        // Count sibling subtitle files in same folder for single-movie files
        if let Some(parent) = path.parent() {
            if let Ok(entries) = std::fs::read_dir(parent) {
                let stem_lower = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                for entry in entries.flatten() {
                    let ep = entry.path();
                    if ep == path || !ep.is_file() {
                        continue;
                    }
                    let ext = ep
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_lowercase())
                        .unwrap_or_default();
                    if is_subtitle_ext(&ext) {
                        let name_lower = ep
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| n.to_ascii_lowercase())
                            .unwrap_or_default();
                        if stem_lower.is_empty() || name_lower.starts_with(&stem_lower) {
                            let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                            stat.total_bytes = stat.total_bytes.saturating_add(len);
                            stat.subtitle_files += 1;
                        }
                    }
                }
            }
        }
        return stat;
    }

    // Directory (TV series / anime folder): shallow recursive scan up to depth 2
    let mut stack: Vec<(PathBuf, usize)> = vec![(path.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let ep = entry.path();
            let Ok(em) = entry.metadata() else {
                continue;
            };
            if em.is_file() {
                visit_file(&ep, em.len());
            } else if em.is_dir() && depth < 2 {
                stack.push((ep, depth + 1));
            }
        }
    }
    stat
}

fn matches_dashboard_scope(item: &MediaItem, scope: &str) -> bool {
    match scope {
        "movie" => item.media_type == "movie" && !item.is_anime,
        "anime_movie" => item.media_type == "movie" && item.is_anime,
        "tv" => item.media_type == "tv" && !item.is_anime,
        "anime_tv" => item.media_type == "tv" && item.is_anime,
        "anime" => item.is_anime,
        _ => true,
    }
}

async fn dashboard_stats(
    State(state): State<AppState>,
    Query(query): Query<DashboardStatsQuery>,
) -> AppResult<Json<DashboardStatsResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let all_media = state.db.list_media().await?;
    let requests = state.db.list_requests().await?;
    let downloads = state.db.list_downloads().await?;
    let jobs = state.db.list_jobs(30).await?;
    let indexers = state.db.list_indexers().await?;
    let unmatched = state.db.list_unmatched().await?;

    // Check 120s in-memory TTL disk cache
    let cached_disk = if !query.refresh {
        state
            .disk_stats_cache
            .lock()
            .ok()
            .and_then(|guard| {
                guard.as_ref().and_then(|(ts, map)| {
                    if ts.elapsed().as_secs() < 600 && map.len() == all_media.len() {
                        Some(map.clone())
                    } else {
                        None
                    }
                })
            })
    } else {
        None
    };

    let disk_map: HashMap<i64, MediaDiskStat> = if let Some(hit) = cached_disk {
        hit
    } else {
        let jf_prefix = settings.jellyfin.path_prefix.clone();
        let local_prefix = settings.jellyfin.local_path_prefix.clone();
        let paths: Vec<(i64, Option<String>)> = all_media
            .iter()
            .map(|m| (m.id, m.library_path.clone()))
            .collect();

        let scanned = tokio::task::spawn_blocking(move || {
            let mut map = HashMap::with_capacity(paths.len());
            for (id, raw_path) in paths {
                let stat = if let Some(ref p) = raw_path {
                    let mapped = map_jellyfin_path_to_local(p, &jf_prefix, &local_prefix);
                    scan_media_disk_entry(std::path::Path::new(&mapped))
                } else {
                    MediaDiskStat::default()
                };
                map.insert(id, stat);
            }
            map
        })
        .await
        .map_err(|e| AppError::Internal(format!("dashboard disk scan failed: {e}")))?;

        if let Ok(mut guard) = state.disk_stats_cache.lock() {
            *guard = Some((std::time::Instant::now(), scanned.clone()));
        }
        scanned
    };

    // Global sidebar counts (always across all media)
    let mut sb_movie = 0usize;
    let mut sb_anime_movie = 0usize;
    let mut sb_tv = 0usize;
    let mut sb_anime_tv = 0usize;
    let mut sb_missing_sub = 0usize;
    let mut sb_needs_rename = 0usize;

    for m in &all_media {
        match (m.media_type.as_str(), m.is_anime) {
            ("movie", false) => sb_movie += 1,
            ("movie", true) => sb_anime_movie += 1,
            ("tv", false) => sb_tv += 1,
            ("tv", true) => sb_anime_tv += 1,
            _ => {}
        }
        if m.subtitle_status == "missing" {
            sb_missing_sub += 1;
        }
        if m.library_path
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
            && !m.naming_compliant
        {
            sb_needs_rename += 1;
        }
    }

    let requests_pending = requests
        .iter()
        .filter(|r| matches!(r.status.as_str(), "pending" | "searching" | "no_results"))
        .count();
    let downloads_active = downloads
        .iter()
        .filter(|d| !matches!(d.state.as_str(), "organized" | "failed"))
        .count();
    let jobs_running = jobs.iter().filter(|j| j.status == "running").count();

    let sidebar = DashboardScopeCounts {
        all: all_media.len(),
        movie: sb_movie,
        anime_movie: sb_anime_movie,
        tv: sb_tv,
        anime_tv: sb_anime_tv,
        missing_subtitles: sb_missing_sub,
        needs_rename: sb_needs_rename,
        requests_pending,
        downloads_active,
        jobs_running,
    };

    // Scoped aggregation
    let scope = query.scope.as_str();
    let scoped: Vec<&MediaItem> = all_media
        .iter()
        .filter(|m| matches_dashboard_scope(m, scope))
        .collect();

    let total_media = scoped.len();
    let mut movies_count = 0usize;
    let mut anime_movies_count = 0usize;
    let mut series_count = 0usize;
    let mut anime_series_count = 0usize;
    let mut total_storage_bytes = 0u64;
    let mut total_video_files = 0u64;
    let mut total_subtitle_files = 0u64;
    let mut year_min: Option<i64> = None;
    let mut year_max: Option<i64> = None;

    let mut present_count = 0usize;
    let mut naming_compliant_count = 0usize;
    let mut metadata_complete_count = 0usize;

    let mut sub_external_count = 0usize;
    let mut sub_embedded_count = 0usize;
    let mut sub_llm_count = 0usize;
    let mut sub_missing_count = 0usize;
    let mut sub_unknown_count = 0usize;

    let mut format_counts: HashMap<String, (usize, u64)> = HashMap::new();
    let mut top_candidates: Vec<DashboardTopMedia> = Vec::with_capacity(scoped.len());

    // Year buckets (clean modern histogram)
    let bucket_defs: &[(&str, &str, i64, i64)] = &[
        ("<1990", "<1990", i64::MIN, 1989),
        ("1990s", "90年代", 1990, 1999),
        ("2000s", "00年代", 2000, 2009),
        ("2010-14", "10-14", 2010, 2014),
        ("2015-19", "15-19", 2015, 2019),
        ("2020-22", "20-22", 2020, 2022),
        ("2023", "2023", 2023, 2023),
        ("2024", "2024", 2024, 2024),
        ("2025+", "2025+", 2025, i64::MAX),
    ];
    let mut year_buckets: Vec<(usize, u64)> = vec![(0, 0); bucket_defs.len()];

    // Category × subtitle breakdown for treemap
    let mut treemap_groups: HashMap<String, (String, String, String, Option<String>, usize, u64)> =
        HashMap::new();

    for m in &scoped {
        match (m.media_type.as_str(), m.is_anime) {
            ("movie", false) => movies_count += 1,
            ("movie", true) => anime_movies_count += 1,
            ("tv", false) => series_count += 1,
            ("tv", true) => anime_series_count += 1,
            _ => {}
        }

        let ds = disk_map.get(&m.id).cloned().unwrap_or_default();
        if ds.exists {
            present_count += 1;
        }
        total_storage_bytes = total_storage_bytes.saturating_add(ds.total_bytes);
        total_video_files += ds.video_files as u64;
        total_subtitle_files += ds.subtitle_files as u64;

        for (fmt, cnt) in &ds.formats {
            let entry = format_counts.entry(fmt.clone()).or_insert((0, 0));
            entry.0 += *cnt as usize;
            entry.1 = entry.1.saturating_add(ds.total_bytes);
        }

        if m.naming_compliant {
            naming_compliant_count += 1;
        }
        if m.tmdb_id > 0 && m.year.is_some() && !m.title.trim().is_empty() {
            metadata_complete_count += 1;
        }

        match m.subtitle_status.as_str() {
            "external" => sub_external_count += 1,
            "embedded" | "ignored" => sub_embedded_count += 1,
            "llm" => sub_llm_count += 1,
            "missing" => sub_missing_count += 1,
            _ => sub_unknown_count += 1,
        }

        if let Some(y) = m.year {
            year_min = Some(year_min.map_or(y, |cur| cur.min(y)));
            year_max = Some(year_max.map_or(y, |cur| cur.max(y)));
            for (idx, (_, _, lo, hi)) in bucket_defs.iter().enumerate() {
                if y >= *lo && y <= *hi {
                    year_buckets[idx].0 += 1;
                    year_buckets[idx].1 = year_buckets[idx].1.saturating_add(ds.total_bytes);
                    break;
                }
            }
        }

        if ds.total_bytes > 0 {
            top_candidates.push(DashboardTopMedia {
                id: m.id,
                title: m.title.clone(),
                year: m.year,
                media_type: m.media_type.clone(),
                is_anime: m.is_anime,
                size_bytes: ds.total_bytes,
                video_files: ds.video_files,
                subtitle_status: m.subtitle_status.clone(),
            });
        }

        let (cat_key, cat_label, filter_type) = match (m.media_type.as_str(), m.is_anime) {
            ("movie", false) => ("movie", "电影", "movie"),
            ("movie", true) => ("anime_movie", "动画电影", "anime"),
            ("tv", false) => ("tv", "剧集", "tv"),
            ("tv", true) => ("anime_tv", "日漫", "anime"),
            _ => ("other", "其他", "all"),
        };
        let (sub_key, sub_label, filter_sub) = match m.subtitle_status.as_str() {
            "external" => ("ext", "外挂中字", None),
            "embedded" => ("emb", "内封中字", None),
            "llm" => ("llm", "LLM 双语", None),
            "ignored" => ("ign", "无需字幕", None),
            "missing" => ("miss", "缺中字", Some("missing_sub".to_string())),
            _ => ("unk", "待检测", None),
        };
        let tkey = format!("{cat_key}:{sub_key}");
        let entry = treemap_groups.entry(tkey).or_insert_with(|| {
            (
                cat_label.to_string(),
                sub_label.to_string(),
                filter_type.to_string(),
                filter_sub,
                0,
                0,
            )
        });
        entry.4 += 1;
        entry.5 = entry.5.saturating_add(ds.total_bytes);
    }

    let recent_cutoff = year_max.unwrap_or(2026) - 1;
    let recent_year_count = scoped
        .iter()
        .filter(|m| m.year.is_some_and(|y| y >= recent_cutoff))
        .count();

    let integrity_pct = if total_media == 0 {
        100.0
    } else {
        let p = present_count as f64 / total_media as f64;
        let n = naming_compliant_count as f64 / total_media as f64;
        let md = metadata_complete_count as f64 / total_media as f64;
        ((p * 0.4 + n * 0.35 + md * 0.25) * 1000.0).round() / 10.0
    };

    let sub_ready = sub_external_count + sub_embedded_count + sub_llm_count;
    let subtitle_coverage_pct = if total_media == 0 {
        100.0
    } else {
        ((sub_ready as f64 / total_media as f64) * 1000.0).round() / 10.0
    };

    let mut format_distribution: Vec<DashboardLabelCount> = format_counts
        .into_iter()
        .map(|(k, (count, bytes))| DashboardLabelCount {
            key: k.clone(),
            label: k,
            count,
            bytes,
        })
        .collect();
    format_distribution.sort_by(|a, b| b.count.cmp(&a.count));

    let year_distribution: Vec<DashboardLabelCount> = bucket_defs
        .iter()
        .enumerate()
        .map(|(i, (key, label, _, _))| DashboardLabelCount {
            key: (*key).to_string(),
            label: (*label).to_string(),
            count: year_buckets[i].0,
            bytes: year_buckets[i].1,
        })
        .collect();

    top_candidates.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    top_candidates.truncate(12);

    let mut treemap: Vec<DashboardTreemapItem> = treemap_groups
        .into_iter()
        .map(|(key, (label, sublabel, filter_type, filter_sub, count, bytes))| {
            let percent = if total_media == 0 {
                0.0
            } else {
                ((count as f64 / total_media as f64) * 1000.0).round() / 10.0
            };
            DashboardTreemapItem {
                key,
                label,
                sublabel,
                filter_type,
                filter_sub,
                count,
                bytes,
                percent,
            }
        })
        .collect();
    treemap.sort_by(|a, b| b.count.cmp(&a.count));

    Ok(Json(DashboardStatsResponse {
        scope: query.scope,
        sidebar,
        total_media,
        movies_count,
        anime_movies_count,
        series_count,
        anime_series_count,
        total_storage_bytes,
        total_video_files,
        total_subtitle_files,
        year_min,
        year_max,
        recent_year_count,
        requests_total: requests.len(),
        requests_pending,
        downloads_active,
        jobs_running,
        indexers_enabled: indexers.iter().filter(|i| i.enabled).count(),
        unmatched_count: unmatched.len(),
        integrity_pct,
        present_count,
        naming_compliant_count,
        metadata_complete_count,
        subtitle_coverage_pct,
        sub_external_count,
        sub_embedded_count,
        sub_llm_count,
        sub_missing_count,
        sub_unknown_count,
        format_distribution,
        year_distribution,
        top_largest: top_candidates,
        treemap,
        recent_jobs: jobs.into_iter().take(12).collect(),
        recent_requests: requests.into_iter().take(10).collect(),
    }))
}

#[utoipa::path(get, path = "/api/settings", responses((status = 200, body = AppSettings)))]
async fn get_settings(State(state): State<AppState>) -> AppResult<Json<AppSettings>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    Ok(Json(settings))
}

#[utoipa::path(put, path = "/api/settings", request_body = AppSettings, responses((status = 200, body = AppSettings)))]
async fn save_settings(
    State(state): State<AppState>,
    Json(payload): Json<AppSettings>,
) -> AppResult<Json<AppSettings>> {
    state.db.save_app_settings(&payload).await?;
    // Immediately clear any quarantined/cooling LLM models so updated keys/models take effect at once
    llm_guard::reset_all_cooldowns();
    // Reclaim embedded Cue-Guard ONNX RAM immediately if disabled or switched to external sidecar
    if !payload.subtitles.llm_cue_guard_enabled
        || !payload.subtitles.llm_cue_guard_url.trim().is_empty()
    {
        crate::engine::cue_guard::unload_embedded_session();
    }

    // Recompute suggested_path & naming_compliant immediately so template changes take effect right away
    if let Ok(existing) = state.db.list_media().await {
        for item in existing {
            let local_path = item.library_path.as_deref().map(|p| {
                map_jellyfin_path_to_local(
                    p,
                    &payload.jellyfin.path_prefix,
                    &payload.jellyfin.local_path_prefix,
                )
            });
            let (compliant, suggested) = audit_existing_naming(
                &payload.organizer,
                item.tmdb_id,
                &item.media_type,
                &item.title,
                item.original_title.as_deref(),
                item.year,
                item.is_anime,
                local_path.as_deref(),
            );
            let _ = sqlx::query(
                "UPDATE media_items SET naming_compliant = ?, suggested_path = ? WHERE id = ?",
            )
            .bind(compliant)
            .bind(suggested)
            .bind(item.id)
            .execute(state.db.pool())
            .await;
        }
    }

    Ok(Json(payload))
}

#[utoipa::path(post, path = "/api/settings/test/{service}", request_body(content = Option<AppSettings>), responses((status = 200, body = ConnectionTestResponse)))]
async fn test_connection(
    State(state): State<AppState>,
    Path(service): Path<String>,
    body: Bytes,
) -> AppResult<Json<ConnectionTestResponse>> {
    let settings = if body.iter().any(|b| !b.is_ascii_whitespace()) {
        serde_json::from_slice::<AppSettings>(&body)?
    } else {
        state.db.get_app_settings(&state.config).await?
    };

    let result = match service.as_str() {
        "tmdb" => TmdbClient::new(state.http.clone(), settings.tmdb)
            .test_connection()
            .await,
        "jellyfin" => JellyfinClient::new(state.http.clone(), settings.jellyfin)
            .test_connection()
            .await,
        "transmission" => TransmissionClient::new(state.http.clone(), settings.transmission)
            .test_connection()
            .await,
        "llm" => OpenAiSubtitleTranslator::new(state.http.clone(), settings.subtitles)
            .test_connection()
            .await,
        "telegram" => {
            crate::engine::translation_quality::send_telegram_message(
                &settings.notifications,
                "🔔 Jellint Telegram 通知测试成功！\n后续字幕下载、LLM 双语翻译及 SubHD 验证提醒将推送到此会话。",
            )
            .await
        }
        other => {
            return Err(AppError::BadRequest(format!(
                "unknown service '{other}', expected tmdb | jellyfin | transmission | llm | telegram"
            )));
        }
    };

    match result {
        Ok(message) => Ok(Json(ConnectionTestResponse { ok: true, message })),
        Err(err) => Ok(Json(ConnectionTestResponse {
            ok: false,
            message: err.to_string(),
        })),
    }
}

#[derive(Debug, Deserialize)]
struct DiscoverBrowseQuery {
    #[serde(default = "default_media_type")]
    media_type: String,
    #[serde(default)]
    sort_by: Option<String>,
    #[serde(default)]
    genre: Option<String>,
    #[serde(default)]
    company: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    year_from: Option<i32>,
    #[serde(default)]
    year_to: Option<i32>,
    #[serde(default)]
    min_rating: Option<f64>,
    #[serde(default = "default_page")]
    page: u32,
}

fn map_genre_for_kind(genre: Option<&str>, kind: &str) -> Option<String> {
    let g = genre?.trim();
    if g.is_empty() || g == "all" {
        return None;
    }
    let mapped = match (g, kind) {
        ("action", "movie") => "28",
        ("action", "tv") => "10759",
        ("scifi", "movie") => "878",
        ("scifi", "tv") => "10765",
        ("animation", _) => "16",
        ("drama", _) => "18",
        ("comedy", _) => "35",
        ("mystery", _) => "9648",
        ("crime", _) => "80",
        ("thriller", "movie") => "53",
        ("thriller", "tv") => "9648",
        ("romance", _) => "10749",
        ("documentary", _) => "99",
        ("family", _) => "10751",
        ("fantasy", "movie") => "14",
        ("fantasy", "tv") => "10765",
        (raw, _) => raw,
    };
    Some(mapped.to_string())
}

async fn discover_browse(
    State(state): State<AppState>,
    Query(query): Query<DiscoverBrowseQuery>,
) -> AppResult<Json<Vec<TmdbSummary>>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);

    let has_filters = query
        .genre
        .as_deref()
        .is_some_and(|g| !g.trim().is_empty() && g != "all")
        || query
            .company
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty())
        || query
            .language
            .as_deref()
            .is_some_and(|l| !l.trim().is_empty() && l != "all")
        || query.year_from.is_some()
        || query.year_to.is_some()
        || query.min_rating.is_some_and(|r| r > 0.0)
        || query
            .sort_by
            .as_deref()
            .is_some_and(|s| !s.is_empty() && s != "trending");

    let mut items = if !has_filters {
        client.trending(&query.media_type, query.page).await?
    } else if query.media_type == "movie" || query.media_type == "tv" {
        let filter = TmdbDiscoverFilter {
            sort_by: query.sort_by.clone(),
            genre: map_genre_for_kind(query.genre.as_deref(), &query.media_type),
            company: query
                .company
                .as_deref()
                .filter(|c| !c.trim().is_empty())
                .map(ToString::to_string),
            language: query
                .language
                .as_deref()
                .filter(|l| !l.is_empty() && *l != "all")
                .map(ToString::to_string),
            year_from: query.year_from,
            year_to: query.year_to,
            min_rating: query.min_rating,
            page: query.page,
        };
        client.discover_filtered(&query.media_type, &filter).await?
    } else {
        // media_type == "all" with filters/sort: query movie + tv concurrently and interleave/sort
        let movie_filter = TmdbDiscoverFilter {
            sort_by: query.sort_by.clone(),
            genre: map_genre_for_kind(query.genre.as_deref(), "movie"),
            company: query
                .company
                .as_deref()
                .filter(|c| !c.trim().is_empty())
                .map(ToString::to_string),
            language: query
                .language
                .as_deref()
                .filter(|l| !l.is_empty() && *l != "all")
                .map(ToString::to_string),
            year_from: query.year_from,
            year_to: query.year_to,
            min_rating: query.min_rating,
            page: query.page,
        };
        let tv_filter = TmdbDiscoverFilter {
            sort_by: query.sort_by.clone(),
            genre: map_genre_for_kind(query.genre.as_deref(), "tv"),
            company: movie_filter.company.clone(),
            language: movie_filter.language.clone(),
            year_from: query.year_from,
            year_to: query.year_to,
            min_rating: query.min_rating,
            page: query.page,
        };
        let (movies_res, tv_res) = tokio::join!(
            client.discover_filtered("movie", &movie_filter),
            client.discover_filtered("tv", &tv_filter)
        );
        let movies = movies_res.unwrap_or_default();
        let tv = tv_res.unwrap_or_default();

        let mut merged = Vec::with_capacity(movies.len() + tv.len());
        let max_len = movies.len().max(tv.len());
        for i in 0..max_len {
            if let Some(m) = movies.get(i).cloned() {
                merged.push(m);
            }
            if let Some(t) = tv.get(i).cloned() {
                merged.push(t);
            }
        }

        match query.sort_by.as_deref() {
            Some("vote_average.desc") => merged.sort_by(|a, b| {
                b.vote_average
                    .partial_cmp(&a.vote_average)
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            Some("release_date.desc") => merged.sort_by(|a, b| b.release_date.cmp(&a.release_date)),
            Some("release_date.asc") => merged.sort_by(|a, b| a.release_date.cmp(&b.release_date)),
            _ => {}
        }
        merged.truncate(20);
        merged
    };

    enrich_discover_with_library(&state.db, &mut items).await;
    Ok(Json(items))
}

#[utoipa::path(get, path = "/api/discover/trending", responses((status = 200, body = [TmdbSummary])))]
async fn discover_trending(
    State(state): State<AppState>,
    Query(query): Query<TrendingQuery>,
) -> AppResult<Json<Vec<TmdbSummary>>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);
    let mut items = client.trending(&query.media_type, query.page).await?;
    enrich_discover_with_library(&state.db, &mut items).await;
    Ok(Json(items))
}

#[utoipa::path(get, path = "/api/discover/search", responses((status = 200, body = [TmdbSummary])))]
async fn discover_search(
    State(state): State<AppState>,
    Query(query): Query<DiscoverSearchQuery>,
) -> AppResult<Json<Vec<TmdbSummary>>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);
    let mut items = client.search_multi(&query.q, query.page).await?;
    enrich_discover_with_library(&state.db, &mut items).await;
    Ok(Json(items))
}

async fn enrich_discover_with_library(db: &Database, items: &mut [TmdbSummary]) {
    let Ok(existing) = db.list_media().await else {
        return;
    };
    let map: HashMap<(i64, String), String> = existing
        .into_iter()
        .map(|m| ((m.tmdb_id, m.media_type), m.status))
        .collect();

    for item in items {
        if let Some(status) = map.get(&(item.tmdb_id, item.media_type.clone())) {
            item.in_library = status == "available" || status == "partial";
            item.library_status = Some(status.clone());
        }
    }
}

#[utoipa::path(get, path = "/api/discover/{media_type}/{tmdb_id}", responses((status = 200, body = TmdbDetail)))]
async fn discover_detail(
    State(state): State<AppState>,
    Path((media_type, tmdb_id)): Path<(String, i64)>,
) -> AppResult<Json<TmdbDetail>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);
    let mut detail = client.detail(&media_type, tmdb_id).await?;
    let mut slice = [detail.summary.clone()];
    enrich_discover_with_library(&state.db, &mut slice).await;
    detail.summary = slice[0].clone();
    Ok(Json(detail))
}

async fn discover_people_search(
    State(state): State<AppState>,
    Query(query): Query<DiscoverSearchQuery>,
) -> AppResult<Json<Vec<TmdbPersonSummary>>> {
    if query.q.trim().is_empty() {
        return Ok(Json(Vec::new()));
    }
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);
    let people = client.search_people(query.q.trim()).await?;
    Ok(Json(people))
}

async fn discover_person(
    State(state): State<AppState>,
    Path(person_id): Path<i64>,
) -> AppResult<Json<TmdbPersonFilmography>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);
    let mut filmography = client.person_filmography(person_id).await?;

    let existing = state.db.list_media().await.unwrap_or_default();
    let map: HashMap<(i64, String), String> = existing
        .into_iter()
        .map(|m| ((m.tmdb_id, m.media_type), m.status))
        .collect();

    for work in &mut filmography.works {
        if let Some(status) = map.get(&(work.summary.tmdb_id, work.summary.media_type.clone())) {
            work.summary.in_library = status == "available" || status == "partial";
            work.summary.library_status = Some(status.clone());
        }
    }

    Ok(Json(filmography))
}

#[derive(Debug, Deserialize)]
struct DiscoverRecommendationsQuery {
    #[serde(default)]
    seed: u32,
}

#[derive(Debug, Serialize)]
pub struct RecommendedItem {
    #[serde(flatten)]
    pub summary: TmdbSummary,
    pub reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RecommendationShelf {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub items: Vec<RecommendedItem>,
}

#[derive(Debug, Serialize)]
pub struct DiscoverRecommendationsResponse {
    pub seed: u32,
    pub seed_titles: Vec<String>,
    pub shelves: Vec<RecommendationShelf>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SeriesEntry {
    #[serde(flatten)]
    pub summary: TmdbSummary,
    /// "collection" (official TMDB collection part) | "franchise" (same-IP TV/movie/reboot)
    pub group: String,
    /// Active request status if already queued (e.g. "searching", "downloading", "completed")
    pub request_status: Option<String>,
    /// True if release_date is strictly in the future or unknown (while not yet in library)
    pub is_unreleased: bool,
    /// Local media ID if already tracked in Jellint DB
    pub media_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MediaSeriesResponse {
    pub series_name: String,
    pub tmdb_collection_id: Option<i64>,
    pub overview: Option<String>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub franchise_stem: Option<String>,
    /// Official TMDB movie collection entries
    pub collection_items: Vec<SeriesEntry>,
    /// Cross-format same-IP TV/movie/reboot entries (deduplicated against collection_items)
    pub franchise_items: Vec<SeriesEntry>,
    pub total_count: usize,
    pub in_library_count: usize,
    pub missing_released_count: usize,
}

fn is_release_date_unreleased(release_date: Option<&str>, in_library: bool) -> bool {
    if in_library {
        return false;
    }
    let Some(raw) = release_date.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    if let Ok(parsed) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        let today = chrono::Utc::now().date_naive();
        return parsed > today;
    }
    false
}

async fn build_series_response(
    db: &Database,
    series_name: String,
    tmdb_collection_id: Option<i64>,
    overview: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    franchise_stem: Option<String>,
    raw_collection: Vec<TmdbSummary>,
    raw_franchise: Vec<TmdbSummary>,
) -> MediaSeriesResponse {
    let media_rows = db.list_media().await.unwrap_or_default();
    let request_rows = db.list_requests().await.unwrap_or_default();

    let media_by_key: HashMap<(i64, String), &MediaItem> = media_rows
        .iter()
        .map(|m| ((m.tmdb_id, m.media_type.clone()), m))
        .collect();

    // Most recent active request status per media_id
    let mut req_by_media: HashMap<i64, String> = HashMap::new();
    for r in &request_rows {
        if matches!(
            r.status.as_str(),
            "searching" | "downloading" | "pending" | "completed" | "submitted"
        ) {
            req_by_media
                .entry(r.media_id)
                .or_insert_with(|| r.status.clone());
        }
    }

    let enrich_entry = |mut summary: TmdbSummary, group: &str| -> SeriesEntry {
        let matched = media_by_key.get(&(summary.tmdb_id, summary.media_type.clone()));
        let mut media_id = None;
        let mut request_status = None;
        if let Some(m) = matched {
            summary.in_library = m.status == "available" || m.status == "partial";
            summary.library_status = Some(m.status.clone());
            media_id = Some(m.id);
            if !summary.in_library {
                request_status = req_by_media.get(&m.id).cloned();
            }
        }
        let is_unreleased =
            is_release_date_unreleased(summary.release_date.as_deref(), summary.in_library);
        SeriesEntry {
            summary,
            group: group.to_string(),
            request_status,
            is_unreleased,
            media_id,
        }
    };

    let collection_items: Vec<SeriesEntry> = raw_collection
        .into_iter()
        .map(|s| enrich_entry(s, "collection"))
        .collect();
    let franchise_items: Vec<SeriesEntry> = raw_franchise
        .into_iter()
        .map(|s| enrich_entry(s, "franchise"))
        .collect();

    let all_iter = collection_items.iter().chain(franchise_items.iter());
    let total_count = collection_items.len() + franchise_items.len();
    let in_library_count = all_iter.clone().filter(|e| e.summary.in_library).count();
    let missing_released_count = all_iter
        .filter(|e| !e.summary.in_library && !e.is_unreleased && e.request_status.is_none())
        .count();

    MediaSeriesResponse {
        series_name,
        tmdb_collection_id,
        overview: overview.filter(|s| !s.trim().is_empty()),
        poster_path,
        backdrop_path,
        franchise_stem,
        collection_items,
        franchise_items,
        total_count,
        in_library_count,
        missing_released_count,
    }
}

async fn discover_media_series(
    State(state): State<AppState>,
    Path((media_type, tmdb_id)): Path<(String, i64)>,
) -> AppResult<Json<MediaSeriesResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);
    let detail = client.detail(&media_type, tmdb_id).await?;

    let mut tmdb_collection_id = None;
    let mut series_name = detail.summary.title.clone();
    let mut overview = None;
    let mut poster_path = detail.summary.poster_path.clone();
    let mut backdrop_path = detail.summary.backdrop_path.clone();
    let mut collection_parts: Vec<TmdbSummary> = Vec::new();
    let mut exclude_keys: HashSet<(String, i64)> = HashSet::new();

    if let Some(col_ref) = &detail.belongs_to_collection {
        tmdb_collection_id = Some(col_ref.id);
        series_name = format_collection_display_name(&col_ref.name);
        if let Ok(col) = client.collection(col_ref.id).await {
            series_name = format_collection_display_name(&col.name);
            overview = Some(col.overview);
            if col.poster_path.is_some() {
                poster_path = col.poster_path;
            }
            if col.backdrop_path.is_some() {
                backdrop_path = col.backdrop_path;
            }
            for p in &col.parts {
                exclude_keys.insert((p.media_type.clone(), p.tmdb_id));
            }
            collection_parts = col.parts;
        }
    }

    // Build canonical franchise search query & matching stem keys
    let raw_stem = detail
        .belongs_to_collection
        .as_ref()
        .and_then(|c| extract_franchise_stem(&c.name))
        .or_else(|| extract_franchise_stem(&detail.summary.title));

    let mut stem_keys: Vec<String> = Vec::new();
    if let Some(ref st) = raw_stem {
        if let Some(k) = canonical_franchise_stem_key(st) {
            stem_keys.push(k);
        }
    }
    if let Some(orig) = detail.summary.original_title.as_deref() {
        if let Some(k) = canonical_franchise_stem_key(orig) {
            if !stem_keys.contains(&k) {
                stem_keys.push(k);
            }
        }
    }

    let mut franchise_parts: Vec<TmdbSummary> = Vec::new();
    if let Some(ref query_stem) = raw_stem {
        if let Ok(mut found) = client.search_multi(query_stem, 1).await {
            // Ensure current item is represented when there's no official TMDB collection
            if collection_parts.is_empty()
                && !found
                    .iter()
                    .any(|x| x.media_type == detail.summary.media_type && x.tmdb_id == detail.summary.tmdb_id)
            {
                found.push(detail.summary.clone());
            }
            franchise_parts = filter_franchise_candidates(found, &stem_keys, &exclude_keys);
            franchise_parts.truncate(24);
        }
    }

    // If there is no official collection and franchise search found <= 1 item (only self),
    // treat as standalone title with no series.
    if collection_parts.is_empty() && franchise_parts.len() <= 1 {
        franchise_parts.clear();
    } else if collection_parts.is_empty() {
        if let Some(ref st) = raw_stem {
            series_name = format_collection_display_name(st);
        }
    }

    let resp = build_series_response(
        &state.db,
        series_name,
        tmdb_collection_id,
        overview,
        poster_path,
        backdrop_path,
        raw_stem,
        collection_parts,
        franchise_parts,
    )
    .await;
    Ok(Json(resp))
}

async fn discover_collection(
    State(state): State<AppState>,
    Path(collection_id): Path<i64>,
) -> AppResult<Json<MediaSeriesResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);
    let col = client.collection(collection_id).await?;

    let mut exclude_keys: HashSet<(String, i64)> = HashSet::new();
    for p in &col.parts {
        exclude_keys.insert((p.media_type.clone(), p.tmdb_id));
    }

    let raw_stem = extract_franchise_stem(&col.name);
    let mut franchise_parts = Vec::new();
    if let Some(ref st) = raw_stem {
        if let Some(sk) = canonical_franchise_stem_key(st) {
            if let Ok(found) = client.search_multi(st, 1).await {
                franchise_parts = filter_franchise_candidates(found, &[sk], &exclude_keys);
                franchise_parts.truncate(24);
            }
        }
    }

    let resp = build_series_response(
        &state.db,
        format_collection_display_name(&col.name),
        Some(col.id),
        Some(col.overview),
        col.poster_path,
        col.backdrop_path,
        raw_stem,
        col.parts,
        franchise_parts,
    )
    .await;
    Ok(Json(resp))
}

async fn discover_item_recommendations(
    State(state): State<AppState>,
    Path((media_type, tmdb_id)): Path<(String, i64)>,
) -> AppResult<Json<Vec<TmdbSummary>>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);
    let mut items = client.recommendations(&media_type, tmdb_id, 1).await?;
    items.truncate(10);
    enrich_discover_with_library(&state.db, &mut items).await;
    Ok(Json(items))
}

async fn discover_recommendations(
    State(state): State<AppState>,
    Query(query): Query<DiscoverRecommendationsQuery>,
) -> AppResult<Json<DiscoverRecommendationsResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    // Ensure TMDB key is configured early with a clean error message
    if settings.tmdb.api_key.trim().is_empty() {
        return Err(AppError::BadRequest(
            "TMDB API key is not configured".to_string(),
        ));
    }
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);

    let all_media = state.db.list_media().await.unwrap_or_default();
    let library_map: HashMap<(i64, String), String> = all_media
        .iter()
        .map(|m| ((m.tmdb_id, m.media_type.clone()), m.status.clone()))
        .collect();

    // Pick up to 5 diverse seeds across user's library categories, rotated by `query.seed`
    let mut buckets: [Vec<&MediaItem>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for m in &all_media {
        if m.tmdb_id <= 0 {
            continue;
        }
        let idx = match (m.media_type.as_str(), m.is_anime) {
            ("movie", false) => 0,
            ("movie", true) => 1,
            ("tv", true) => 2,
            ("tv", false) => 3,
            _ => continue,
        };
        buckets[idx].push(m);
    }

    let mut chosen_seeds: Vec<(i64, String, String)> = Vec::new();
    let mut chosen_keys: HashSet<(i64, String)> = HashSet::new();
    let seed_offset = query.seed as usize;

    // Take 1 from each non-empty bucket first, then fill up to 5
    for round in 0..2 {
        for bucket in &buckets {
            if chosen_seeds.len() >= 5 || bucket.is_empty() {
                continue;
            }
            let stride = 7usize;
            let idx = (seed_offset * stride + round * 3) % bucket.len();
            let m = bucket[idx];
            let key = (m.tmdb_id, m.media_type.clone());
            if chosen_keys.insert(key) {
                chosen_seeds.push((m.tmdb_id, m.media_type.clone(), m.title.clone()));
            }
        }
    }

    let seed_titles: Vec<String> = chosen_seeds.iter().map(|(_, _, t)| t.clone()).collect();
    let shelf_page = (query.seed % 5) + 1;

    // Fan out all TMDB calls concurrently
    enum RecTaskResult {
        Seed {
            seed_title: String,
            items: Vec<TmdbSummary>,
        },
        AnimeTv(Vec<TmdbSummary>),
        AnimeMovie(Vec<TmdbSummary>),
        TopMovies(Vec<TmdbSummary>),
        TopTv(Vec<TmdbSummary>),
    }

    let mut join_set = tokio::task::JoinSet::new();
    for (tmdb_id, media_type, title) in chosen_seeds {
        let c = client.clone();
        join_set.spawn(async move {
            let items = c.recommendations(&media_type, tmdb_id, 1).await.unwrap_or_default();
            RecTaskResult::Seed {
                seed_title: title,
                items,
            }
        });
    }
    {
        let c = client.clone();
        join_set.spawn(async move {
            RecTaskResult::AnimeTv(c.discover_anime("tv", shelf_page).await.unwrap_or_default())
        });
    }
    {
        let c = client.clone();
        join_set.spawn(async move {
            RecTaskResult::AnimeMovie(
                c.discover_anime("movie", shelf_page).await.unwrap_or_default(),
            )
        });
    }
    {
        let c = client.clone();
        join_set.spawn(async move {
            RecTaskResult::TopMovies(c.top_rated("movie", shelf_page).await.unwrap_or_default())
        });
    }
    {
        let c = client.clone();
        join_set.spawn(async move {
            RecTaskResult::TopTv(c.top_rated("tv", shelf_page).await.unwrap_or_default())
        });
    }

    let mut personalized_map: HashMap<(i64, String), (TmdbSummary, Vec<String>)> = HashMap::new();
    let mut anime_tv = Vec::new();
    let mut anime_movie = Vec::new();
    let mut top_movies = Vec::new();
    let mut top_tv = Vec::new();

    while let Some(res) = join_set.join_next().await {
        let Ok(item) = res else { continue };
        match item {
            RecTaskResult::Seed { seed_title, items } => {
                for s in items.into_iter().take(12) {
                    if s.vote_average < 5.8 {
                        continue;
                    }
                    let key = (s.tmdb_id, s.media_type.clone());
                    let entry = personalized_map
                        .entry(key)
                        .or_insert_with(|| (s, Vec::new()));
                    if !entry.1.contains(&seed_title) {
                        entry.1.push(seed_title.clone());
                    }
                }
            }
            RecTaskResult::AnimeTv(v) => anime_tv = v,
            RecTaskResult::AnimeMovie(v) => anime_movie = v,
            RecTaskResult::TopMovies(v) => top_movies = v,
            RecTaskResult::TopTv(v) => top_tv = v,
        }
    }

    let mark_library = |mut s: TmdbSummary| -> TmdbSummary {
        if let Some(status) = library_map.get(&(s.tmdb_id, s.media_type.clone())) {
            s.in_library = status == "available" || status == "partial";
            s.library_status = Some(status.clone());
        }
        s
    };

    // Rank personalized picks: prefer multi-seed matches, then high TMDB vote_average
    let mut for_you_scored: Vec<(f64, RecommendedItem)> = personalized_map
        .into_values()
        .map(|(summary, reasons)| {
            let s = mark_library(summary);
            let reason = if reasons.len() >= 2 {
                format!("关联《{}》等 {} 部藏品", reasons[0], reasons.len())
            } else {
                format!("因为你收藏了《{}》", reasons[0])
            };
            let score = (reasons.len() as f64) * 3.0 + s.vote_average;
            (
                score,
                RecommendedItem {
                    summary: s,
                    reason: Some(reason),
                },
            )
        })
        .collect();
    for_you_scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let for_you_items: Vec<RecommendedItem> = for_you_scored
        .into_iter()
        .take(20)
        .map(|(_, item)| item)
        .collect();

    // Interleave anime TV and anime movies cleanly
    let mut anime_combined: Vec<RecommendedItem> = Vec::new();
    let mut anime_seen: HashSet<(i64, String)> = HashSet::new();
    let max_anime_len = anime_tv.len().max(anime_movie.len());
    for i in 0..max_anime_len {
        if let Some(tv) = anime_tv.get(i).cloned() {
            let key = (tv.tmdb_id, tv.media_type.clone());
            if anime_seen.insert(key) {
                anime_combined.push(RecommendedItem {
                    summary: mark_library(tv),
                    reason: Some("高分日漫番剧".to_string()),
                });
            }
        }
        if let Some(mv) = anime_movie.get(i).cloned() {
            let key = (mv.tmdb_id, mv.media_type.clone());
            if anime_seen.insert(key) {
                anime_combined.push(RecommendedItem {
                    summary: mark_library(mv),
                    reason: Some("高分动画电影".to_string()),
                });
            }
        }
        if anime_combined.len() >= 15 {
            break;
        }
    }

    let top_movie_items: Vec<RecommendedItem> = top_movies
        .into_iter()
        .take(15)
        .map(|s| RecommendedItem {
            summary: mark_library(s),
            reason: None,
        })
        .collect();

    let top_tv_items: Vec<RecommendedItem> = top_tv
        .into_iter()
        .take(15)
        .map(|s| RecommendedItem {
            summary: mark_library(s),
            reason: None,
        })
        .collect();

    let mut shelves = Vec::new();
    if !for_you_items.is_empty() {
        let preview_seeds = seed_titles
            .iter()
            .take(3)
            .map(|t| format!("《{t}》"))
            .collect::<Vec<_>>()
            .join("、");
        shelves.push(RecommendationShelf {
            id: "for_you".to_string(),
            title: "猜你喜欢 · 基于你的片库".to_string(),
            subtitle: format!("结合你库中的 {preview_seeds} 等作品智能关联匹配"),
            items: for_you_items,
        });
    }
    if !anime_combined.is_empty() {
        shelves.push(RecommendationShelf {
            id: "top_anime".to_string(),
            title: "高分日漫与动画电影".to_string(),
            subtitle: "按 TMDB 口碑精选的高分日本番剧与剧场版".to_string(),
            items: anime_combined,
        });
    }
    if !top_movie_items.is_empty() {
        shelves.push(RecommendationShelf {
            id: "top_movies".to_string(),
            title: "高分口碑电影榜".to_string(),
            subtitle: "影史高评分必看佳片，支持一键发起请求".to_string(),
            items: top_movie_items,
        });
    }
    if !top_tv_items.is_empty() {
        shelves.push(RecommendationShelf {
            id: "top_tv".to_string(),
            title: "高分口碑剧集榜".to_string(),
            subtitle: "高评价口碑剧集精选".to_string(),
            items: top_tv_items,
        });
    }

    Ok(Json(DiscoverRecommendationsResponse {
        seed: query.seed,
        seed_titles,
        shelves,
    }))
}

#[utoipa::path(get, path = "/api/indexers", responses((status = 200, body = [Indexer])))]
async fn list_indexers(State(state): State<AppState>) -> AppResult<Json<Vec<Indexer>>> {
    Ok(Json(state.db.list_indexers().await?))
}

#[utoipa::path(post, path = "/api/indexers", request_body = CreateIndexerInput, responses((status = 200, body = Indexer)))]
async fn create_indexer(
    State(state): State<AppState>,
    Json(input): Json<CreateIndexerInput>,
) -> AppResult<Json<Indexer>> {
    if input.kind != "torznab" && input.kind != "rss" {
        return Err(AppError::BadRequest(
            "indexer kind must be 'torznab' or 'rss'".to_string(),
        ));
    }
    let created = state.db.create_indexer(&input).await?;
    Ok(Json(created))
}

#[utoipa::path(delete, path = "/api/indexers/{id}", responses((status = 200)))]
async fn delete_indexer(State(state): State<AppState>, Path(id): Path<i64>) -> AppResult<Json<bool>> {
    Ok(Json(state.db.delete_indexer(id).await?))
}

#[utoipa::path(get, path = "/api/search/releases", responses((status = 200, body = [ReleaseCandidate])))]
async fn search_releases(
    State(state): State<AppState>,
    Query(query): Query<ReleaseSearchQuery>,
) -> AppResult<Json<Vec<ReleaseCandidate>>> {
    let indexers: Vec<_> = state
        .db
        .list_indexers()
        .await?
        .into_iter()
        .filter(|i| i.enabled)
        .collect();

    let profiles = state.db.list_profiles().await?;
    let mut rules = query
        .profile_id
        .and_then(|pid| profiles.iter().find(|p| p.id == pid))
        .or_else(|| profiles.first())
        .and_then(|p| serde_json::from_str::<ProfileRules>(&p.rules_json).ok())
        .unwrap_or_default();
    if let Ok(app_settings) = state.db.get_app_settings(&state.config).await {
        apply_quality_settings_to_rules(&mut rules, &app_settings.quality, false);
    }

    let mut all = Vec::new();
    for indexer in &indexers {
        let fetched = match indexer.kind.as_str() {
            "torznab" => search_torznab(&state.http, indexer, &query.q).await,
            "rss" => fetch_rss(&state.http, indexer, Some(&query.q)).await,
            _ => continue,
        };

        match fetched {
            Ok(mut items) => {
                for item in &mut items {
                    item.score = score_candidate(item, &rules);
                }
                all.extend(items);
            }
            Err(err) => {
                tracing::warn!(indexer = %indexer.name, error = %err, "indexer search failed");
            }
        }
    }

    all.sort_by(|a, b| compare_candidates_by_quality_and_score(a, b, &rules));
    Ok(Json(all))
}

#[utoipa::path(get, path = "/api/profiles", responses((status = 200, body = [Profile])))]
async fn list_profiles(State(state): State<AppState>) -> AppResult<Json<Vec<Profile>>> {
    Ok(Json(state.db.list_profiles().await?))
}

#[utoipa::path(get, path = "/api/media", responses((status = 200, body = [MediaItem])))]
async fn list_media(State(state): State<AppState>) -> AppResult<Json<Vec<MediaItem>>> {
    Ok(Json(state.db.list_media().await?))
}

#[derive(Debug, Deserialize)]
struct DeleteMediaQuery {
    #[serde(default)]
    delete_files: bool,
}

#[derive(Debug, Deserialize)]
struct BatchDeleteMediaInput {
    ids: Vec<i64>,
    #[serde(default)]
    delete_files: bool,
}

#[derive(Debug, Serialize)]
struct DeleteMediaResponse {
    ok: bool,
    deleted_records: usize,
    deleted_files: usize,
    message: String,
}

fn is_path_safely_inside_roots(target: &std::path::Path, settings: &AppSettings) -> bool {
    let Ok(canon_target) = std::fs::canonicalize(target) else {
        return false;
    };
    let raw_roots = [
        settings.organizer.movies_dir.as_str(),
        settings.organizer.series_dir.as_str(),
        settings.organizer.anime_dir.as_str(),
        settings.jellyfin.local_path_prefix.as_str(),
    ];
    for r in raw_roots {
        let trimmed = r.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(canon_root) = std::fs::canonicalize(trimmed) {
            if canon_target != canon_root && canon_target.starts_with(&canon_root) {
                return true;
            }
        }
    }
    false
}

fn safe_delete_media_local_path(
    raw_path: &str,
    settings: &AppSettings,
) -> Result<bool, String> {
    let mapped = map_jellyfin_path_to_local(
        raw_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    );
    let path = PathBuf::from(&mapped);
    if !path.exists() {
        return Ok(false);
    }
    if !is_path_safely_inside_roots(&path, settings) {
        return Err(format!(
            "安全保护拦截：路径 `{mapped}` 不在已配置的媒体库根目录下，已跳过磁盘删除"
        ));
    }
    if path.is_dir() {
        std::fs::remove_dir_all(&path)
            .map_err(|e| format!("删除目录 `{mapped}` 失败：{e}"))?;
        if let Some(parent) = path.parent() {
            if is_path_safely_inside_roots(parent, settings) {
                cleanup_empty_dirs(parent);
            }
        }
    } else {
        let parent = path.parent().map(PathBuf::from);
        std::fs::remove_file(&path)
            .map_err(|e| format!("删除文件 `{mapped}` 失败：{e}"))?;
        if let Some(p) = parent {
            if is_path_safely_inside_roots(&p, settings) {
                // Remove empty movie folder if this was the last file in it
                let is_empty = std::fs::read_dir(&p)
                    .map(|mut rd| rd.next().is_none())
                    .unwrap_or(false);
                if is_empty {
                    let _ = std::fs::remove_dir(&p);
                }
            }
        }
    }
    Ok(true)
}

async fn delete_media_item(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<DeleteMediaQuery>,
) -> AppResult<Json<DeleteMediaResponse>> {
    let media = state
        .db
        .get_media(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("未找到媒体记录 #{id}")))?;
    let settings = state.db.get_app_settings(&state.config).await?;

    let mut deleted_files = 0usize;
    let mut disk_note = String::new();
    if query.delete_files {
        if let Some(raw_path) = media.library_path.clone().filter(|p| !p.trim().is_empty()) {
            let settings_clone = settings.clone();
            let res = tokio::task::spawn_blocking(move || {
                safe_delete_media_local_path(&raw_path, &settings_clone)
            })
            .await
            .map_err(|e| AppError::Internal(format!("delete task panicked: {e}")))?;

            match res {
                Ok(true) => {
                    deleted_files = 1;
                    disk_note = "并已清理磁盘上的本地文件/目录".to_string();
                }
                Ok(false) => {
                    disk_note = "（磁盘上原本不存在该路径）".to_string();
                }
                Err(msg) => return Err(AppError::BadRequest(msg)),
            }
        }
    }

    let removed = state.db.delete_media(id).await?;
    if let Ok(mut guard) = state.disk_stats_cache.lock() {
        *guard = None;
    }

    Ok(Json(DeleteMediaResponse {
        ok: removed,
        deleted_records: if removed { 1 } else { 0 },
        deleted_files,
        message: if disk_note.is_empty() {
            format!("已从媒体库移除《{}》", media.title)
        } else {
            format!("已从媒体库移除《{}》，{disk_note}", media.title)
        },
    }))
}

async fn batch_delete_media_items(
    State(state): State<AppState>,
    Json(input): Json<BatchDeleteMediaInput>,
) -> AppResult<Json<DeleteMediaResponse>> {
    if input.ids.is_empty() {
        return Err(AppError::BadRequest("请至少选择一条媒体记录".into()));
    }
    let settings = state.db.get_app_settings(&state.config).await?;
    let mut deleted_records = 0usize;
    let mut deleted_files = 0usize;

    for id in input.ids {
        let Some(media) = state.db.get_media(id).await? else {
            continue;
        };
        if input.delete_files {
            if let Some(raw_path) = media.library_path.clone().filter(|p| !p.trim().is_empty()) {
                let settings_clone = settings.clone();
                if let Ok(Ok(true)) = tokio::task::spawn_blocking(move || {
                    safe_delete_media_local_path(&raw_path, &settings_clone)
                })
                .await
                {
                    deleted_files += 1;
                }
            }
        }
        if state.db.delete_media(id).await? {
            deleted_records += 1;
        }
    }

    if let Ok(mut guard) = state.disk_stats_cache.lock() {
        *guard = None;
    }

    Ok(Json(DeleteMediaResponse {
        ok: true,
        deleted_records,
        deleted_files,
        message: if input.delete_files {
            format!("已批量移除 {deleted_records} 条记录，并清理 {deleted_files} 个磁盘路径。")
        } else {
            format!("已批量移除 {deleted_records} 条媒体库记录（未修改磁盘文件）。")
        },
    }))
}

/// Proxies poster or backdrop image for an existing media item without leaking Jellyfin API tokens.
/// Priority: 1) Local Jellyfin Primary/Backdrop image  2) TMDB CDN path  3) Local folder.jpg/poster.jpg.
async fn get_media_image(
    State(state): State<AppState>,
    Path((id, kind)): Path<(i64, String)>,
) -> Response {
    let is_backdrop = matches!(kind.as_str(), "backdrop" | "fanart");
    let Ok(Some(media)) = state.db.get_media(id).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(settings) = state.db.get_app_settings(&state.config).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };

    let build_img_resp = |ct: String, bytes: Bytes| -> Response {
        let mut resp = bytes.into_response();
        let headers = resp.headers_mut();
        if let Ok(v) = HeaderValue::from_str(&ct) {
            headers.insert(header::CONTENT_TYPE, v);
        }
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=86400"),
        );
        resp
    };

    // 1. Try local Jellyfin image proxy (instant LAN speed, zero API key exposure)
    if let Some(jf_id) = media.jellyfin_item_id.as_deref().filter(|s| !s.trim().is_empty()) {
        let base = settings.jellyfin.url.trim().trim_end_matches('/');
        if !base.is_empty() && !settings.jellyfin.api_key.trim().is_empty() {
            let url = if is_backdrop {
                format!("{base}/Items/{jf_id}/Images/Backdrop/0?maxWidth=1280&quality=85")
            } else {
                format!("{base}/Items/{jf_id}/Images/Primary?maxWidth=420&quality=88")
            };
            if let Ok(resp) = state
                .http
                .get(&url)
                .header("X-Emby-Token", settings.jellyfin.api_key.trim())
                .timeout(std::time::Duration::from_secs(6))
                .send()
                .await
            {
                if resp.status().is_success() {
                    let ct = resp
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("image/jpeg")
                        .to_string();
                    if let Ok(bytes) = resp.bytes().await {
                        if !bytes.is_empty() {
                            return build_img_resp(ct, bytes);
                        }
                    }
                }
            }
        }
    }

    // 2. Fallback to TMDB image CDN when poster_path / backdrop_path is recorded
    let tmdb_rel = if is_backdrop {
        media.backdrop_path.as_deref()
    } else {
        media.poster_path.as_deref()
    };
    if let Some(rel) = tmdb_rel.filter(|s| !s.trim().is_empty()) {
        let size = if is_backdrop { "w780" } else { "w342" };
        let url = format!("https://image.tmdb.org/t/p/{size}{rel}");
        if let Ok(resp) = state
            .http
            .get(&url)
            .timeout(std::time::Duration::from_secs(8))
            .send()
            .await
        {
            if resp.status().is_success() {
                let ct = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("image/jpeg")
                    .to_string();
                if let Ok(bytes) = resp.bytes().await {
                    if !bytes.is_empty() {
                        return build_img_resp(ct, bytes);
                    }
                }
            }
        }
    }

    // 3. Fallback to local artwork files inside library_path (poster.jpg / folder.jpg / fanart.jpg)
    if let Some(raw_path) = media.library_path.as_deref().filter(|s| !s.trim().is_empty()) {
        let local = PathBuf::from(map_jellyfin_path_to_local(
            raw_path,
            &settings.jellyfin.path_prefix,
            &settings.jellyfin.local_path_prefix,
        ));
        let dir = if local.is_file() {
            local.parent().map(PathBuf::from)
        } else if local.is_dir() {
            Some(local)
        } else {
            None
        };
        if let Some(dir) = dir {
            let names: &[&str] = if is_backdrop {
                &["fanart.jpg", "backdrop.jpg", "fanart.png", "backdrop.png"]
            } else {
                &["poster.jpg", "folder.jpg", "poster.png", "folder.png", "cover.jpg"]
            };
            let found = tokio::task::spawn_blocking(move || {
                for n in names {
                    let p = dir.join(n);
                    if p.is_file() {
                        if let Ok(b) = std::fs::read(&p) {
                            if !b.is_empty() {
                                let ct = if n.ends_with(".png") {
                                    "image/png"
                                } else {
                                    "image/jpeg"
                                };
                                return Some((ct.to_string(), Bytes::from(b)));
                            }
                        }
                    }
                }
                None
            })
            .await
            .ok()
            .flatten();
            if let Some((ct, bytes)) = found {
                return build_img_resp(ct, bytes);
            }
        }
    }

    // 4. Self-healing fallback: when Jellyfin & local disk have no artwork yet and poster_path
    //    is still NULL (typical for newly added/split titles), resolve poster/backdrop from TMDB
    //    once, cache the paths in SQLite, and persist `poster.jpg` / `fanart.jpg` to the NAS folder
    //    so both Jellint and Jellyfin immediately get crisp local cover art.
    if media.tmdb_id > 0 && !settings.tmdb.api_key.trim().is_empty() {
        let missing_db_path = if is_backdrop {
            media.backdrop_path.as_deref().is_none_or(|s| s.trim().is_empty())
        } else {
            media.poster_path.as_deref().is_none_or(|s| s.trim().is_empty())
        };
        if missing_db_path {
            let tmdb = TmdbClient::new(state.http.clone(), settings.tmdb.clone());
            if let Ok(detail) = tmdb.detail(&media.media_type, media.tmdb_id).await {
                let p_path = detail
                    .summary
                    .poster_path
                    .filter(|s| !s.trim().is_empty());
                let b_path = detail
                    .summary
                    .backdrop_path
                    .filter(|s| !s.trim().is_empty());

                if p_path.is_some() || b_path.is_some() {
                    let _ = sqlx::query(
                        "UPDATE media_items \
                         SET poster_path = COALESCE(NULLIF(poster_path, ''), ?), \
                             backdrop_path = COALESCE(NULLIF(backdrop_path, ''), ?), \
                             updated_at = datetime('now') \
                         WHERE id = ?",
                    )
                    .bind(&p_path)
                    .bind(&b_path)
                    .bind(media.id)
                    .execute(state.db.pool())
                    .await;
                }

                let chosen_rel = if is_backdrop { b_path } else { p_path };
                if let Some(rel) = chosen_rel {
                    let size = if is_backdrop { "w1280" } else { "w500" };
                    let url = format!("https://image.tmdb.org/t/p/{size}{rel}");
                    if let Ok(resp) = state
                        .http
                        .get(&url)
                        .timeout(std::time::Duration::from_secs(10))
                        .send()
                        .await
                    {
                        if resp.status().is_success() {
                            let ct = resp
                                .headers()
                                .get(reqwest::header::CONTENT_TYPE)
                                .and_then(|v| v.to_str().ok())
                                .unwrap_or("image/jpeg")
                                .to_string();
                            if let Ok(bytes) = resp.bytes().await {
                                if !bytes.is_empty() {
                                    // Persist local poster.jpg / fanart.jpg into NAS directory so Jellyfin picks it up too
                                    if let Some(raw_path) = media
                                        .library_path
                                        .as_deref()
                                        .filter(|s| !s.trim().is_empty())
                                    {
                                        let local = PathBuf::from(map_jellyfin_path_to_local(
                                            raw_path,
                                            &settings.jellyfin.path_prefix,
                                            &settings.jellyfin.local_path_prefix,
                                        ));
                                        let target_dir = if local.is_file() {
                                            local.parent().map(PathBuf::from)
                                        } else if local.is_dir() {
                                            Some(local)
                                        } else {
                                            None
                                        };
                                        if let Some(dir) = target_dir {
                                            let dest_name = if is_backdrop {
                                                "fanart.jpg"
                                            } else {
                                                "poster.jpg"
                                            };
                                            let dest = dir.join(dest_name);
                                            let bytes_c = bytes.clone();
                                            let _ = tokio::task::spawn_blocking(move || {
                                                if !dest.exists() {
                                                    let _ = std::fs::write(&dest, &bytes_c);
                                                }
                                            })
                                            .await;
                                        }
                                    }
                                    return build_img_resp(ct, bytes);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    StatusCode::NOT_FOUND.into_response()
}

#[utoipa::path(get, path = "/api/media/{id}/files", responses((status = 200, body = MediaFilesResponse)))]
async fn get_media_files(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<MediaFilesResponse>> {
    let media = state
        .db
        .get_media(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{id} not found")))?;
    let settings = state.db.get_app_settings(&state.config).await?;

    let raw_path = media.library_path.clone().unwrap_or_default();
    let local_str = map_jellyfin_path_to_local(
        &raw_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    );
    let local_path = PathBuf::from(&local_str);
    let exists = !local_str.trim().is_empty() && local_path.exists();

    let inspect_dir = if local_path.is_file() {
        local_path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| local_path.clone())
    } else {
        local_path.clone()
    };

    let primary_clone = local_path.clone();
    let inspect_dir_clone = inspect_dir.clone();
    let media_type_clone = media.media_type.clone();

    let (
        files,
        embedded_subtitles,
        duplicate_groups,
        reclaimable_bytes,
        duplicate_subtitle_count,
        duplicate_subtitle_bytes,
        duplicate_subtitle_samples,
    ) = tokio::task::spawn_blocking(move || {
        let entries = collect_disk_entries(&inspect_dir_clone, &primary_clone);
        let dup_groups =
            detect_duplicate_video_groups(&media_type_clone, &inspect_dir_clone, &entries);
        let reclaimable: u64 = dup_groups.iter().map(|g| g.reclaimable_bytes).sum();

        let (_, dup_subs) = scan_duplicate_subtitles_in_dir(&inspect_dir_clone);
        let dup_sub_count = dup_subs.len();
        let dup_sub_bytes: u64 = dup_subs.iter().map(|(_, sz)| *sz).sum();
        let dup_sub_samples: Vec<String> = dup_subs
            .iter()
            .take(10)
            .map(|(p, _)| {
                p.strip_prefix(&inspect_dir_clone)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();

        let probe_target = if primary_clone.is_file() {
            Some(primary_clone)
        } else {
            None
        };
        let embedded = probe_target
            .as_deref()
            .map(probe_embedded_subtitle_streams)
            .unwrap_or_default();

        (
            entries,
            embedded,
            dup_groups,
            reclaimable,
            dup_sub_count,
            dup_sub_bytes,
            dup_sub_samples,
        )
    })
    .await
    .map_err(|e| AppError::Internal(format!("file inspection task failed: {e}")))?;

    Ok(Json(MediaFilesResponse {
        media_id: media.id,
        title: media.title,
        media_type: media.media_type,
        local_path: local_str,
        inspect_dir: inspect_dir.to_string_lossy().into_owned(),
        exists,
        suggested_path: media.suggested_path,
        files,
        embedded_subtitles,
        duplicate_groups,
        reclaimable_bytes,
        duplicate_subtitle_count,
        duplicate_subtitle_bytes,
        duplicate_subtitle_samples,
    }))
}

#[utoipa::path(post, path = "/api/media/{id}/review", responses((status = 200, body = LlmReviewVerdict)))]
async fn review_media_files(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<LlmReviewVerdict>> {
    let media = state
        .db
        .get_media(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{id} not found")))?;
    let settings = state.db.get_app_settings(&state.config).await?;
    let Json(files_info) = get_media_files(State(state.clone()), Path(id)).await?;

    let job_id = state
        .db
        .start_job("organize", &format!("LLM 目录体检审核：{}", media.title))
        .await
        .ok();

    let compact: Vec<(String, u64, String, bool)> = files_info
        .files
        .iter()
        .map(|f| (f.relative_path.clone(), f.size_bytes, f.kind.clone(), f.is_primary))
        .collect();

    let reviewer = LlmReviewer::new(state.http.clone(), settings.subtitles)
        .with_db(state.db.clone());
    match reviewer
        .review_media_files(&media, &files_info.inspect_dir, &compact)
        .await
    {
        Ok(mut verdict) => {
            // Hard safety filter: NEVER allow LLM to suggest deleting any video file,
            // traversing paths, or wiping the last clean unnumbered subtitle file.
            let primary_rels: HashSet<&str> = files_info
                .files
                .iter()
                .filter(|f| f.is_primary || f.kind == "video")
                .map(|f| f.relative_path.as_str())
                .collect();
            let valid_rels: HashSet<&str> = files_info
                .files
                .iter()
                .map(|f| f.relative_path.as_str())
                .collect();
            let keep_subtitle: Option<&str> = files_info
                .files
                .iter()
                .filter(|f| f.kind == "subtitle")
                .find(|f| {
                    let l = f.relative_path.to_lowercase();
                    l.ends_with(".chi.ass")
                        || l.ends_with(".zh-hans.ass")
                        || l.ends_with(".zh.ass")
                })
                .or_else(|| {
                    files_info.files.iter().find(|f| {
                        let l = f.relative_path.to_lowercase();
                        f.kind == "subtitle"
                            && (l.ends_with(".chi.srt")
                                || l.ends_with(".zh-hans.srt")
                                || l.ends_with(".zh.srt"))
                    })
                })
                .map(|f| f.relative_path.as_str());

            verdict.cleanup_paths.retain(|p| {
                !p.contains("..")
                    && valid_rels.contains(p.as_str())
                    && !primary_rels.contains(p.as_str())
                    && keep_subtitle.map(|k| k != p.as_str()).unwrap_or(true)
            });

            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .finish_job(
                        jid,
                        "completed",
                        Some(&format!(
                            "[{}] {}（建议清理 {} 个冗余文件）",
                            verdict.verdict,
                            verdict.summary,
                            verdict.cleanup_paths.len()
                        )),
                        None,
                    )
                    .await;
            }
            Ok(Json(verdict))
        }
        Err(err) => {
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .finish_job(jid, "failed", None, Some(&err.to_string()))
                    .await;
            }
            Err(err)
        }
    }
}

#[utoipa::path(post, path = "/api/media/{id}/cleanup", request_body = CleanupFilesInput, responses((status = 200, body = CleanupFilesResponse)))]
async fn cleanup_media_files(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<CleanupFilesInput>,
) -> AppResult<Json<CleanupFilesResponse>> {
    if input.relative_paths.is_empty() {
        return Err(AppError::BadRequest("未指定需要清理的文件".into()));
    }

    let media = state
        .db
        .get_media(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{id} not found")))?;
    let settings = state.db.get_app_settings(&state.config).await?;
    let raw_path = media
        .library_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("该媒体无本地路径".into()))?;
    let local_path = PathBuf::from(map_jellyfin_path_to_local(
        raw_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));
    let inspect_dir = if local_path.is_file() {
        local_path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| local_path.clone())
    } else {
        local_path.clone()
    };
    let canonical_root = std::fs::canonicalize(&inspect_dir)?;

    let job_id = state
        .db
        .start_job(
            "organize",
            &format!(
                "{}：{} ({} 个)",
                if input.allow_duplicate_videos {
                    "清理重复视频版本"
                } else {
                    "清理冗余文件"
                },
                media.title,
                input.relative_paths.len()
            ),
        )
        .await
        .ok();

    let inspect_dir_bg = inspect_dir.clone();
    let local_path_bg = local_path.clone();
    let media_type_bg = media.media_type.clone();
    let allow_dup_videos = input.allow_duplicate_videos;
    let rel_paths = input.relative_paths.clone();
    let migrate_map = input.migrate_subs_to.clone();
    let remove_sibling_subs = input.remove_sibling_subs;

    let (deleted, skipped, migrated_subs, deleted_any_video) =
        tokio::task::spawn_blocking(move || {
            // If deleting duplicate videos, verify on disk that every video being deleted belongs
            // to a duplicate group AND at least one copy in that group is NOT being deleted!
            let mut safe_dup_videos: HashSet<String> = HashSet::new();
            if allow_dup_videos {
                let entries = collect_disk_entries(&inspect_dir_bg, &local_path_bg);
                let groups =
                    detect_duplicate_video_groups(&media_type_bg, &inspect_dir_bg, &entries);
                let req_set: HashSet<String> = rel_paths
                    .iter()
                    .map(|p| p.replace('\\', "/"))
                    .collect();
                for g in groups {
                    let surviving = g
                        .candidates
                        .iter()
                        .filter(|c| !req_set.contains(&c.relative_path.replace('\\', "/")))
                        .count();
                    if surviving >= 1 {
                        for c in g.candidates {
                            let norm = c.relative_path.replace('\\', "/");
                            if req_set.contains(&norm) {
                                safe_dup_videos.insert(norm);
                            }
                        }
                    }
                }
            }

            let mut deleted = 0usize;
            let mut skipped = 0usize;
            let mut migrated_subs = 0usize;
            let mut deleted_any_video = false;

            for rel in &rel_paths {
                let norm_rel = rel.replace('\\', "/");
                if norm_rel.contains("..") || norm_rel.starts_with('/') {
                    skipped += 1;
                    continue;
                }
                let candidate = inspect_dir_bg.join(&norm_rel);
                let Ok(canon) = std::fs::canonicalize(&candidate) else {
                    skipped += 1;
                    continue;
                };
                if !canon.starts_with(&canonical_root) || !canon.is_file() {
                    skipped += 1;
                    continue;
                }

                let is_vid = is_video_file(&canon);
                if is_vid && !(allow_dup_videos && safe_dup_videos.contains(&norm_rel)) {
                    skipped += 1;
                    continue;
                }

                // Optionally migrate Chinese sidecar subtitles from deleted duplicate video to kept video
                if is_vid {
                    if let Some(kept_rel) = migrate_map.get(&norm_rel) {
                        let kept_norm = kept_rel.replace('\\', "/");
                        if !kept_norm.contains("..") && !kept_norm.starts_with('/') {
                            if let Ok(kept_canon) =
                                std::fs::canonicalize(inspect_dir_bg.join(&kept_norm))
                            {
                                if kept_canon.starts_with(&canonical_root)
                                    && kept_canon.is_file()
                                    && is_video_file(&kept_canon)
                                {
                                    migrated_subs +=
                                        migrate_video_chinese_subtitles(&canon, &kept_canon);
                                }
                            }
                        }
                    }
                }

                if std::fs::remove_file(&canon).is_ok() {
                    deleted += 1;
                    if is_vid {
                        deleted_any_video = true;
                        if remove_sibling_subs {
                            let _ = remove_video_sidecars(&canon);
                        }
                    }
                } else {
                    skipped += 1;
                }
            }

            if deleted_any_video {
                cleanup_empty_dirs(&inspect_dir_bg);
            }

            (deleted, skipped, migrated_subs, deleted_any_video)
        })
        .await
        .map_err(|e| AppError::Internal(format!("cleanup task failed: {e}")))?;

    if deleted_any_video && media.media_type == "tv" && local_path.is_dir() {
        recompute_series_subtitle_status(&state.db, media.id, &local_path, None).await;
    }

    if deleted > 0 && settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
        let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
        let _ = jf.refresh_library().await;
    }

    let mig_note = if migrated_subs > 0 {
        format!("，已自动迁移 {migrated_subs} 个中文字幕至保留版本")
    } else {
        String::new()
    };
    let message = format!(
        "已安全清理 {deleted} 个文件（跳过 {skipped} 个）{mig_note}，并通知 Jellyfin 刷新"
    );
    if let Some(jid) = job_id {
        let _ = state
            .db
            .finish_job(jid, "completed", Some(&message), None)
            .await;
    }

    Ok(Json(CleanupFilesResponse {
        deleted,
        skipped,
        message,
    }))
}

#[utoipa::path(post, path = "/api/media/{id}/subtitle-ignore", request_body = SetSubtitleIgnoreInput, responses((status = 200, body = SubtitleIgnoreResponse)))]
async fn set_media_subtitle_ignore(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<SetSubtitleIgnoreInput>,
) -> AppResult<Json<SubtitleIgnoreResponse>> {
    let media = state
        .db
        .get_media(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{id} not found")))?;

    if input.ignored {
        let summary = input
            .reason
            .filter(|r| !r.trim().is_empty())
            .unwrap_or_else(|| "已标记无需外挂字幕（国语/硬字幕）".to_string());
        sqlx::query(
            "UPDATE media_items SET subtitle_status = 'ignored', subtitle_summary = ?, updated_at = datetime('now') WHERE id = ?",
        )
        .bind(&summary)
        .bind(id)
        .execute(state.db.pool())
        .await?;
        Ok(Json(SubtitleIgnoreResponse {
            updated: 1,
            ignored: true,
            message: format!("已将《{}》标记为无需外挂字幕（同步 Jellyfin 时将自动保留此设置）", media.title),
        }))
    } else {
        sqlx::query(
            "UPDATE media_items SET subtitle_status = 'missing', subtitle_summary = '已恢复字幕检测，请重新同步 Jellyfin 或抓取字幕', updated_at = datetime('now') WHERE id = ?",
        )
        .bind(id)
        .execute(state.db.pool())
        .await?;
        Ok(Json(SubtitleIgnoreResponse {
            updated: 1,
            ignored: false,
            message: format!("已恢复《{}》的缺字检测", media.title),
        }))
    }
}

#[utoipa::path(post, path = "/api/media/batch-subtitle-ignore", request_body = BatchSubtitleIgnoreInput, responses((status = 200, body = SubtitleIgnoreResponse)))]
async fn batch_set_media_subtitle_ignore(
    State(state): State<AppState>,
    Json(input): Json<BatchSubtitleIgnoreInput>,
) -> AppResult<Json<SubtitleIgnoreResponse>> {
    if input.ids.is_empty() {
        return Err(AppError::BadRequest("未选择任何媒体项".into()));
    }
    let summary = if input.ignored {
        input
            .reason
            .filter(|r| !r.trim().is_empty())
            .unwrap_or_else(|| "已标记无需外挂字幕（国语/硬字幕）".to_string())
    } else {
        "已恢复字幕检测，请重新同步 Jellyfin 或抓取字幕".to_string()
    };
    let status = if input.ignored { "ignored" } else { "missing" };
    let mut updated = 0usize;
    for id in &input.ids {
        let res = sqlx::query(
            "UPDATE media_items SET subtitle_status = ?, subtitle_summary = ?, updated_at = datetime('now') WHERE id = ?",
        )
        .bind(status)
        .bind(&summary)
        .bind(*id)
        .execute(state.db.pool())
        .await?;
        updated += res.rows_affected() as usize;
    }
    let message = if input.ignored {
        format!("已批量将 {updated} 部作品标记为「无需外挂字幕」（后续同步自动保留）")
    } else {
        format!("已恢复 {updated} 部作品的缺字检测")
    };
    Ok(Json(SubtitleIgnoreResponse {
        updated,
        ignored: input.ignored,
        message,
    }))
}

fn score_subtitle_keeper(path: &std::path::Path) -> (i32, isize) {
    static RE_NUMBERED_SUB: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let lower = fname.to_lowercase();
    let re_num = RE_NUMBERED_SUB
        .get_or_init(|| regex::Regex::new(r"\.\d+\.(?:ass|ssa|srt|vtt)$").unwrap());

    let mut score = 0i32;
    if re_num.is_match(&lower) {
        score -= 100;
    } else {
        score += 40;
    }
    if lower.contains(".llm.") {
        score += 50;
    } else if lower.contains(".zh-hans.") || lower.contains(".zh-hant.") {
        score += 40;
    } else if lower.contains(".zh.") || lower.contains(".chi.") || lower.contains(".zho.") {
        score += 30;
    } else if lower.contains(".chs.") || lower.contains(".cht.") || lower.contains(".sc.") || lower.contains(".tc.") {
        score += 20;
    }
    // Prefer shorter, cleaner filename as tie-breaker
    (score, -(fname.len() as isize))
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Scans `dir` recursively for 100% byte-for-byte identical subtitle files inside the same directory
/// (such as legacy Bazarr `.chi.0.ass` .. `.chi.200.ass` spam copies).
/// Returns `(kept_group_count, Vec<(duplicate_path_to_delete, size_bytes)>)`.
fn scan_duplicate_subtitles_in_dir(dir: &std::path::Path) -> (usize, Vec<(PathBuf, u64)>) {
    if !dir.is_dir() {
        return (0, vec![]);
    }
    let mut by_dir_size: HashMap<(PathBuf, u64), Vec<PathBuf>> = HashMap::new();
    let mut stack = vec![dir.to_path_buf()];

    while let Some(cur) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&cur) else {
            continue;
        };
        for item in rd.flatten() {
            let p = item.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() {
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase())
                    .unwrap_or_default();
                if !matches!(ext.as_str(), "ass" | "ssa" | "srt" | "vtt") {
                    continue;
                }
                let size = item.metadata().map(|m| m.len()).unwrap_or(0);
                if size == 0 {
                    continue;
                }
                by_dir_size
                    .entry((cur.clone(), size))
                    .or_default()
                    .push(p);
            }
        }
    }

    let mut kept_groups = 0usize;
    let mut duplicates: Vec<(PathBuf, u64)> = Vec::new();

    for ((_, size), paths) in by_dir_size {
        if paths.len() < 2 {
            continue;
        }
        // Bucket by fast 64-bit hash, then verify exact byte equality against each subgroup's representative
        let mut by_hash: HashMap<u64, Vec<(PathBuf, Vec<u8>)>> = HashMap::new();
        for p in paths {
            let Ok(bytes) = std::fs::read(&p) else {
                continue;
            };
            let h = fnv1a_64(&bytes);
            by_hash.entry(h).or_default().push((p, bytes));
        }

        for (_, bucket) in by_hash {
            if bucket.len() < 2 {
                continue;
            }
            // Partition into exact byte-identical equivalence classes (zero hash-collision risk)
            let mut classes: Vec<(Vec<u8>, Vec<PathBuf>)> = Vec::new();
            for (p, bytes) in bucket {
                if let Some((_, members)) = classes.iter_mut().find(|(rep, _)| *rep == bytes) {
                    members.push(p);
                } else {
                    classes.push((bytes, vec![p]));
                }
            }
            for (_, mut members) in classes {
                if members.len() < 2 {
                    continue;
                }
                members.sort_by(|a, b| score_subtitle_keeper(b).cmp(&score_subtitle_keeper(a)));
                kept_groups += 1;
                // Keep members[0], mark members[1..] as safe exact duplicates
                for dup in members.into_iter().skip(1) {
                    duplicates.push((dup, size));
                }
            }
        }
    }

    duplicates.sort_by(|a, b| a.0.cmp(&b.0));
    (kept_groups, duplicates)
}

#[utoipa::path(post, path = "/api/media/{id}/subtitles/dedupe", request_body = DedupeSubtitlesInput, responses((status = 200, body = DedupeSubtitlesResponse)))]
async fn dedupe_media_subtitles(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<DedupeSubtitlesInput>,
) -> AppResult<Json<DedupeSubtitlesResponse>> {
    let media = state
        .db
        .get_media(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{id} not found")))?;
    let settings = state.db.get_app_settings(&state.config).await?;
    let raw_path = media
        .library_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("该媒体没有已记录的本地路径".into()))?;
    let local_path = PathBuf::from(map_jellyfin_path_to_local(
        raw_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));
    let inspect_dir = if local_path.is_file() {
        local_path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| local_path.clone())
    } else {
        local_path.clone()
    };
    if !inspect_dir.is_dir() {
        return Err(AppError::BadRequest("本机目录不存在".into()));
    }

    let dry_run = input.dry_run;
    let dir_clone = inspect_dir.clone();
    let (kept_files, dup_count, deleted_files, reclaimed_bytes) =
        tokio::task::spawn_blocking(move || {
            let (kept, dups) = scan_duplicate_subtitles_in_dir(&dir_clone);
            let total_dups = dups.len();
            let mut deleted = 0usize;
            let mut bytes = 0u64;
            if dry_run {
                bytes = dups.iter().map(|(_, s)| *s).sum();
            } else {
                for (p, s) in dups {
                    if std::fs::remove_file(&p).is_ok() {
                        deleted += 1;
                        bytes += s;
                    }
                }
            }
            (kept, total_dups, deleted, bytes)
        })
        .await
        .map_err(|e| AppError::Internal(format!("subtitle dedupe task failed: {e}")))?;

    if !dry_run && deleted_files > 0 && settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
        let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
        let _ = jf.refresh_library().await;
    }

    let message = if dry_run {
        format!(
            "预检完成：《{}》共有 {dup_count} 个字节完全相同的重复字幕副本（保留 {kept_files} 份主字幕）",
            media.title
        )
    } else {
        format!(
            "已安全去重《{}》的 {deleted_files} 个重复字幕副本（每组均保留 1 份主字幕，共 {kept_files} 组）",
            media.title
        )
    };

    Ok(Json(DedupeSubtitlesResponse {
        dry_run,
        affected_media: usize::from(dup_count > 0),
        duplicate_files: dup_count,
        deleted_files,
        reclaimed_bytes,
        message,
        details: if dup_count > 0 {
            vec![DedupeMediaSummary {
                media_id: media.id,
                title: media.title,
                duplicate_files: dup_count,
                reclaimable_bytes: reclaimed_bytes,
                kept_files,
            }]
        } else {
            vec![]
        },
    }))
}

#[utoipa::path(post, path = "/api/subtitles/dedupe-all", request_body = DedupeSubtitlesInput, responses((status = 200, body = DedupeSubtitlesResponse)))]
async fn dedupe_all_subtitles(
    State(state): State<AppState>,
    Json(input): Json<DedupeSubtitlesInput>,
) -> AppResult<Json<DedupeSubtitlesResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let all_media = state.db.list_media().await?;
    let dry_run = input.dry_run;

    let job_id = if !dry_run {
        state
            .db
            .start_job("organize", "全库清理重复字幕副本（字节去重）")
            .await
            .ok()
    } else {
        None
    };

    let targets: Vec<(i64, String, PathBuf)> = all_media
        .into_iter()
        .filter_map(|m| {
            let raw = m.library_path.as_deref()?.trim();
            if raw.is_empty() {
                return None;
            }
            let local = PathBuf::from(map_jellyfin_path_to_local(
                raw,
                &settings.jellyfin.path_prefix,
                &settings.jellyfin.local_path_prefix,
            ));
            let dir = if local.is_file() {
                local.parent().map(PathBuf::from)?
            } else {
                local
            };
            dir.is_dir().then_some((m.id, m.title, dir))
        })
        .collect();

    let (details, total_dups, total_deleted, total_bytes) =
        tokio::task::spawn_blocking(move || {
            let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
            let mut details = Vec::new();
            let mut total_dups = 0usize;
            let mut total_deleted = 0usize;
            let mut total_bytes = 0u64;

            for (mid, title, dir) in targets {
                let canon = std::fs::canonicalize(&dir).unwrap_or(dir.clone());
                if !visited_dirs.insert(canon) {
                    continue;
                }
                let (kept, dups) = scan_duplicate_subtitles_in_dir(&dir);
                if dups.is_empty() {
                    continue;
                }
                let dup_cnt = dups.len();
                let mut media_bytes = 0u64;
                if dry_run {
                    media_bytes = dups.iter().map(|(_, s)| *s).sum();
                } else {
                    for (p, s) in dups {
                        if std::fs::remove_file(&p).is_ok() {
                            total_deleted += 1;
                            media_bytes += s;
                        }
                    }
                }
                total_dups += dup_cnt;
                total_bytes += media_bytes;
                details.push(DedupeMediaSummary {
                    media_id: mid,
                    title,
                    duplicate_files: dup_cnt,
                    reclaimable_bytes: media_bytes,
                    kept_files: kept,
                });
            }
            details.sort_by(|a, b| b.duplicate_files.cmp(&a.duplicate_files));
            (details, total_dups, total_deleted, total_bytes)
        })
        .await
        .map_err(|e| AppError::Internal(format!("batch subtitle dedupe failed: {e}")))?;

    let affected_media = details.len();
    let message = if dry_run {
        format!(
            "全库扫描完成：在 {affected_media} 部作品中发现 {total_dups} 个字节完全相同的重复字幕副本，清理后可释放约 {:.1} MB",
            (total_bytes as f64) / (1024.0 * 1024.0)
        )
    } else {
        if total_deleted > 0
            && settings.jellyfin.auto_refresh
            && !settings.jellyfin.url.trim().is_empty()
        {
            let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
            let _ = jf.refresh_library().await;
        }
        format!(
            "全库字幕去重完成：已从 {affected_media} 部作品安全清理 {total_deleted} 个重复字幕副本，释放 {:.1} MB（每组均保留最优主字幕）",
            (total_bytes as f64) / (1024.0 * 1024.0)
        )
    };

    if let Some(jid) = job_id {
        let _ = state
            .db
            .finish_job(jid, "completed", Some(&message), None)
            .await;
    }

    Ok(Json(DedupeSubtitlesResponse {
        dry_run,
        affected_media,
        duplicate_files: total_dups,
        deleted_files: total_deleted,
        reclaimed_bytes: total_bytes,
        message,
        details,
    }))
}

fn collect_disk_entries(inspect_dir: &std::path::Path, primary: &std::path::Path) -> Vec<DiskFileEntry> {
    let mut videos = Vec::new();
    let mut non_videos = Vec::new();
    if !inspect_dir.is_dir() {
        return videos;
    }
    let mut stack = vec![inspect_dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&cur) else {
            continue;
        };
        for item in rd.flatten() {
            let p = item.path();
            if p.is_dir() {
                if !primary.is_file() {
                    stack.push(p);
                }
            } else if p.is_file() {
                let rel = p
                    .strip_prefix(inspect_dir)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                let size_bytes = item.metadata().map(|m| m.len()).unwrap_or(0);
                let lower = rel.to_lowercase();
                if is_video_file(&p) {
                    videos.push(DiskFileEntry {
                        relative_path: rel,
                        size_bytes,
                        kind: "video".to_string(),
                        is_primary: p == primary,
                    });
                } else if non_videos.len() < 600 {
                    let kind = if [".ass", ".srt", ".ssa", ".vtt", ".sub", ".idx"]
                        .iter()
                        .any(|ext| lower.ends_with(ext))
                    {
                        "subtitle"
                    } else {
                        "other"
                    };
                    non_videos.push(DiskFileEntry {
                        relative_path: rel,
                        size_bytes,
                        kind: kind.to_string(),
                        is_primary: p == primary,
                    });
                }
            }
        }
    }
    videos.extend(non_videos);
    videos.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    videos
}

fn is_quality_or_season_folder(folder: &str) -> bool {
    let low = folder.trim().to_lowercase();
    if low.is_empty() {
        return true;
    }
    if low.starts_with("season") || (low.starts_with('s') && low[1..].chars().all(|c| c.is_ascii_digit())) {
        return true;
    }
    [
        "bdrip", "dvdrip", "hdtv", "web-dl", "webrip", "remux", "1080", "720", "480", "2160",
        "4k", "raw", "x264", "x265", "hevc", "wmv", "mp4", "mkv", "gdhard", "flac",
    ]
    .iter()
    .any(|kw| low.contains(kw))
}

fn is_alternate_episode_variant(name: &str) -> bool {
    let low = name.to_lowercase();
    low.contains('β')
        || low.contains("beta")
        || low.contains("ova")
        || low.contains("oad")
        || low.contains("director")
        || low.contains("recap")
}

fn infer_resolution_hint(rel_path: &str, size_bytes: u64) -> (String, i32) {
    let low = rel_path.to_lowercase();
    if low.contains("2160p") || low.contains("3840x2160") || low.contains("4k") || low.contains("uhd") {
        return ("4K / 2160p".to_string(), 400);
    }
    if low.contains("1080p") || low.contains("1920x1080") || low.contains("1440x1080") {
        return ("1080p".to_string(), 300);
    }
    if low.contains("720p") || low.contains("1280x720") || low.contains("1008x720") {
        return ("720p".to_string(), 160);
    }
    if low.contains("480p") || low.contains("640x480") || low.contains("dvdrip") || low.contains("dvd") {
        return ("480p / DVD".to_string(), 60);
    }
    if size_bytes >= 3_500_000_000 {
        ("高清大码率".to_string(), 260)
    } else if size_bytes >= 700_000_000 {
        ("标清/1080p".to_string(), 200)
    } else {
        ("轻量版".to_string(), 100)
    }
}

fn score_video_candidate(
    rel_path: &str,
    size_bytes: u64,
    has_chinese_sub: bool,
) -> (i32, String) {
    let low = rel_path.to_lowercase();
    let (res_hint, mut score) = infer_resolution_hint(rel_path, size_bytes);

    if low.contains("remux") {
        score += 90;
    } else if low.contains("bdrip") || low.contains("bluray") || low.contains("[bd ") || low.contains("(bd ") {
        score += 70;
    } else if low.contains("web-dl") {
        score += 40;
    }

    if low.contains("hevc") || low.contains("x265") || low.contains("flac") {
        score += 25;
    }
    if low.ends_with(".mkv") {
        score += 25;
    } else if low.ends_with(".mp4") {
        score += 10;
    } else if low.ends_with(".wmv") || low.ends_with(".avi") || low.ends_with(".rmvb") {
        score -= 50;
    }

    if low.contains("-muxed") {
        score += 5;
    }
    if has_chinese_sub {
        score += 55;
    }
    // Gentle bitrate/size tie-breaker (up to +120)
    score += (((size_bytes as f64) / 1_000_000_000.0) * 40.0).min(120.0) as i32;
    (score, res_hint)
}

fn entry_has_chinese_sub_in_list(video_rel: &str, sub_rels_lower: &[String]) -> bool {
    let norm = video_rel.replace('\\', "/");
    let stem = match norm.rsplit_once('.') {
        Some((s, _)) => s.to_lowercase(),
        None => return false,
    };
    let prefix = format!("{stem}.");
    sub_rels_lower.iter().any(|s| {
        if !s.starts_with(&prefix) {
            return false;
        }
        let tail = &s[stem.len()..];
        tail.contains(".llm.")
            || tail.contains(".zh")
            || tail.contains(".chi")
            || tail.contains(".chs")
            || tail.contains(".cht")
            || tail.contains(".sc.")
            || tail.contains(".tc.")
            || tail.contains(".cn.")
            || tail.contains("简")
            || tail.contains("繁")
            || tail.contains("中")
    })
}

fn detect_duplicate_video_groups(
    media_type: &str,
    inspect_dir: &std::path::Path,
    files: &[DiskFileEntry],
) -> Vec<DuplicateVideoGroup> {
    let sub_rels_lower: Vec<String> = files
        .iter()
        .filter(|f| f.kind == "subtitle")
        .map(|f| f.relative_path.replace('\\', "/").to_lowercase())
        .collect();

    let videos: Vec<&DiskFileEntry> = files
        .iter()
        .filter(|f| f.kind == "video")
        .filter(|f| !is_sample_or_extra(&inspect_dir.join(&f.relative_path)))
        .collect();

    let mut buckets: HashMap<(String, String), Vec<&DiskFileEntry>> = HashMap::new();

    if media_type == "movie" {
        let main_vids: Vec<&DiskFileEntry> = videos
            .into_iter()
            .filter(|v| v.size_bytes >= 150 * 1024 * 1024)
            .collect();
        if main_vids.len() >= 2 {
            buckets.insert(("movie".to_string(), "正片多版本".to_string()), main_vids);
        }
    } else {
        for v in videos {
            let norm = v.relative_path.replace('\\', "/");
            if is_alternate_episode_variant(&norm) {
                continue;
            }
            let (parsed_s, parsed_e) = parse_episode_key_from_filename(&norm);
            let Some(ep) = parsed_e else {
                continue;
            };
            let full_path = inspect_dir.join(&norm);
            let season = parsed_s
                .or_else(|| infer_season_from_path(&full_path).map(|s| s as i32))
                .unwrap_or(1);

            // Prevent cross-arc false positives (e.g. Monogatari `4.猫物语` vs `5.倾物语`)
            // while still catching quality-tag subfolders (e.g. `BDRip.1440x1080` vs `DVDRip.640x480`)
            let scope = match norm.split_once('/') {
                Some((top_dir, _)) if !is_quality_or_season_folder(top_dir) => {
                    top_dir.to_lowercase()
                }
                _ => String::new(),
            };
            let key = if scope.is_empty() {
                format!("S{season:02}E{ep:02}")
            } else {
                format!("{scope}:S{season:02}E{ep:02}")
            };
            let label = if scope.is_empty() {
                format!("S{season:02}E{ep:02}")
            } else {
                format!("{scope} · S{season:02}E{ep:02}")
            };
            buckets.entry((key, label)).or_default().push(v);
        }
    }

    let mut groups = Vec::new();
    for ((key, label), items) in buckets {
        if items.len() < 2 {
            continue;
        }
        let mut scored: Vec<(i32, DuplicateVideoCandidate)> = items
            .into_iter()
            .map(|v| {
                let has_zh = entry_has_chinese_sub_in_list(&v.relative_path, &sub_rels_lower);
                let (score, res_hint) = score_video_candidate(&v.relative_path, v.size_bytes, has_zh);
                (
                    score,
                    DuplicateVideoCandidate {
                        relative_path: v.relative_path.clone(),
                        size_bytes: v.size_bytes,
                        resolution_hint: res_hint,
                        has_chinese_sub: has_zh,
                        recommended_keep: false,
                        reason: String::new(),
                    },
                )
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.size_bytes.cmp(&a.1.size_bytes))
        });

        let mut reclaimable_bytes = 0u64;
        let mut candidates = Vec::with_capacity(scored.len());
        for (idx, (_, mut cand)) in scored.into_iter().enumerate() {
            if idx == 0 {
                cand.recommended_keep = true;
                cand.reason = if cand.has_chinese_sub {
                    "推荐保留（高画质 + 有中字）".to_string()
                } else {
                    "推荐保留（最高画质/码率）".to_string()
                };
            } else {
                cand.recommended_keep = false;
                cand.reason = if cand.has_chinese_sub {
                    "重复低码率版本（可先迁移中字再删）".to_string()
                } else {
                    "重复冗余版本".to_string()
                };
                reclaimable_bytes += cand.size_bytes;
            }
            candidates.push(cand);
        }

        groups.push(DuplicateVideoGroup {
            key,
            label,
            candidates,
            reclaimable_bytes,
        });
    }

    groups.sort_by(|a, b| a.key.cmp(&b.key));
    groups
}

fn migrate_video_chinese_subtitles(
    deleted_video: &std::path::Path,
    kept_video: &std::path::Path,
) -> usize {
    let Some(old_parent) = deleted_video.parent() else {
        return 0;
    };
    let Some(old_stem) = deleted_video.file_stem().and_then(|s| s.to_str()) else {
        return 0;
    };
    let Some(kept_parent) = kept_video.parent() else {
        return 0;
    };
    let Some(kept_stem) = kept_video.file_stem().and_then(|s| s.to_str()) else {
        return 0;
    };
    let old_stem_low = old_stem.to_lowercase();
    let Ok(rd) = std::fs::read_dir(old_parent) else {
        return 0;
    };

    let mut migrated = 0usize;
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "ass" | "ssa" | "srt" | "vtt") {
            continue;
        }
        let fname = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        let fname_low = fname.to_lowercase();
        if !fname_low.starts_with(&old_stem_low) {
            continue;
        }
        let tail = &fname[old_stem.len()..];
        let tail_low = tail.to_lowercase();
        if !tail_low.starts_with('.') {
            continue;
        }
        let is_zh = tail_low.contains(".llm.")
            || tail_low.contains(".zh")
            || tail_low.contains(".chi")
            || tail_low.contains(".chs")
            || tail_low.contains(".cht")
            || tail_low.contains(".sc.")
            || tail_low.contains(".tc.")
            || tail_low.contains(".cn.")
            || tail_low.contains("简")
            || tail_low.contains("繁")
            || tail_low.contains("中");
        if !is_zh {
            continue;
        }
        let dest = kept_parent.join(format!("{kept_stem}{tail}"));
        if dest.exists() {
            continue;
        }
        if std::fs::rename(&p, &dest).is_ok() || std::fs::copy(&p, &dest).is_ok() {
            migrated += 1;
        }
    }
    migrated
}

fn remove_video_sidecars(deleted_video: &std::path::Path) -> usize {
    let Some(parent) = deleted_video.parent() else {
        return 0;
    };
    let Some(stem) = deleted_video.file_stem().and_then(|s| s.to_str()) else {
        return 0;
    };
    let stem_low = stem.to_lowercase();
    let Ok(rd) = std::fs::read_dir(parent) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() || p == deleted_video {
            continue;
        }
        let fname = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        if !fname.starts_with(&stem_low) {
            continue;
        }
        let tail = &fname[stem_low.len()..];
        if tail.starts_with('.') || tail.starts_with("-thumb.") {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            if matches!(ext.as_str(), "ass" | "ssa" | "srt" | "vtt" | "nfo" | "jpg" | "png") {
                if std::fs::remove_file(&p).is_ok() {
                    removed += 1;
                }
            }
        }
    }
    removed
}

fn probe_embedded_subtitle_streams(video_path: &std::path::Path) -> Vec<EmbeddedSubtitleStream> {
    let Ok(output) = std::process::Command::new(crate::config::ffprobe_bin())
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_streams",
            "-select_streams",
            "s",
        ])
        .arg(video_path)
        .output()
    else {
        return vec![];
    };
    if !output.status.success() {
        return vec![];
    }
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
        return vec![];
    };
    val.get("streams")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let index = s.get("index").and_then(serde_json::Value::as_u64)? as usize;
                    let codec = s
                        .get("codec_name")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("unknown")
                        .to_string();
                    let tags = s.get("tags");
                    let language = tags
                        .and_then(|t| t.get("language"))
                        .and_then(serde_json::Value::as_str)
                        .map(ToString::to_string);
                    let title = tags
                        .and_then(|t| t.get("title"))
                        .and_then(serde_json::Value::as_str)
                        .map(ToString::to_string);
                    Some(EmbeddedSubtitleStream {
                        index,
                        codec,
                        language,
                        title,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[utoipa::path(get, path = "/api/media/{id}/seasons", responses((status = 200, body = [Season])))]
async fn list_seasons(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<Vec<Season>>> {
    Ok(Json(state.db.list_seasons(id).await?))
}

#[utoipa::path(put, path = "/api/media/{id}/seasons", request_body = UpdateSeasonConfigInput, responses((status = 200, body = Season)))]
async fn upsert_season(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<UpdateSeasonConfigInput>,
) -> AppResult<Json<Season>> {
    let season = state
        .db
        .upsert_season(
            id,
            input.season_number,
            input.episode_offset,
            input.rss_url.as_deref(),
            input.fansub_filter.as_deref(),
        )
        .await?;
    Ok(Json(season))
}

#[utoipa::path(get, path = "/api/requests", responses((status = 200, body = [MediaRequest])))]
async fn list_requests(State(state): State<AppState>) -> AppResult<Json<Vec<MediaRequest>>> {
    Ok(Json(state.db.list_requests().await?))
}

#[utoipa::path(post, path = "/api/requests", request_body = CreateMediaRequestInput, responses((status = 200, body = MediaRequest)))]
async fn create_request(
    State(state): State<AppState>,
    Json(input): Json<CreateMediaRequestInput>,
) -> AppResult<Json<MediaRequest>> {
    let media = state
        .db
        .upsert_media(
            input.tmdb_id,
            &input.media_type,
            &input.title,
            input.original_title.as_deref(),
            input.year,
            input.overview.as_deref(),
            input.poster_path.as_deref(),
            input.backdrop_path.as_deref(),
            input.is_anime,
        )
        .await?;

    let req = state
        .db
        .create_request(
            media.id,
            &input.requested_by,
            &input.scope,
            Some("正在向已配置的索引源自动搜种..."),
        )
        .await?;

    let state_bg = state.clone();
    let req_id = req.id;
    tokio::spawn(async move {
        fulfill_request_in_background(state_bg, req_id, media).await;
    });

    Ok(Json(req))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BatchCreateRequestsInput {
    pub items: Vec<CreateMediaRequestInput>,
    #[serde(default = "default_true")]
    pub skip_existing: bool,
    pub series_name: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BatchCreateRequestsResponse {
    pub created_count: usize,
    pub skipped_in_library: usize,
    pub skipped_requested: usize,
    pub requests: Vec<MediaRequest>,
}

async fn create_batch_requests(
    State(state): State<AppState>,
    Json(input): Json<BatchCreateRequestsInput>,
) -> AppResult<Json<BatchCreateRequestsResponse>> {
    if input.items.is_empty() {
        return Err(AppError::BadRequest("请至少选择一部待补全的影片".to_string()));
    }

    let existing_media = state.db.list_media().await.unwrap_or_default();
    let existing_requests = state.db.list_requests().await.unwrap_or_default();

    let media_by_key: HashMap<(i64, String), &MediaItem> = existing_media
        .iter()
        .map(|m| ((m.tmdb_id, m.media_type.clone()), m))
        .collect();
    let active_req_media_ids: HashSet<i64> = existing_requests
        .iter()
        .filter(|r| {
            matches!(
                r.status.as_str(),
                "searching" | "downloading" | "pending" | "completed" | "submitted"
            )
        })
        .map(|r| r.media_id)
        .collect();

    let mut seen_input: HashSet<(i64, String)> = HashSet::new();
    let mut skipped_in_library = 0usize;
    let mut skipped_requested = 0usize;
    let mut created_requests: Vec<MediaRequest> = Vec::new();
    let mut queued: Vec<(i64, MediaItem)> = Vec::new();

    let note_prefix = input
        .series_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|name| format!("系列补全「{name}」：排队自动搜种中..."))
        .unwrap_or_else(|| "系列补全：排队自动搜种中...".to_string());

    for item in input.items {
        if item.tmdb_id <= 0 || (item.media_type != "movie" && item.media_type != "tv") {
            continue;
        }
        if !seen_input.insert((item.tmdb_id, item.media_type.clone())) {
            continue;
        }

        if input.skip_existing {
            if let Some(m) = media_by_key.get(&(item.tmdb_id, item.media_type.clone())) {
                if m.status == "available" || m.status == "partial" {
                    skipped_in_library += 1;
                    continue;
                }
                if active_req_media_ids.contains(&m.id) {
                    skipped_requested += 1;
                    continue;
                }
            }
        }

        let media = state
            .db
            .upsert_media(
                item.tmdb_id,
                &item.media_type,
                &item.title,
                item.original_title.as_deref(),
                item.year,
                item.overview.as_deref(),
                item.poster_path.as_deref(),
                item.backdrop_path.as_deref(),
                item.is_anime,
            )
            .await?;

        let req = state
            .db
            .create_request(
                media.id,
                &item.requested_by,
                &item.scope,
                Some(&note_prefix),
            )
            .await?;

        queued.push((req.id, media));
        created_requests.push(req);
    }

    if !queued.is_empty() {
        let state_bg = state.clone();
        tokio::spawn(async move {
            // Pace batch series searches at concurrency 2 so indexers/Prowlarr never get flooded
            let sem = Arc::new(tokio::sync::Semaphore::new(2));
            let mut handles = Vec::with_capacity(queued.len());
            for (req_id, media) in queued {
                let permit = match sem.clone().acquire_owned().await {
                    Ok(p) => p,
                    Err(_) => break,
                };
                let st = state_bg.clone();
                handles.push(tokio::spawn(async move {
                    let _permit = permit;
                    fulfill_request_in_background(st, req_id, media).await;
                }));
            }
            for h in handles {
                let _ = h.await;
            }
        });
    }

    Ok(Json(BatchCreateRequestsResponse {
        created_count: created_requests.len(),
        skipped_in_library,
        skipped_requested,
        requests: created_requests,
    }))
}

#[utoipa::path(delete, path = "/api/requests/{id}", responses((status = 200, body = serde_json::Value)))]
async fn delete_request(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<serde_json::Value>> {
    let res = sqlx::query("DELETE FROM requests WHERE id = ?")
        .bind(id)
        .execute(state.db.pool())
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("request #{id} not found")));
    }
    Ok(Json(serde_json::json!({ "ok": true, "deleted": id })))
}

#[utoipa::path(post, path = "/api/requests/{id}/search", responses((status = 200, body = MediaRequest)))]
async fn retry_request_search(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<MediaRequest>> {
    let req = state
        .db
        .get_request(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("request #{id} not found")))?;
    let media = state
        .db
        .get_media(req.media_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{} not found", req.media_id)))?;

    state
        .db
        .update_request_status(id, "searching", Some("正在重新向索引源搜种..."))
        .await?;

    let state_bg = state.clone();
    tokio::spawn(async move {
        fulfill_request_in_background(state_bg, id, media).await;
    });

    let updated = state
        .db
        .get_request(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("request #{id} not found")))?;
    Ok(Json(updated))
}

async fn fulfill_request_in_background(state: AppState, request_id: i64, media: MediaItem) {
    fulfill_request_in_background_with_job(state, request_id, media, None).await;
}

async fn fulfill_request_in_background_with_job(
    state: AppState,
    request_id: i64,
    media: MediaItem,
    reuse_job_id: Option<i64>,
) {
    let job_id = acquire_or_reset_job(
        &state.db,
        reuse_job_id,
        "download",
        &format!("请求自动搜种：{}", media.title),
    )
    .await;

    let indexers: Vec<_> = state
        .db
        .list_indexers()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i.enabled)
        .collect();

    if indexers.is_empty() {
        let msg = "尚未配置任何已启用的索引源（请先在「设置 → 索引源」添加 Prowlarr / Jackett / RSS）";
        let _ = state
            .db
            .update_request_status(request_id, "no_results", Some(msg))
            .await;
        if let Some(jid) = job_id {
            let _ = state.db.finish_job(jid, "failed", None, Some(msg)).await;
        }
        return;
    }

    let profiles = state.db.list_profiles().await.unwrap_or_default();
    let profile = if media.is_anime {
        profiles.iter().find(|p| p.is_anime_default)
    } else {
        profiles.iter().find(|p| !p.is_anime_default)
    }
    .or_else(|| profiles.first());
    let mut rules = profile
        .and_then(|p| serde_json::from_str::<ProfileRules>(&p.rules_json).ok())
        .unwrap_or_default();

    // Try title first; if no top-tier candidates, also try original_title
    let mut queries = vec![media.title.clone()];
    if let Some(orig) = media.original_title.as_deref().map(str::trim) {
        if !orig.is_empty() && !queries.iter().any(|q| q.eq_ignore_ascii_case(orig)) {
            queries.push(orig.to_string());
        }
    }

    let settings_for_review = state.db.get_app_settings(&state.config).await.ok();
    let quality_settings = settings_for_review
        .as_ref()
        .map(|s| s.quality.clone())
        .unwrap_or_default();
    apply_quality_settings_to_rules(&mut rules, &quality_settings, media.is_anime);
    let quality_summary = quality_settings.human_summary(media.is_anime);
    let top_preferred_res = rules.preferred_resolutions.first().cloned();
    let min_review_score = settings_for_review
        .as_ref()
        .map(|s| s.subtitles.llm_review_min_score)
        .unwrap_or(40);
    let auto_accept_score = settings_for_review
        .as_ref()
        .map(|s| s.subtitles.llm_auto_accept_score)
        .unwrap_or(85);

    if let Some(jid) = job_id {
        let _ = state
            .db
            .update_job_step(
                jid,
                0.22,
                &format!("清晰度策略：{quality_summary}"),
                &format!("清晰度策略：{quality_summary}"),
            )
            .await;
    }

    let dead_hashes = state
        .db
        .list_dead_torrent_hashes()
        .await
        .unwrap_or_default();
    let mut dead_skipped_count = 0usize;

    let mut all_candidates = Vec::new();
    let mut gray_candidates = Vec::new();
    let mut tried_queries = Vec::new();
    let mut indexer_errors = Vec::new();
    let mut raw_fetched_count = 0usize;
    let mut resolution_rejected_count = 0usize;

    for q in &queries {
        tried_queries.push(q.clone());
        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(
                    jid,
                    0.35,
                    &format!("正在 {} 个索引源中搜索「{q}」...", indexers.len()),
                    &format!("搜索关键词「{q}」（共 {} 个索引源）", indexers.len()),
                )
                .await;
        }

        let search_scope = TorznabSearchScope::from_media(&media.media_type, media.is_anime);
        for indexer in &indexers {
            let fetched = match indexer.kind.as_str() {
                "torznab" => search_torznab_with_scope(&state.http, indexer, q, search_scope).await,
                "rss" => fetch_rss(&state.http, indexer, Some(q)).await,
                _ => continue,
            };
            match fetched {
                Ok(mut items) => {
                    raw_fetched_count += items.len();
                    for item in &mut items {
                        if let Some(h) = extract_candidate_info_hash(item) {
                            if dead_hashes.contains_key(&h) {
                                dead_skipped_count += 1;
                                item.score = -900;
                                continue;
                            }
                        }
                        let rel = queries
                            .iter()
                            .map(|qt| score_title_relevance(&item.title, qt))
                            .max()
                            .unwrap_or(0);
                        let quality = score_candidate(item, &rules);
                        if quality == -800 && rel >= 45 {
                            resolution_rejected_count += 1;
                        }
                        // Combine title relevance + quality + year check into a 0..100 confidence score
                        if quality < 0 || rel < 45 {
                            item.score = -1;
                        } else {
                            let mut combined = (rel + (quality / 4).min(15)).min(100);
                            if let (Some(my), Some(cy)) = (media.year, item.parsed.year.map(i64::from)) {
                                let diff = (my - cy).abs();
                                if diff == 0 {
                                    combined = (combined + 5).min(100);
                                } else if diff >= 2 {
                                    combined = (combined - 40).max(0);
                                }
                            }
                            item.score = combined;
                            match classify_score_zone(combined, min_review_score, auto_accept_score) {
                                ScoreZone::AutoAccept => all_candidates.push(item.clone()),
                                ScoreZone::GrayZoneNeedsLlm => gray_candidates.push(item.clone()),
                                ScoreZone::AutoReject => {}
                            }
                        }
                    }
                }
                Err(err) => {
                    indexer_errors.push(format!("{}: {err}", indexer.name));
                }
            }
        }

        // Only short-circuit remaining title aliases if we already hit the #1 preferred resolution
        // (e.g. 2160p). If we only found a fallback resolution (e.g. 1080p) on the Chinese title,
        // keep checking the original English title in case a 4K release exists there!
        if all_candidates
            .iter()
            .any(|c| resolution_priority_rank(c, &rules) == Some(0))
        {
            break;
        }
    }

    all_candidates.sort_by(|a, b| compare_candidates_by_quality_and_score(a, b, &rules));
    gray_candidates.sort_by(|a, b| compare_candidates_by_quality_and_score(a, b, &rules));

    if dead_skipped_count > 0 {
        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(
                    jid,
                    0.55,
                    &format!("已自动屏蔽 {dead_skipped_count} 个历史死种候选"),
                    &format!("已自动过滤 {dead_skipped_count} 个此前判定为死种的候选哈希"),
                )
                .await;
        }
    }

    let total_found = all_candidates.len() + gray_candidates.len();
    let backup_candidates: Vec<ReleaseCandidate> =
        all_candidates.iter().skip(1).take(2).cloned().collect();
    let mut llm_review_note: Option<String> = None;

    let best = if let Some(high_conf) = all_candidates.into_iter().next() {
        if let Some(jid) = job_id {
            let picked_res = high_conf.parsed.resolution.as_deref().unwrap_or("未标注");
            let fallback_note = match (
                top_preferred_res.as_deref(),
                resolution_priority_rank(&high_conf, &rules),
            ) {
                (Some(top), Some(rank)) if rank > 0 => {
                    format!("（未找到合格 {top}，已自动回落至 {picked_res}）")
                }
                _ => format!("（命中清晰度：{picked_res}）"),
            };
            let _ = state
                .db
                .update_job_step(
                    jid,
                    0.65,
                    &format!(
                        "代码高置信放行（{}分 ≥ {auto_accept_score}）{fallback_note}",
                        high_conf.score
                    ),
                    &format!(
                        "高置信命中（{}分 ≥ {auto_accept_score}）{fallback_note}：{}",
                        high_conf.score, high_conf.title
                    ),
                )
                .await;
        }
        Some(high_conf)
    } else if !gray_candidates.is_empty() {
        if let Some(sub_settings) = settings_for_review.as_ref().map(|s| s.subtitles.clone()) {
            let reviewer = LlmReviewer::new(state.http.clone(), sub_settings)
                .with_db(state.db.clone());
            if reviewer.is_ready() {
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            0.58,
                            &format!(
                                "命中 {} 个模糊灰区候选 ({min_review_score}~{}分)，送交 LLM 审核...",
                                gray_candidates.len().min(5),
                                auto_accept_score - 1
                            ),
                            &format!(
                                "最高代码分 {} 落在模糊灰区 [{min_review_score}, {auto_accept_score})，调用 LLM 审核 Top {}",
                                gray_candidates[0].score,
                                gray_candidates.len().min(5)
                            ),
                        )
                        .await;
                }
                match reviewer.review_torrents(&media, &gray_candidates).await {
                    Ok(verdict) => {
                        llm_review_note = Some(format!("LLM 审核：{}", verdict.summary));
                        if let Some(jid) = job_id {
                            let _ = state
                                .db
                                .update_job_step(
                                    jid,
                                    0.68,
                                    &format!("LLM 审核结果：{} — {}", verdict.verdict, verdict.summary),
                                    &format!("LLM 结论 [{}]：{}", verdict.verdict, verdict.summary),
                                )
                                .await;
                        }
                        if verdict.verdict == "approve" {
                            verdict
                                .selected_index
                                .and_then(|idx| gray_candidates.get(idx).cloned())
                        } else {
                            None
                        }
                    }
                    Err(err) => {
                        llm_review_note = Some(format!("LLM 审核调用失败：{err}"));
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let Some(candidate) = best else {
        let note = if let Some(llm_msg) = llm_review_note {
            format!("未自动推种（{llm_msg}）。可点「手动挑种」自行确认。")
        } else if total_found == 0 && !indexer_errors.is_empty() {
            format!("索引源查询失败：{}", indexer_errors.join("；"))
        } else if total_found == 0 && resolution_rejected_count > 0 {
            format!(
                "共搜到 {raw_fetched_count} 条结果（其中 {resolution_rejected_count} 条片名匹配），但均不符合当前清晰度偏好（{quality_summary}）。可在「系统设置 → 画质偏好」放宽回落规则，或点「手动挑种」。"
            )
        } else if total_found == 0 {
            format!(
                "未搜到任何种子（已查 {}，关键词：{}）。可点「手动挑种」换关键词试试。",
                indexers.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join("/"),
                tried_queries.join(" / ")
            )
        } else {
            format!(
                "共搜到 {total_found} 个结果，但均不满足画质/做种规则（如 0 做种或排除词）。可点「手动挑种」自行选择。"
            )
        };
        let status = if total_found == 0 && !indexer_errors.is_empty() {
            "failed"
        } else {
            "no_results"
        };
        let _ = state
            .db
            .update_request_status(request_id, status, Some(&note))
            .await;
        if let Some(jid) = job_id {
            let _ = state
                .db
                .finish_job(
                    jid,
                    if status == "failed" { "failed" } else { "completed" },
                    Some(&note),
                    if status == "failed" { Some(&note) } else { None },
                )
                .await;
        }
        return;
    };

    let mut push_candidates = vec![candidate];
    push_candidates.extend(backup_candidates);

    let settings = match state.db.get_app_settings(&state.config).await {
        Ok(s) => s,
        Err(err) => {
            let msg = format!("读取 Transmission 配置失败：{err}");
            let _ = state
                .db
                .update_request_status(request_id, "failed", Some(&msg))
                .await;
            if let Some(jid) = job_id {
                let _ = state.db.finish_job(jid, "failed", None, Some(&msg)).await;
            }
            return;
        }
    };

    let client = TransmissionClient::new(state.http.clone(), settings.transmission);
    let mut last_push_err = String::new();
    let total_try = push_candidates.len();

    for (idx, cand) in push_candidates.into_iter().enumerate() {
        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(
                    jid,
                    0.75 + (idx as f64) * 0.06,
                    &format!(
                        "正在推送候选 {}/{total_try}（{}分）至 Transmission...",
                        idx + 1,
                        cand.score
                    ),
                    &format!(
                        "从 {} 个候选中尝试第 {}/{total_try} 个（{}分，做种 {}）：{}",
                        total_found,
                        idx + 1,
                        cand.score,
                        cand.seeders.unwrap_or(0),
                        cand.title
                    ),
                )
                .await;
        }

        match client
            .add_torrent(AddTorrentRequest {
                filename_or_magnet: cand.download_url.clone(),
                download_dir: None,
                labels: vec!["jellint".to_string()],
            })
            .await
        {
            Ok(added) => {
                let _ = state
                    .db
                    .record_download(
                        &added.hash,
                        client.kind(),
                        Some(media.id),
                        cand.parsed.season.map(i64::from),
                        cand.parsed.episode.map(i64::from),
                        &cand.title,
                        Some(&cand.download_url),
                    )
                    .await;
                let note = format!(
                    "已推送至 Transmission：{}（{}分 · 做种 {}）",
                    cand.title,
                    cand.score,
                    cand.seeders.unwrap_or(0)
                );
                let _ = state
                    .db
                    .update_request_status(request_id, "downloading", Some(&note))
                    .await;
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .finish_job(jid, "completed", Some(&note), None)
                        .await;
                }
                return;
            }
            Err(err) => {
                last_push_err = err.to_string();
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            0.78 + (idx as f64) * 0.06,
                            &format!("候选 {} 推送失败，切换下一备选...", idx + 1),
                            &format!("候选 {} 失败：{last_push_err}", idx + 1),
                        )
                        .await;
                }
            }
        }
    }

    let note = format!("已搜到 {total_found} 个种子，尝试前 {total_try} 个均推送失败：{last_push_err}");
    let _ = state
        .db
        .update_request_status(request_id, "failed", Some(&note))
        .await;
    if let Some(jid) = job_id {
        let _ = state.db.finish_job(jid, "failed", None, Some(&note)).await;
    }
}

#[utoipa::path(get, path = "/api/downloads", responses((status = 200, body = DownloadsOverview)))]
async fn list_downloads(State(state): State<AppState>) -> AppResult<Json<DownloadsOverview>> {
    let tasks = state.db.list_downloads().await?;
    let settings = state.db.get_app_settings(&state.config).await?;

    let (live_torrents, transmission_error) = fetch_live_torrents(&state.http, &settings).await;

    Ok(Json(DownloadsOverview {
        tasks,
        live_torrents,
        transmission_error,
    }))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OrganizeDownloadResponse {
    pub ok: bool,
    pub state: String,
    pub organized_count: usize,
    pub destination: Option<String>,
    pub message: String,
}

#[utoipa::path(
    post,
    path = "/api/downloads/{id}/organize",
    params(("id" = i64, Path, description = "Download task ID")),
    responses((status = 200, body = OrganizeDownloadResponse))
)]
async fn retry_organize_download(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<OrganizeDownloadResponse>> {
    let task = state
        .db
        .get_download(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("未找到下载任务 #{id}")))?;

    let settings = state.db.get_app_settings(&state.config).await?;
    if settings.transmission.url.trim().is_empty() {
        return Err(AppError::BadRequest("尚未配置 Transmission RPC 地址".into()));
    }

    let client = TransmissionClient::new(state.http.clone(), settings.transmission.clone());
    let torrents = client.list_torrents().await?;
    let torrent = torrents
        .iter()
        .find(|t| t.hash == task.torrent_hash)
        .ok_or_else(|| {
            AppError::NotFound(format!(
                "Transmission 中找不到该种子 ({})",
                task.torrent_hash
            ))
        })?;

    let outcome = crate::engine::scheduler::organize_download_task(
        &state.db,
        &state.config,
        &state.http,
        &settings,
        &task,
        torrent,
    )
    .await?;

    if outcome.organized_count > 0 {
        if let Ok(mut guard) = state.disk_stats_cache.lock() {
            *guard = None;
        }
        if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
            let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
            let _ = jf.refresh_library().await;
        }
    }

    Ok(Json(OrganizeDownloadResponse {
        ok: outcome.state == "organized" || outcome.state == "completed",
        state: outcome.state,
        organized_count: outcome.organized_count,
        destination: outcome.destination,
        message: outcome.message,
    }))
}

async fn fetch_live_torrents(
    http: &Client,
    settings: &AppSettings,
) -> (Vec<TorrentInfo>, Option<String>) {
    if settings.transmission.url.trim().is_empty() {
        return (vec![], Some("尚未配置 Transmission RPC 地址".into()));
    }
    let client = TransmissionClient::new(http.clone(), settings.transmission.clone());
    match client.list_torrents().await {
        Ok(list) => (list, None),
        Err(err) => (vec![], Some(err.to_string())),
    }
}

#[derive(Debug, Serialize, ToSchema)]
struct LlmModelUsageSummary {
    model: String,
    label: String,
    base_url: String,
    configured: bool,
    status: String, // "ready" | "cooling_down"
    cooldown_remaining_secs: Option<u64>,
    cooldown_reason: Option<String>,
    today_calls: usize,
    all_calls: usize,
    ok_calls: usize,
    rate_limited_calls: usize,
    error_calls: usize,
    prompt_tokens: i64,
    completion_tokens: i64,
    total_tokens: i64,
    avg_latency_ms: i64,
}

#[derive(Debug, Serialize, ToSchema)]
struct LlmHourlyBucket {
    hour_label: String,
    calls: usize,
    ok_calls: usize,
    rate_limited_calls: usize,
    total_tokens: i64,
}

#[derive(Debug, Serialize, ToSchema)]
struct LlmUsageStatsResponse {
    routing_strategy: String,
    configured_models: usize,
    today_calls: usize,
    today_ok: usize,
    today_rate_limited: usize,
    today_errors: usize,
    today_prompt_tokens: i64,
    today_completion_tokens: i64,
    today_total_tokens: i64,
    all_calls: usize,
    all_ok: usize,
    all_rate_limited: usize,
    all_errors: usize,
    all_prompt_tokens: i64,
    all_completion_tokens: i64,
    all_total_tokens: i64,
    avg_latency_ms: i64,
    models: Vec<LlmModelUsageSummary>,
    hourly: Vec<LlmHourlyBucket>,
    recent: Vec<crate::db::LlmUsageEvent>,
}

async fn get_llm_usage(State(state): State<AppState>) -> AppResult<Json<LlmUsageStatsResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let endpoints = settings.subtitles.resolved_llm_endpoints();
    let all_events = state.db.list_all_llm_usage_logs().await?;

    let now_utc = chrono::Utc::now();
    let now_local = chrono::Local::now();
    let today_local_date = now_local.date_naive();

    let mut today_calls = 0usize;
    let mut today_ok = 0usize;
    let mut today_rate_limited = 0usize;
    let mut today_errors = 0usize;
    let mut today_prompt_tokens = 0i64;
    let mut today_completion_tokens = 0i64;
    let mut today_total_tokens = 0i64;

    let mut all_ok = 0usize;
    let mut all_rate_limited = 0usize;
    let mut all_errors = 0usize;
    let mut all_prompt_tokens = 0i64;
    let mut all_completion_tokens = 0i64;
    let mut all_total_tokens = 0i64;
    let mut ok_latency_sum = 0i64;

    struct ModelAcc {
        label: String,
        base_url: String,
        configured: bool,
        endpoint_key: String,
        today_calls: usize,
        all_calls: usize,
        ok_calls: usize,
        rate_limited_calls: usize,
        error_calls: usize,
        prompt_tokens: i64,
        completion_tokens: i64,
        total_tokens: i64,
        ok_latency_sum: i64,
    }
    let mut model_order: Vec<String> = Vec::new();
    let mut model_map: HashMap<String, ModelAcc> = HashMap::new();
    for ep in &endpoints {
        model_order.push(ep.model.clone());
        model_map.insert(
            ep.model.clone(),
            ModelAcc {
                label: ep.label.clone(),
                base_url: ep.base_url.clone(),
                configured: true,
                endpoint_key: ep.key.clone(),
                today_calls: 0,
                all_calls: 0,
                ok_calls: 0,
                rate_limited_calls: 0,
                error_calls: 0,
                prompt_tokens: 0,
                completion_tokens: 0,
                total_tokens: 0,
                ok_latency_sum: 0,
            },
        );
    }

    let mut hourly: Vec<LlmHourlyBucket> = (0..24)
        .rev()
        .map(|h_ago| {
            let dt = now_local - chrono::Duration::hours(h_ago);
            LlmHourlyBucket {
                hour_label: dt.format("%H:00").to_string(),
                calls: 0,
                ok_calls: 0,
                rate_limited_calls: 0,
                total_tokens: 0,
            }
        })
        .collect();

    for ev in &all_events {
        all_prompt_tokens += ev.prompt_tokens;
        all_completion_tokens += ev.completion_tokens;
        all_total_tokens += ev.total_tokens;
        match ev.status.as_str() {
            "ok" => {
                all_ok += 1;
                ok_latency_sum += ev.latency_ms;
            }
            "rate_limited" => all_rate_limited += 1,
            _ => all_errors += 1,
        }

        let parsed_utc = chrono::NaiveDateTime::parse_from_str(&ev.created_at, "%Y-%m-%d %H:%M:%S")
            .ok()
            .map(|ndt| chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(ndt, chrono::Utc));

        let is_today = parsed_utc
            .map(|dt| dt.with_timezone(&chrono::Local).date_naive() == today_local_date)
            .unwrap_or(false);

        if is_today {
            today_calls += 1;
            today_prompt_tokens += ev.prompt_tokens;
            today_completion_tokens += ev.completion_tokens;
            today_total_tokens += ev.total_tokens;
            match ev.status.as_str() {
                "ok" => today_ok += 1,
                "rate_limited" => today_rate_limited += 1,
                _ => today_errors += 1,
            }
        }

        if let Some(dt_utc) = parsed_utc {
            let age_hours = (now_utc - dt_utc).num_hours();
            if (0..24).contains(&age_hours) {
                let idx = (23 - age_hours) as usize;
                if let Some(b) = hourly.get_mut(idx) {
                    b.calls += 1;
                    b.total_tokens += ev.total_tokens;
                    if ev.status == "ok" {
                        b.ok_calls += 1;
                    } else if ev.status == "rate_limited" {
                        b.rate_limited_calls += 1;
                    }
                }
            }
        }

        if !model_map.contains_key(&ev.model) {
            model_order.push(ev.model.clone());
            model_map.insert(
                ev.model.clone(),
                ModelAcc {
                    label: ev.model.clone(),
                    base_url: ev.base_url.clone(),
                    configured: false,
                    endpoint_key: format!("{}::{}", ev.base_url.trim_end_matches('/'), ev.model),
                    today_calls: 0,
                    all_calls: 0,
                    ok_calls: 0,
                    rate_limited_calls: 0,
                    error_calls: 0,
                    prompt_tokens: 0,
                    completion_tokens: 0,
                    total_tokens: 0,
                    ok_latency_sum: 0,
                },
            );
        }
        if let Some(acc) = model_map.get_mut(&ev.model) {
            acc.all_calls += 1;
            if is_today {
                acc.today_calls += 1;
            }
            acc.prompt_tokens += ev.prompt_tokens;
            acc.completion_tokens += ev.completion_tokens;
            acc.total_tokens += ev.total_tokens;
            match ev.status.as_str() {
                "ok" => {
                    acc.ok_calls += 1;
                    acc.ok_latency_sum += ev.latency_ms;
                }
                "rate_limited" => acc.rate_limited_calls += 1,
                _ => acc.error_calls += 1,
            }
        }
    }

    let models: Vec<LlmModelUsageSummary> = model_order
        .into_iter()
        .filter_map(|m| {
            let acc = model_map.remove(&m)?;
            let cooldown = llm_guard::endpoint_cooldown_info(&settings.subtitles, &acc.endpoint_key);
            let (status, cooldown_remaining_secs, cooldown_reason) = match cooldown {
                Some((rem, reason)) => ("cooling_down".to_string(), Some(rem), Some(reason)),
                None => ("ready".to_string(), None, None),
            };
            Some(LlmModelUsageSummary {
                model: m,
                label: acc.label,
                base_url: acc.base_url,
                configured: acc.configured,
                status,
                cooldown_remaining_secs,
                cooldown_reason,
                today_calls: acc.today_calls,
                all_calls: acc.all_calls,
                ok_calls: acc.ok_calls,
                rate_limited_calls: acc.rate_limited_calls,
                error_calls: acc.error_calls,
                prompt_tokens: acc.prompt_tokens,
                completion_tokens: acc.completion_tokens,
                total_tokens: acc.total_tokens,
                avg_latency_ms: if acc.ok_calls > 0 {
                    acc.ok_latency_sum / acc.ok_calls as i64
                } else {
                    0
                },
            })
        })
        .collect();

    let recent = all_events.into_iter().take(25).collect();
    let all_calls = all_ok + all_rate_limited + all_errors;

    Ok(Json(LlmUsageStatsResponse {
        routing_strategy: settings.subtitles.llm_routing_strategy,
        configured_models: endpoints.len(),
        today_calls,
        today_ok,
        today_rate_limited,
        today_errors,
        today_prompt_tokens,
        today_completion_tokens,
        today_total_tokens,
        all_calls,
        all_ok,
        all_rate_limited,
        all_errors,
        all_prompt_tokens,
        all_completion_tokens,
        all_total_tokens,
        avg_latency_ms: if all_ok > 0 {
            ok_latency_sum / all_ok as i64
        } else {
            0
        },
        models,
        hourly,
        recent,
    }))
}

async fn clear_llm_usage(State(state): State<AppState>) -> AppResult<Json<serde_json::Value>> {
    let deleted = state.db.clear_llm_usage_logs().await?;
    Ok(Json(serde_json::json!({ "deleted": deleted })))
}

#[utoipa::path(get, path = "/api/tasks", responses((status = 200, body = TasksOverview)))]
async fn list_tasks(State(state): State<AppState>) -> AppResult<Json<TasksOverview>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let (live_torrents, transmission_error) = fetch_live_torrents(&state.http, &settings).await;
    let download_tasks = state.db.list_downloads().await?;
    let jobs = state.db.list_jobs(100).await?;

    Ok(Json(TasksOverview {
        live_torrents,
        transmission_error,
        download_tasks,
        jobs,
    }))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct JobActionResponse {
    pub ok: bool,
    pub job_id: Option<i64>,
    pub message: String,
}

#[utoipa::path(delete, path = "/api/tasks/jobs", responses((status = 200)))]
async fn clear_finished_jobs(State(state): State<AppState>) -> AppResult<Json<u64>> {
    let deleted = state.db.clear_finished_jobs().await?;
    Ok(Json(deleted))
}

#[utoipa::path(
    post,
    path = "/api/tasks/jobs/{id}/cancel",
    params(("id" = i64, Path, description = "Activity job ID")),
    responses((status = 200, body = JobActionResponse))
)]
async fn cancel_job(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<JobActionResponse>> {
    let job = state
        .db
        .get_job(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("未找到任务 #{id}")))?;
    if job.status != "running" {
        return Ok(Json(JobActionResponse {
            ok: true,
            job_id: Some(id),
            message: format!("任务 #{id} 当前状态为 {}，无需取消。", job.status),
        }));
    }

    let aborted = state.jobs.cancel(id);
    state.db.cancel_job(id).await?;
    Ok(Json(JobActionResponse {
        ok: true,
        job_id: Some(id),
        message: if aborted {
            format!("已立即中止任务 #{id}（{}）。", job.title)
        } else {
            format!("已将任务 #{id}（{}）标记为已取消。", job.title)
        },
    }))
}

#[utoipa::path(
    delete,
    path = "/api/tasks/jobs/{id}",
    params(("id" = i64, Path, description = "Activity job ID")),
    responses((status = 200, body = JobActionResponse))
)]
async fn delete_job(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<JobActionResponse>> {
    if let Some(job) = state.db.get_job(id).await? {
        if job.status == "running" {
            state.jobs.cancel(id);
        }
    }
    let deleted = state.db.delete_job(id).await?;
    if !deleted {
        return Err(AppError::NotFound(format!("未找到任务 #{id}")));
    }
    Ok(Json(JobActionResponse {
        ok: true,
        job_id: Some(id),
        message: format!("已删除任务 #{id}。"),
    }))
}

async fn acquire_or_reset_job(
    db: &Database,
    reuse_job_id: Option<i64>,
    kind: &str,
    title: &str,
) -> Option<i64> {
    if let Some(id) = reuse_job_id {
        if db
            .reset_job_for_retry(id, &format!("重新执行：{title}"))
            .await
            .unwrap_or(false)
        {
            return Some(id);
        }
    }
    db.start_job(kind, title).await.ok()
}

#[utoipa::path(
    post,
    path = "/api/tasks/jobs/{id}/retry",
    params(("id" = i64, Path, description = "Activity job ID")),
    responses((status = 200, body = JobActionResponse))
)]
async fn retry_job(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<JobActionResponse>> {
    let job = state
        .db
        .get_job(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("未找到任务 #{id}")))?;
    if job.status == "running" {
        return Err(AppError::BadRequest(format!("任务 #{id} 正在运行中，无需重试")));
    }

    // 1. LLM bilingual subtitle translation -> restart same job_id in place
    if let Some(raw_target) = job.title.strip_prefix("LLM 双语翻译：") {
        let all_media = state.db.list_media().await?;
        let trimmed = raw_target.trim();
        let (media, rel_path) = if let Some(m) = all_media.iter().find(|m| m.title == trimmed) {
            (m.clone(), None)
        } else if let Some((base_title, ep_tag)) = trimmed.rsplit_once(' ') {
            let m = all_media
                .iter()
                .find(|m| m.title == base_title.trim())
                .cloned()
                .ok_or_else(|| AppError::NotFound(format!("媒体库中未找到《{trimmed}》")))?;
            let (s_opt, e_opt) = parse_episode_key_from_filename(ep_tag);
            let mut found_rel = None;
            if let (Some(s), Some(e), Some(raw_p)) = (s_opt, e_opt, m.library_path.as_deref()) {
                let settings = state.db.get_app_settings(&state.config).await?;
                let local_p = PathBuf::from(map_jellyfin_path_to_local(
                    raw_p,
                    &settings.jellyfin.path_prefix,
                    &settings.jellyfin.local_path_prefix,
                ));
                if local_p.is_dir() {
                    let eps = tokio::task::spawn_blocking(move || scan_series_episodes(&local_p))
                        .await
                        .unwrap_or_default();
                    found_rel = eps
                        .into_iter()
                        .find(|ep| ep.season == s && ep.episode == e)
                        .map(|ep| ep.relative_path);
                }
            }
            (m, found_rel)
        } else {
            return Err(AppError::NotFound(format!("媒体库中未找到《{trimmed}》")));
        };
        let res = translate_subtitle_with_job(
            state,
            TranslateSubtitleInput {
                media_id: media.id,
                relative_path: rel_path,
            },
            Some(id),
        )
        .await?;
        return Ok(Json(JobActionResponse {
            ok: true,
            job_id: res.job_id,
            message: format!("已在原任务 #{id} 上重新开始：{}", res.message),
        }));
    }

    // 1b. LLM English fallback queue (single or batch) -> restart same job_id in place,
    //     prioritizing whichever title was mid-checkpoint in `job.summary`!
    if job.title.starts_with("LLM 英文兜底翻译") {
        let settings = state.db.get_app_settings(&state.config).await?;
        if !settings.subtitles.has_llm_configured() {
            return Err(AppError::BadRequest(
                "请先在「设置 → 字幕与 LLM」中配置 LLM Base URL 与模型名称".into(),
            ));
        }

        let all_media = state.db.list_media().await?;
        let mut queue: Vec<(MediaItem, PathBuf)> = Vec::new();
        let to_local = |raw: &str| {
            PathBuf::from(map_jellyfin_path_to_local(
                raw,
                &settings.jellyfin.path_prefix,
                &settings.jellyfin.local_path_prefix,
            ))
        };

        if let Some(single_title) = job.title.strip_prefix("LLM 英文兜底翻译：") {
            let trimmed = single_title.trim();
            if let Some(m) = all_media.iter().find(|m| m.title == trimmed) {
                if let Some(raw_p) = m.library_path.as_deref() {
                    queue.push((m.clone(), to_local(raw_p)));
                }
            }
        } else {
            // Try recovering exact media IDs logged at queue start (`[queue_ids: 1,2,3]`)
            let mut parsed_ids: Vec<i64> = Vec::new();
            if let Some(pos) = job.logs.find("[queue_ids:") {
                let tail = &job.logs[pos + "[queue_ids:".len()..];
                if let Some(end) = tail.find(']') {
                    for tok in tail[..end].split(',') {
                        if let Ok(mid) = tok.trim().parse::<i64>() {
                            parsed_ids.push(mid);
                        }
                    }
                }
            }

            if !parsed_ids.is_empty() {
                let by_id: HashMap<i64, MediaItem> =
                    all_media.into_iter().map(|m| (m.id, m)).collect();
                for mid in parsed_ids {
                    if let Some(m) = by_id.get(&mid) {
                        if m.subtitle_status == "missing" {
                            if let Some(raw_p) = m.library_path.as_deref() {
                                queue.push((m.clone(), to_local(raw_p)));
                            }
                        }
                    }
                }
            } else {
                // Legacy queue without `[queue_ids: ...]` tag: pick all currently missing-Chinese media
                for m in all_media {
                    if m.subtitle_status == "missing" {
                        if let Some(raw_p) = m.library_path.as_deref() {
                            queue.push((m.clone(), to_local(raw_p)));
                        }
                    }
                }
            }

            // Promote the title currently mid-translation in `job.summary` (e.g. `[《不是你的恋爱》S01E09 ...]`)
            // to the very front of the retry queue so its disk checkpoint finishes immediately!
            if let Some(summary) = job.summary.as_deref() {
                if let Some(s_start) = summary.find('《') {
                    let after = &summary[s_start + '《'.len_utf8()..];
                    if let Some(s_end) = after.find('》') {
                        let resume_title = after[..s_end].trim();
                        if let Some(pos) = queue.iter().position(|(m, _)| m.title == resume_title) {
                            let item = queue.remove(pos);
                            queue.insert(0, item);
                        }
                    }
                }
            }
        }

        if queue.is_empty() {
            return Err(AppError::BadRequest(
                "该兜底队列中的所有影片均已补齐中文字幕，无需重试".into(),
            ));
        }

        let count = queue.len();
        let resumed_id = launch_llm_fallback_queue_job(state, settings, queue, Some(id)).await;
        return Ok(Json(JobActionResponse {
            ok: true,
            job_id: resumed_id.or(Some(id)),
            message: format!(
                "已在原任务 #{id} 上续翻 LLM 兜底翻译队列（剩余 {count} 部缺字作品，自动复用已完成断点）"
            ),
        }));
    }

    // 2. Autopilot full cycle -> restart same job_id in place
    if job.title.contains("全自动巡检") {
        let res = run_autopilot_with_job(state, Some(id)).await?;
        return Ok(Json(JobActionResponse {
            ok: true,
            job_id: res.job_id,
            message: format!("已在原任务 #{id} 上重新开始全自动巡检。"),
        }));
    }

    // 3. Auto-grab missing subtitles -> restart same job_id in place
    if job.title.contains("自动抓取")
        || job.title.contains("自动抓字幕")
        || job.title.contains("自动补全缺失字幕")
    {
        let res = auto_grab_subtitles_with_job(
            state,
            AutoGrabSubtitlesInput {
                ids: None,
                relative_paths: None,
                min_score: None,
                limit: Some(15),
                background: true,
                fallback_llm: None,
            },
            Some(id),
        )
        .await?;
        return Ok(Json(JobActionResponse {
            ok: true,
            job_id: res.job_id,
            message: format!("已在原任务 #{id} 上重新开始后台自动抓字幕（阈值 ≥{} 分）。", res.min_score),
        }));
    }

    // 4. Single-media subtitle download failure -> restart same job_id in place
    if let Some(rest) = job.title.strip_prefix("下载字幕：") {
        let media_title = rest
            .rsplit_once(" (")
            .map(|(t, _)| t)
            .unwrap_or(rest)
            .trim();
        let all_media = state.db.list_media().await?;
        let media = all_media
            .into_iter()
            .find(|m| m.title == media_title)
            .ok_or_else(|| AppError::NotFound(format!("媒体库中未找到《{media_title}》")))?;
        let res = auto_grab_subtitles_with_job(
            state,
            AutoGrabSubtitlesInput {
                ids: Some(vec![media.id]),
                relative_paths: None,
                min_score: Some(50),
                limit: Some(1),
                background: true,
                fallback_llm: None,
            },
            Some(id),
        )
        .await?;
        return Ok(Json(JobActionResponse {
            ok: true,
            job_id: res.job_id,
            message: format!("已在原任务 #{id} 上重新为《{media_title}》抓取字幕。"),
        }));
    }

    // 5. Jellyfin sync -> restart same job_id in place
    if job.title.starts_with("同步 Jellyfin") {
        let res = sync_jellyfin_library_with_job(state, Some(id)).await?;
        return Ok(Json(JobActionResponse {
            ok: true,
            job_id: Some(id),
            message: format!("任务 #{id} 重试完成：已同步 {} 部媒体。", res.total_synced),
        }));
    }

    // 6. Request auto-search -> restart same job_id in place
    if let Some(media_title) = job.title.strip_prefix("请求自动搜种：") {
        let all_media = state.db.list_media().await?;
        let media = all_media
            .into_iter()
            .find(|m| m.title == media_title.trim())
            .ok_or_else(|| AppError::NotFound(format!("媒体库中未找到《{media_title}》")))?;
        let requests = state.db.list_requests().await?;
        let req = requests
            .into_iter()
            .find(|r| r.media_id == media.id)
            .ok_or_else(|| AppError::NotFound(format!("未找到《{media_title}》的请求记录")))?;
        state
            .db
            .update_request_status(req.id, "searching", Some("正在重新向索引源搜种..."))
            .await?;
        let state_bg = state.clone();
        tokio::spawn(async move {
            fulfill_request_in_background_with_job(state_bg, req.id, media, Some(id)).await;
        });
        return Ok(Json(JobActionResponse {
            ok: true,
            job_id: Some(id),
            message: format!("已在原任务 #{id} 上重新开始搜种并推送《{media_title}》。"),
        }));
    }

    Err(AppError::BadRequest(format!(
        "任务「{}」暂不支持一键重试，请前往对应页面重新触发。",
        job.title
    )))
}

/// Runs a full hands-free Autopilot cycle in the background:
/// 1) Sync Jellyfin  2) Retry pending/no_results requests (with 3-zone LLM review)
/// 3) Auto-clean numbered duplicate subtitle spam  4) Optional auto-organize
/// 5) Auto-grab missing subtitles (with 3-zone LLM review)  6) LLM bilingual ASS fallback (1 item/cycle)
#[utoipa::path(post, path = "/api/autopilot/run", responses((status = 200, body = AutopilotRunResponse)))]
async fn run_autopilot(State(state): State<AppState>) -> AppResult<Json<AutopilotRunResponse>> {
    Ok(Json(run_autopilot_with_job(state, None).await?))
}

async fn run_autopilot_with_job(
    state: AppState,
    reuse_job_id: Option<i64>,
) -> AppResult<AutopilotRunResponse> {
    let job_id = acquire_or_reset_job(
        &state.db,
        reuse_job_id,
        "organize",
        "全自动巡检 (Autopilot)",
    )
    .await;

    let state_bg = state.clone();
    let child_pid = Arc::new(AtomicU32::new(0));
    let handle = tokio::spawn(async move {
        execute_autopilot_cycle(state_bg.clone(), job_id).await;
        if let Some(jid) = job_id {
            state_bg.jobs.unregister(jid);
        }
    });
    if let Some(jid) = job_id {
        state.jobs.register(jid, handle.abort_handle(), child_pid);
    }

    Ok(AutopilotRunResponse {
        job_id,
        message: "已启动后台全自动巡检，可在「任务中心」查看实时进度。".to_string(),
    })
}

async fn execute_autopilot_cycle(state: AppState, job_id: Option<i64>) {
    let Ok(settings) = state.db.get_app_settings(&state.config).await else {
        if let Some(jid) = job_id {
            let _ = state
                .db
                .finish_job(jid, "failed", None, Some("读取系统设置失败"))
                .await;
        }
        return;
    };
    let ap = settings.autopilot.clone();
    let mut summary_parts: Vec<String> = Vec::new();
    let mut need_jf_refresh = false;

    // 1. Sync Jellyfin library
    if ap.auto_sync_jellyfin && !settings.jellyfin.url.trim().is_empty() {
        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(jid, 0.15, "步骤 1/6：同步 Jellyfin 已有媒体库...", "同步 Jellyfin 媒体库状态与字幕流")
                .await;
        }
        match sync_jellyfin_library(State(state.clone())).await {
            Ok(Json(res)) => {
                summary_parts.push(format!("同步 {} 部", res.total_synced));
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            0.25,
                            &format!("Jellyfin 同步完成（{} 部）", res.total_synced),
                            &format!(
                                "Jellyfin 同步完成：共 {} 部，缺中字 {} 部，待整理 {} 部",
                                res.total_synced, res.missing_subtitles, res.needs_rename
                            ),
                        )
                        .await;
                }
            }
            Err(err) => {
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .update_job_step(jid, 0.25, "Jellyfin 同步跳过", &format!("Jellyfin 同步失败：{err}"))
                        .await;
                }
            }
        }
    }

    // 2. Retry pending / no_results media requests (with 3-zone LLM review)
    if ap.auto_retry_requests {
        if let Ok(reqs) = state.db.list_requests().await {
            let retryable: Vec<_> = reqs
                .into_iter()
                .filter(|r| matches!(r.status.as_str(), "no_results" | "approved"))
                .take(5)
                .collect();
            if !retryable.is_empty() {
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            0.38,
                            &format!("步骤 2/6：自动重试 {} 个未命中请求...", retryable.len()),
                            &format!("自动重搜 {} 个待处理/无种请求（含灰区 LLM 审核）", retryable.len()),
                        )
                        .await;
                }
                for req in &retryable {
                    if let Ok(Some(media)) = state.db.get_media(req.media_id).await {
                        let _ = state
                            .db
                            .update_request_status(req.id, "searching", Some("Autopilot 定时自动重搜中..."))
                            .await;
                        fulfill_request_in_background(state.clone(), req.id, media).await;
                    }
                }
                summary_parts.push(format!("重搜请求 {} 条", retryable.len()));
            }
        }
    }

    // 3. Auto-clean obvious numbered duplicate subtitle spam (>= 5 copies like .chi.0..114.ass)
    if ap.auto_cleanup_dup_subtitles {
        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(jid, 0.52, "步骤 3/6：扫描并清理重复编号字幕垃圾...", "扫描媒体库目录中的重复编号字幕垃圾（>=5 个）")
                .await;
        }
        let mut total_deleted = 0usize;
        let mut cleaned_media = 0usize;
        if let Ok(all_media) = state.db.list_media().await {
            for media in all_media {
                let Some(raw_path) = media.library_path.as_deref().filter(|p| !p.trim().is_empty()) else {
                    continue;
                };
                let local = PathBuf::from(map_jellyfin_path_to_local(
                    raw_path,
                    &settings.jellyfin.path_prefix,
                    &settings.jellyfin.local_path_prefix,
                ));
                let dir = if local.is_file() {
                    local.parent().map(PathBuf::from).unwrap_or(local)
                } else {
                    local
                };
                if !dir.is_dir() {
                    continue;
                }
                let dir_c = dir.clone();
                let deleted_here = tokio::task::spawn_blocking(move || {
                    cleanup_numbered_subtitle_spam_in_dir(&dir_c)
                })
                .await
                .unwrap_or(0);
                if deleted_here > 0 {
                    total_deleted += deleted_here;
                    cleaned_media += 1;
                    need_jf_refresh = true;
                    if let Some(jid) = job_id {
                        let _ = state
                            .db
                            .update_job_step(
                                jid,
                                0.58,
                                &format!("清理《{}》冗余字幕 {deleted_here} 个", media.title),
                                &format!("✓ 《{}》自动清理 {deleted_here} 个重复编号字幕（已保留主中文字幕与视频）", media.title),
                            )
                            .await;
                    }
                }
            }
        }
        if total_deleted > 0 {
            summary_parts.push(format!("清理冗余字幕 {} 个 ({} 部)", total_deleted, cleaned_media));
        }
    }

    // 4. Optional auto-organize existing unorganized items
    if ap.auto_organize_library {
        if let Ok(all_media) = state.db.list_media().await {
            let unorganized_ids: Vec<i64> = all_media
                .into_iter()
                .filter(|m| m.library_path.is_some() && !m.naming_compliant)
                .take(10)
                .map(|m| m.id)
                .collect();
            if !unorganized_ids.is_empty() {
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            0.68,
                            &format!("步骤 4/6：自动整理 {} 部未规范命名媒体...", unorganized_ids.len()),
                            &format!("自动整理 {} 部待规范命名媒体", unorganized_ids.len()),
                        )
                        .await;
                }
                if let Ok(Json(res)) = batch_rename_media(
                    State(state.clone()),
                    Json(BatchRenameMediaInput {
                        ids: unorganized_ids,
                        dry_run: false,
                    }),
                )
                .await
                {
                    if res.succeeded > 0 {
                        summary_parts.push(format!("自动整理 {} 部", res.succeeded));
                    }
                }
            }
        }
    }

    // 5. Auto-grab missing subtitles (with 3-zone code score + gray-zone LLM review)
    if ap.auto_grab_subtitles {
        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(jid, 0.78, "步骤 5/6：自动抓取缺失中文字幕（三段分流 + 灰区 LLM）...", "开始巡检缺失中文字幕（最多 10 部）")
                .await;
        }
        let sub_job_id = state
            .db
            .start_job("subtitle", "Autopilot 自动抓取缺失字幕")
            .await
            .ok();
        if let Ok(res) = execute_auto_grab_subtitles(
            state.clone(),
            AutoGrabSubtitlesInput {
                ids: None,
                relative_paths: None,
                min_score: None,
                limit: Some(10),
                background: false,
                fallback_llm: Some(false),
            },
            sub_job_id,
        )
        .await
        {
            if res.downloaded > 0 {
                summary_parts.push(format!("抓取字幕 {} 部", res.downloaded));
            }
        }
    }

    // 6. Optional LLM bilingual ASS fallback (at most 1 missing movie or series per cycle to stay gentle on quota)
    if ap.auto_llm_translate_fallback
        && settings.subtitles.llm_enabled
        && settings.subtitles.has_llm_configured()
        && llm_guard::check_available(&settings.subtitles).is_ok()
    {
        if let Ok(all_media) = state.db.list_media().await {
            // 24-hour no-source cooldown: skip titles that already failed LLM translation with
            // "无法获取源字幕" within the last 24h so Autopilot stops spamming red failed jobs every hour.
            let recent_no_source_titles: HashSet<String> = sqlx::query_scalar::<_, String>(
                "SELECT title FROM activity_jobs
                 WHERE kind = 'llm'
                   AND status = 'failed'
                   AND COALESCE(error, '') LIKE '%无法获取源字幕%'
                   AND datetime(updated_at) >= datetime('now', '-24 hours')",
            )
            .fetch_all(state.db.pool())
            .await
            .unwrap_or_default()
            .into_iter()
            .collect();

            let mut pool: Vec<MediaItem> = all_media
                .into_iter()
                .filter(|m| {
                    m.subtitle_status == "missing"
                        && m.library_path.is_some()
                        && !recent_no_source_titles
                            .contains(&format!("LLM 双语翻译：{}", m.title))
                })
                .collect();
            // Prefer embedded-text movies first, then regular movies, then missing-episode TV series
            pool.sort_by_key(|m| {
                let has_emb = m
                    .subtitle_summary
                    .as_deref()
                    .map(|s| s.contains("可直接 LLM 翻译"))
                    .unwrap_or(false);
                if has_emb && m.media_type == "movie" {
                    0u8
                } else if m.media_type == "movie" {
                    1u8
                } else {
                    2u8
                }
            });
            if pool.len() > 1 {
                let offset = state
                    .subtitle_autopilot_cursor
                    .fetch_add(1, Ordering::Relaxed)
                    % pool.len();
                pool.rotate_left(offset);
            }
            if let Some(media) = pool.into_iter().next() {
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            0.92,
                            &format!("步骤 6/6：触发 LLM 双语翻译兜底《{}》...", media.title),
                            &format!(
                                "为缺中字作品《{}》({}) 启动后台 LLM 双语 ASS 兜底翻译",
                                media.title, media.media_type
                            ),
                        )
                        .await;
                }
                let _ = translate_subtitle(
                    State(state.clone()),
                    Json(TranslateSubtitleInput {
                        media_id: media.id,
                        relative_path: None,
                    }),
                )
                .await;
                summary_parts.push(format!("启动 LLM 翻译《{}》", media.title));
            }
        }
    }

    if need_jf_refresh && settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
        let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
        let _ = jf.refresh_library().await;
    }

    let final_summary = if summary_parts.is_empty() {
        "全自动巡检完成：媒体库健康，无待处理项".to_string()
    } else {
        format!("全自动巡检完成：{}", summary_parts.join(" · "))
    };
    if let Some(jid) = job_id {
        let _ = state
            .db
            .finish_job(jid, "completed", Some(&final_summary), None)
            .await;
    }
}

/// Safely removes repetitive numbered subtitle spam (e.g. `Movie.chi.0.ass` .. `Movie.chi.114.ass`)
/// recursively across `dir` and its season subdirectories (up to depth 4) ONLY when >= 5 numbered
/// copies of the same base stem exist in a folder, ALWAYS preserving video files and at least 1
/// clean unnumbered subtitle (or the first numbered one if no unnumbered exists).
fn cleanup_numbered_subtitle_spam_in_dir(dir: &std::path::Path) -> usize {
    use std::collections::BTreeMap;
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"^(.+?)\.(\d+)\.(ass|srt|ssa|vtt|webvtt|sub|idx)$").unwrap()
    });

    let mut stack: Vec<(PathBuf, usize)> = vec![(dir.to_path_buf(), 0)];
    let mut deleted = 0usize;

    while let Some((cur, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };

        let mut unnumbered_bases: HashSet<String> = HashSet::new();
        let mut numbered_groups: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();

        for entry in entries.flatten() {
            let p = entry.path();
            let fname = entry.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                let lower_dir = fname.to_ascii_lowercase();
                if depth < 4 && !fname.starts_with('.') && lower_dir != "metadata" {
                    stack.push((p, depth + 1));
                }
                continue;
            }
            if !p.is_file() || is_video_file(&p) {
                continue;
            }
            if let Some(caps) = re.captures(&fname) {
                let key = format!("{}.{}", &caps[1], &caps[3]).to_lowercase();
                numbered_groups.entry(key).or_default().push(p);
            } else {
                let lower = fname.to_lowercase();
                if [".ass", ".srt", ".ssa", ".vtt", ".webvtt"]
                    .iter()
                    .any(|ext| lower.ends_with(ext))
                {
                    unnumbered_bases.insert(lower);
                }
            }
        }

        for (base_key, mut paths) in numbered_groups {
            if paths.len() < 5 {
                continue;
            }
            paths.sort();
            // If a clean unnumbered subtitle with the same base exists, delete all numbered spam;
            // otherwise keep the first one and remove the rest.
            let skip_first = if unnumbered_bases.contains(&base_key) {
                0
            } else {
                1
            };
            for p in paths.into_iter().skip(skip_first) {
                if std::fs::remove_file(&p).is_ok() {
                    deleted += 1;
                }
            }
        }
    }
    deleted
}

/// Removes stale external Chinese subtitle sidecars (e.g. `.chi.srt`, `.zh-Hans.srt`, `.zh-Hant.ass`)
/// for the same video stem after writing a new canonical Chinese subtitle `keep_path`, preventing
/// multiple Chinese tracks from stacking up in Jellyfin. Never touches English/Japanese/other tracks.
fn remove_stale_chinese_subtitles_for_video(
    video_path: &std::path::Path,
    keep_path: &std::path::Path,
) -> usize {
    let Some(parent) = video_path.parent() else {
        return 0;
    };
    let Some(video_stem) = video_path.file_stem().and_then(|s| s.to_str()) else {
        return 0;
    };
    let prefix = format!("{video_stem}.");
    let Ok(entries) = std::fs::read_dir(parent) else {
        return 0;
    };
    let keep_name = keep_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");

    let mut removed = 0usize;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().into_owned();
        if fname == keep_name || !fname.starts_with(&prefix) {
            continue;
        }
        let Some(ext) = p.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !matches!(ext.to_ascii_lowercase().as_str(), "srt" | "ass" | "ssa" | "vtt") {
            continue;
        }
        // Extract middle language tokens between `<video_stem>.` and `.<ext>`
        let suffix_with_ext = &fname[prefix.len()..];
        let middle = suffix_with_ext
            .strip_suffix(&format!(".{ext}"))
            .unwrap_or(suffix_with_ext);
        // Protect generated `.llm.*` subtitles from ever being deleted or replaced (bazarr 0d90d28d)
        if middle.split('.').any(|tok| tok.eq_ignore_ascii_case("llm")) {
            continue;
        }
        let is_zh = middle.split('.').any(|tok| {
            let t = tok.trim().to_ascii_lowercase();
            matches!(
                t.as_str(),
                "zh" | "zh-hans"
                    | "zh-hant"
                    | "zh-cn"
                    | "zh-tw"
                    | "zh-hk"
                    | "chi"
                    | "zho"
                    | "chs"
                    | "cht"
                    | "sc"
                    | "tc"
                    | "cn"
                    | "gb"
                    | "big5"
                    | "bilingual"
                    | "chs&eng"
                    | "cht&eng"
            ) || t.contains("简")
                || t.contains("繁")
                || t.contains("双语")
        });
        if is_zh && std::fs::remove_file(&p).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[utoipa::path(post, path = "/api/downloads/grab", request_body = GrabReleaseInput, responses((status = 200, body = GrabReleaseResponse)))]
async fn grab_release(
    State(state): State<AppState>,
    Json(input): Json<GrabReleaseInput>,
) -> AppResult<Json<GrabReleaseResponse>> {
    let job_id = state
        .db
        .start_job("download", &format!("推送下载：{}", input.raw_title))
        .await
        .ok();
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TransmissionClient::new(state.http.clone(), settings.transmission);

    let added = match client
        .add_torrent(AddTorrentRequest {
            filename_or_magnet: input.download_url.clone(),
            download_dir: input.download_dir,
            labels: vec!["jellint".to_string()],
        })
        .await
    {
        Ok(a) => a,
        Err(err) => {
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .finish_job(jid, "failed", None, Some(&err.to_string()))
                    .await;
            }
            return Err(err);
        }
    };

    let task = state
        .db
        .record_download(
            &added.hash,
            client.kind(),
            input.media_id,
            input.season_number,
            input.episode_number,
            &input.raw_title,
            Some(&input.download_url),
        )
        .await?;

    if let Some(mid) = input.media_id {
        let _ = state
            .db
            .mark_media_requests_downloading(mid, &input.raw_title)
            .await;
    }

    if let Some(jid) = job_id {
        let _ = state
            .db
            .finish_job(
                jid,
                "completed",
                Some(&format!("已加入 Transmission ({})", added.hash)),
                None,
            )
            .await;
    }

    Ok(Json(GrabReleaseResponse { added, task }))
}

#[utoipa::path(get, path = "/api/unmatched", responses((status = 200, body = [UnmatchedFile])))]
async fn list_unmatched(State(state): State<AppState>) -> AppResult<Json<Vec<UnmatchedFile>>> {
    Ok(Json(state.db.list_unmatched().await?))
}

#[derive(Debug, Serialize, ToSchema)]
struct UnmatchedAiSuggestResult {
    item: UnmatchedFile,
    action: String,
    confidence: f64,
    used_llm: bool,
    destination_preview: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
struct ResolveUnmatchedInput {
    /// "organize" (hardlink/copy into library) or "ignore" (dismiss without touching torrent file)
    action: String,
    media_id: Option<i64>,
    season: Option<i64>,
    episode: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
struct ResolveUnmatchedResponse {
    ok: bool,
    action: String,
    destination: Option<String>,
    link_mode: Option<String>,
    message: String,
}

fn build_unmatched_destination(
    settings: &AppSettings,
    media: &MediaItem,
    season: Option<i64>,
    episode: Option<i64>,
    source_path: &std::path::Path,
) -> PathBuf {
    let ext = source_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mkv");
    let default_dest = build_destination_path(&settings.organizer, media, season, episode, ext);
    if media.media_type != "tv" {
        return default_dest;
    }
    if let Some(raw_lp) = media.library_path.as_deref().filter(|s| !s.trim().is_empty()) {
        let local_root = PathBuf::from(map_jellyfin_path_to_local(
            raw_lp,
            &settings.jellyfin.path_prefix,
            &settings.jellyfin.local_path_prefix,
        ));
        if local_root.is_dir() {
            let season_dir = default_dest
                .parent()
                .and_then(|p| p.file_name())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(format!("Season{:02}", season.unwrap_or(0))));
            if let Some(file_name) = default_dest.file_name() {
                return local_root.join(season_dir).join(file_name);
            }
        }
    }
    default_dest
}

async fn run_ai_suggest_for_unmatched(
    state: &AppState,
    settings: &AppSettings,
    item: &UnmatchedFile,
    tmdb_cache: &mut HashMap<
        i64,
        (
            Vec<crate::providers::tmdb::TmdbEpisodeSummary>,
            Vec<(i64, String, i64)>,
        ),
    >,
) -> AppResult<UnmatchedAiSuggestResult> {
    let all_media = state.db.list_media().await?;
    let media = if let Some(mid) = item.suggested_media_id {
        all_media.iter().find(|m| m.id == mid).cloned()
    } else {
        let lower_path = item.source_path.to_lowercase();
        all_media
            .iter()
            .find(|m| {
                let t = m.title.to_lowercase();
                let o = m.original_title.as_deref().unwrap_or("").to_lowercase();
                (t.chars().count() >= 2 && lower_path.contains(&t))
                    || (o.chars().count() >= 2 && lower_path.contains(&o))
            })
            .cloned()
    };

    let Some(media) = media else {
        return Err(AppError::BadRequest(
            "该文件尚未关联媒体库作品，请先在下拉框中选择对应作品后再尝试 LLM 识别".into(),
        ));
    };

    if !tmdb_cache.contains_key(&media.tmdb_id)
        && media.tmdb_id > 0
        && !settings.tmdb.api_key.trim().is_empty()
    {
        let tmdb = TmdbClient::new(state.http.clone(), settings.tmdb.clone());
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
        tmdb_cache.insert(media.tmdb_id, (specials, reg_seasons));
    }
    let (specials, reg_seasons) = tmdb_cache
        .get(&media.tmdb_id)
        .cloned()
        .unwrap_or_default();

    let src_path = PathBuf::from(&item.source_path);
    let src_for_scan = src_path.clone();
    let sibling_files = tokio::task::spawn_blocking(move || {
        let mut names = Vec::new();
        if let Some(parent) = src_for_scan.parent() {
            if let Ok(rd) = std::fs::read_dir(parent) {
                for entry in rd.flatten() {
                    if let Some(n) = entry.file_name().to_str() {
                        names.push(n.to_string());
                    }
                }
            }
        }
        names.sort();
        names
    })
    .await
    .unwrap_or_default();

    let reviewer = LlmReviewer::new(state.http.clone(), settings.subtitles.clone())
        .with_db(state.db.clone());
    let suggestion = reviewer
        .resolve_unmatched_episode(
            &media,
            &item.source_path,
            item.file_size,
            &sibling_files,
            &specials,
            &reg_seasons,
        )
        .await?;

    let prefix = if suggestion.used_llm {
        format!("AI 识别（{:.0}%）：", suggestion.confidence * 100.0)
    } else if suggestion.confidence > 0.0 {
        format!("TMDB 自动匹配（{:.0}%）：", suggestion.confidence * 100.0)
    } else {
        String::new()
    };
    let stored_reason = format!("{prefix}{}", suggestion.reason.trim());

    let updated = state
        .db
        .update_unmatched_suggestion(
            item.id,
            Some(media.id),
            suggestion.season,
            suggestion.episode,
            &stored_reason,
        )
        .await?;

    let destination_preview = if suggestion.action == "match"
        && (media.media_type == "movie"
            || (suggestion.season.is_some() && suggestion.episode.is_some_and(|e| e > 0)))
    {
        Some(
            build_unmatched_destination(
                settings,
                &media,
                suggestion.season,
                suggestion.episode,
                &src_path,
            )
            .to_string_lossy()
            .into_owned(),
        )
    } else {
        None
    };

    Ok(UnmatchedAiSuggestResult {
        item: updated,
        action: suggestion.action,
        confidence: suggestion.confidence,
        used_llm: suggestion.used_llm,
        destination_preview,
    })
}

async fn ai_suggest_unmatched(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<UnmatchedAiSuggestResult>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let item = state
        .db
        .get_unmatched_by_id(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("待确认记录 #{id} 不存在")))?;
    let mut cache = HashMap::new();
    let res = run_ai_suggest_for_unmatched(&state, &settings, &item, &mut cache).await?;
    Ok(Json(res))
}

async fn ai_suggest_all_unmatched(
    State(state): State<AppState>,
) -> AppResult<Json<Vec<UnmatchedAiSuggestResult>>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let items = state.db.list_unmatched().await?;
    let mut cache = HashMap::new();
    let mut results = Vec::with_capacity(items.len());
    for item in items {
        match run_ai_suggest_for_unmatched(&state, &settings, &item, &mut cache).await {
            Ok(r) => results.push(r),
            Err(e) => {
                results.push(UnmatchedAiSuggestResult {
                    item,
                    action: "unknown".to_string(),
                    confidence: 0.0,
                    used_llm: false,
                    destination_preview: None,
                });
                tracing::warn!(error = %e, "ai_suggest_all_unmatched item failed");
            }
        }
    }
    Ok(Json(results))
}

async fn resolve_unmatched(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<ResolveUnmatchedInput>,
) -> AppResult<Json<ResolveUnmatchedResponse>> {
    let item = state
        .db
        .get_unmatched_by_id(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("待确认记录 #{id} 不存在")))?;

    let action = input.action.trim().to_ascii_lowercase();
    if action == "ignore" {
        state.db.mark_unmatched_resolved(id).await?;
        if let Ok(mut guard) = state.disk_stats_cache.lock() {
            *guard = None;
        }
        return Ok(Json(ResolveUnmatchedResponse {
            ok: true,
            action: "ignore".to_string(),
            destination: None,
            link_mode: None,
            message: "已忽略并移出待确认队列（未删除原始做种文件）".to_string(),
        }));
    }

    if action != "organize" {
        return Err(AppError::BadRequest(format!("不支持的操作类型：{action}")));
    }

    let settings = state.db.get_app_settings(&state.config).await?;
    let media_id = input
        .media_id
        .or(item.suggested_media_id)
        .ok_or_else(|| AppError::BadRequest("请先选择归属的媒体库作品".into()))?;
    let media = state
        .db
        .get_media(media_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("媒体 #{media_id} 不存在")))?;

    let season = if media.media_type == "tv" {
        let s = input.season.or(item.suggested_season).unwrap_or(0);
        if s < 0 {
            return Err(AppError::BadRequest("季号不能为负数（特别篇请填 0）".into()));
        }
        Some(s)
    } else {
        None
    };
    let episode = if media.media_type == "tv" {
        let e = input
            .episode
            .or(item.suggested_episode)
            .ok_or_else(|| AppError::BadRequest("请填写集号（例如特别篇 S00E01 填 1）".into()))?;
        if e <= 0 {
            return Err(AppError::BadRequest("集号必须大于 0".into()));
        }
        Some(e)
    } else {
        None
    };

    let src = PathBuf::from(&item.source_path);
    if !src.exists() {
        return Err(AppError::NotFound(format!(
            "源文件已不存在：{}（如已手动移走可直接点「忽略」）",
            item.source_path
        )));
    }

    let dest = build_unmatched_destination(&settings, &media, season, episode, &src);
    let src_c = src.clone();
    let dest_c = dest.clone();
    let prefer_hardlink = settings.organizer.prefer_hardlink;
    let mode = tokio::task::spawn_blocking(move || {
        crate::engine::organizer::place_media_file(&src_c, &dest_c, prefer_hardlink)
    })
        .await
        .map_err(|e| AppError::Internal(format!("硬链入库线程异常: {e}")))??;

    state.db.mark_unmatched_resolved(id).await?;
    if let Ok(mut guard) = state.disk_stats_cache.lock() {
        *guard = None;
    }

    // Trigger background Jellyfin scan so the new Special/Episode shows up automatically
    if !settings.jellyfin.url.trim().is_empty() && !settings.jellyfin.api_key.trim().is_empty() {
        let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin.clone());
        let jf_item_id = media.jellyfin_item_id.clone();
        tokio::spawn(async move {
            let _ = jf.refresh_item_or_library(jf_item_id.as_deref()).await;
        });
    }

    let mode_label = match mode {
        crate::engine::organizer::LinkMode::Hardlink => "硬链（零空间）",
        crate::engine::organizer::LinkMode::Copy => "跨盘复制",
    };
    let dest_str = dest.to_string_lossy().into_owned();
    Ok(Json(ResolveUnmatchedResponse {
        ok: true,
        action: "organize".to_string(),
        destination: Some(dest_str.clone()),
        link_mode: Some(mode_label.to_string()),
        message: format!("已{mode_label}入库至：{dest_str}"),
    }))
}

#[utoipa::path(get, path = "/api/jellyfin/libraries", responses((status = 200, body = [JellyfinLibrary])))]
async fn list_jellyfin_libraries(
    State(state): State<AppState>,
) -> AppResult<Json<Vec<JellyfinLibrary>>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
    Ok(Json(jf.list_libraries().await?))
}

#[utoipa::path(post, path = "/api/jellyfin/sync", responses((status = 200, body = JellyfinSyncResponse)))]
async fn sync_jellyfin_library(
    State(state): State<AppState>,
) -> AppResult<Json<JellyfinSyncResponse>> {
    Ok(Json(sync_jellyfin_library_with_job(state, None).await?))
}

async fn sync_jellyfin_library_with_job(
    state: AppState,
    reuse_job_id: Option<i64>,
) -> AppResult<JellyfinSyncResponse> {
    let job_id = acquire_or_reset_job(
        &state.db,
        reuse_job_id,
        "sync",
        "同步 Jellyfin 已有媒体库",
    )
    .await;
    let settings = state.db.get_app_settings(&state.config).await?;
    if let Some(jid) = job_id {
        let _ = state
            .db
            .update_job_step(jid, 0.2, "正在向 Jellyfin 拉取电影、剧集与字幕轨道...", "连接 Jellyfin API 拉取媒体目录与媒体流")
            .await;
    }
    let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin.clone());
    let items = match jf
        .fetch_library_catalog(&settings.jellyfin.excluded_library_ids)
        .await
    {
        Ok(v) => v,
        Err(err) => {
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .finish_job(jid, "failed", None, Some(&err.to_string()))
                    .await;
            }
            return Err(err);
        }
    };
    if let Some(jid) = job_id {
        let _ = state
            .db
            .update_job_step(
                jid,
                0.65,
                &format!("拉取到 {} 部作品，正在体检字幕与命名规范...", items.len()),
                &format!("已获取 {} 部作品，开始对比本地磁盘路径并写入 SQLite", items.len()),
            )
            .await;
    }

    let mut movies = 0usize;
    let mut series = 0usize;
    let mut missing_subtitles = 0usize;
    let mut needs_rename = 0usize;
    let mut active_jf_ids = HashSet::with_capacity(items.len());

    let existing_by_key: HashMap<(i64, String), MediaItem> = state
        .db
        .list_media()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|m| ((m.tmdb_id, m.media_type.clone()), m))
        .collect();

    let local_prefix = settings.jellyfin.local_path_prefix.trim();
    let local_mount_healthy =
        !local_prefix.is_empty() && std::path::Path::new(local_prefix).exists();

    for item in &items {
        let jf_local_path = item.library_path.as_deref().map(|p| {
            map_jellyfin_path_to_local(
                p,
                &settings.jellyfin.path_prefix,
                &settings.jellyfin.local_path_prefix,
            )
        });
        let (mut compliant, suggested) = audit_existing_naming(
            &settings.organizer,
            item.tmdb_id,
            &item.media_type,
            &item.title,
            item.original_title.as_deref(),
            item.year,
            item.is_anime,
            jf_local_path.as_deref(),
        );

        // Guard against stale Jellyfin cache after a rename/rebind/delete:
        // If Jellyfin's reported path no longer exists on disk, prefer the real existing path
        // (either our suggested target path or previously recorded local library_path).
        let mut effective_path = jf_local_path;
        let jf_exists = effective_path
            .as_deref()
            .map(|p| std::path::Path::new(p).exists())
            .unwrap_or(false);
        if !jf_exists {
            if let Some(sug) = suggested.as_deref() {
                if std::path::Path::new(sug).exists() {
                    effective_path = Some(sug.to_string());
                    compliant = true;
                }
            }
            if !compliant {
                if let Some(prev) = existing_by_key.get(&(item.tmdb_id, item.media_type.clone())) {
                    if let Some(prev_path) = prev.library_path.as_deref() {
                        if std::path::Path::new(prev_path).exists() {
                            effective_path = Some(prev_path.to_string());
                            let (prev_ok, _) = audit_existing_naming(
                                &settings.organizer,
                                item.tmdb_id,
                                &item.media_type,
                                &item.title,
                                item.original_title.as_deref(),
                                item.year,
                                item.is_anime,
                                Some(prev_path),
                            );
                            compliant = prev_ok;
                        }
                    }
                }
            }
        }

        // If the NAS mount is healthy yet neither Jellyfin's path nor any fallback path exists on
        // disk, skip this stale Jellyfin ghost entry so deleted/rebound items never resurrect.
        if local_mount_healthy {
            if let Some(eff_p) = effective_path.as_deref() {
                if eff_p.starts_with(local_prefix) && !std::path::Path::new(eff_p).exists() {
                    tracing::debug!(
                        title = %item.title,
                        path = %eff_p,
                        "skipping stale Jellyfin ghost item whose path no longer exists on disk"
                    );
                    continue;
                }
            }
        }

        active_jf_ids.insert(item.jellyfin_id.clone());

        let mut effective_sub_status = item.subtitle_status.clone();
        let mut effective_sub_summary = item.subtitle_summary.clone();
        if effective_sub_status == "missing" {
            if let Some(ref eff_p) = effective_path {
                let mapped_local = PathBuf::from(map_jellyfin_path_to_local(
                    eff_p,
                    &settings.jellyfin.path_prefix,
                    &settings.jellyfin.local_path_prefix,
                ));
                if item.media_type == "tv" && mapped_local.is_dir() {
                    let eps = tokio::task::spawn_blocking(move || scan_series_episodes(&mapped_local))
                        .await
                        .unwrap_or_default();
                    if !eps.is_empty() {
                        let total = eps.len();
                        let covered = eps.iter().filter(|e| e.has_chinese_sub).count();
                        let llm_cnt = eps.iter().filter(|e| e.has_llm_sub).count();
                        if covered >= total {
                            effective_sub_status = if llm_cnt == total {
                                "llm".to_string()
                            } else {
                                "external".to_string()
                            };
                            effective_sub_summary =
                                format!("已覆盖 {covered}/{total} 集（本地磁盘校验）");
                        } else {
                            effective_sub_summary = format_missing_episodes_summary(&eps, None);
                        }
                    }
                } else if item.media_type == "movie" && mapped_local.is_file() {
                    let (has_zh, has_llm, has_hardcoded) = tokio::task::spawn_blocking(move || {
                        let (zh, llm) = video_sidecar_chinese_status(&mapped_local);
                        let hard = !zh && has_hardcoded_chinese_fansub_mp4(&mapped_local);
                        (zh, llm, hard)
                    })
                    .await
                    .unwrap_or((false, false, false));
                    if has_zh {
                        effective_sub_status = if has_llm {
                            "llm".to_string()
                        } else {
                            "external".to_string()
                        };
                        effective_sub_summary = "已覆盖外挂中文字幕（本地磁盘校验）".to_string();
                    } else if has_hardcoded {
                        effective_sub_status = "embedded".to_string();
                        effective_sub_summary = "已有内嵌中字（硬字幕 MP4）".to_string();
                    }
                }
            }
        }

        let saved = state
            .db
            .upsert_jellyfin_media(
                item.tmdb_id,
                &item.media_type,
                &item.title,
                item.original_title.as_deref(),
                item.year,
                item.overview.as_deref(),
                item.is_anime,
                &item.jellyfin_id,
                effective_path.as_deref(),
                &effective_sub_status,
                Some(&effective_sub_summary),
                compliant,
                suggested.as_deref(),
            )
            .await?;

        if item.media_type == "movie" {
            movies += 1;
        } else {
            series += 1;
        }
        if saved.subtitle_status == "missing" {
            missing_subtitles += 1;
        }
        if !compliant {
            needs_rename += 1;
        }
    }

    // Prune stale Jellyfin-only rows (e.g. from newly excluded libraries) that have no requests/downloads
    if let Ok(existing) = state.db.list_media().await {
        for row in existing {
            if let Some(jf_id) = row.jellyfin_item_id {
                if !active_jf_ids.contains(&jf_id) {
                    let _ = sqlx::query(
                        "DELETE FROM media_items
                         WHERE id = ?
                           AND NOT EXISTS (SELECT 1 FROM requests WHERE media_id = media_items.id)
                           AND NOT EXISTS (SELECT 1 FROM download_tasks WHERE media_id = media_items.id)",
                    )
                    .bind(row.id)
                    .execute(state.db.pool())
                    .await;
                }
            }
        }
    }

    if let Some(jid) = job_id {
        let _ = state
            .db
            .finish_job(
                jid,
                "completed",
                Some(&format!(
                    "同步 {} 部（电影 {} / 剧集 {}），缺中字 {}，待整理 {}",
                    items.len(),
                    movies,
                    series,
                    missing_subtitles,
                    needs_rename
                )),
                None,
            )
            .await;
    }

    if let Ok(mut guard) = state.disk_stats_cache.lock() {
        *guard = None;
    }

    Ok(JellyfinSyncResponse {
        total_synced: items.len(),
        movies,
        series,
        missing_subtitles,
        needs_rename,
    })
}

fn collect_sibling_subtitle_moves(
    src_video: &std::path::Path,
    dst_video: &std::path::Path,
    moves: &mut Vec<RenameMoveItem>,
) {
    let (Some(src_parent), Some(src_stem), Some(dst_parent), Some(dst_stem)) = (
        src_video.parent(),
        src_video.file_stem().and_then(|s| s.to_str()),
        dst_video.parent(),
        dst_video.file_stem().and_then(|s| s.to_str()),
    ) else {
        return;
    };

    let Ok(entries) = std::fs::read_dir(src_parent) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p == src_video || !p.is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().into_owned();
        let lower = fname.to_lowercase();
        let is_sub = [".ass", ".srt", ".ssa", ".vtt", ".sub", ".idx"]
            .iter()
            .any(|ext| lower.ends_with(ext));
        if is_sub && fname.starts_with(src_stem) {
            let suffix = &fname[src_stem.len()..];
            let sub_dst = dst_parent.join(format!("{dst_stem}{suffix}"));
            if p != sub_dst {
                moves.push(RenameMoveItem {
                    from: p.to_string_lossy().into_owned(),
                    to: sub_dst.to_string_lossy().into_owned(),
                });
            }
        }
    }
}

fn collect_all_videos(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if is_video_file(&p) && !is_sample_or_extra(&p) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Plans rename moves for a Movie (file + sibling subtitles) OR recursively for a TV Series
/// (every episode video file inside the series folder + sibling subtitles, skipping unparseable files safely).
/// Returns `(target_root_path, source_exists, moves, skipped_episode_count)`.
fn plan_media_rename_moves(
    media: &MediaItem,
    seasons: &[Season],
    settings: &AppSettings,
    override_target: Option<String>,
) -> AppResult<(String, bool, Vec<RenameMoveItem>, usize)> {
    let raw_source = media
        .library_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("media item has no library_path recorded".into()))?;
    let source_str = map_jellyfin_path_to_local(
        raw_source,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    );

    let target_str = override_target
        .or_else(|| media.suggested_path.clone())
        .ok_or_else(|| AppError::BadRequest("no target_path available".into()))?;

    let src = PathBuf::from(&source_str);
    let dst = PathBuf::from(&target_str);
    let source_exists = src.exists();

    if media.media_type == "movie" {
        let mut moves = Vec::new();
        if src != dst {
            moves.push(RenameMoveItem {
                from: src.to_string_lossy().into_owned(),
                to: dst.to_string_lossy().into_owned(),
            });
        }
        if source_exists {
            collect_sibling_subtitle_moves(&src, &dst, &mut moves);
        }
        return Ok((target_str, source_exists, moves, 0));
    }

    // TV Series / Anime: inspect every video file inside the series directory
    if !source_exists {
        return Ok((
            target_str,
            false,
            vec![RenameMoveItem {
                from: src.to_string_lossy().into_owned(),
                to: dst.to_string_lossy().into_owned(),
            }],
            0,
        ));
    }

    let videos = collect_all_videos(&src);
    if videos.is_empty() {
        let mut moves = Vec::new();
        if src != dst {
            moves.push(RenameMoveItem {
                from: src.to_string_lossy().into_owned(),
                to: dst.to_string_lossy().into_owned(),
            });
        }
        return Ok((target_str, true, moves, 0));
    }

    let mut moves = Vec::new();
    let mut skipped = 0usize;
    let mut seen_targets = HashSet::new();

    for video in videos {
        let fname = video
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        let ext = video
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mkv");

        let parsed = parse_release_title(fname);
        let season_num = parsed
            .season
            .map(i64::from)
            .or_else(|| infer_season_from_path(&video))
            .unwrap_or(1);

        let raw_ep = parsed.episode.map(i64::from);
        let offset = seasons
            .iter()
            .find(|s| s.season_number == season_num)
            .map(|s| s.episode_offset)
            .unwrap_or(0);
        let mapped_ep = raw_ep.and_then(|e| apply_episode_offset(e, offset));

        let Some(ep_num) = mapped_ep else {
            skipped += 1;
            continue;
        };

        let ep_dst = build_destination_path(
            &settings.organizer,
            media,
            Some(season_num),
            Some(ep_num),
            ext,
        );

        let ep_dst_str = ep_dst.to_string_lossy().into_owned();
        if !seen_targets.insert(ep_dst_str.clone()) {
            // Avoid two duplicate video encodes colliding onto the same SxxExx target
            skipped += 1;
            continue;
        }

        if video != ep_dst {
            moves.push(RenameMoveItem {
                from: video.to_string_lossy().into_owned(),
                to: ep_dst_str,
            });
        }
        collect_sibling_subtitle_moves(&video, &ep_dst, &mut moves);
    }

    Ok((target_str, true, moves, skipped))
}

fn execute_rename_moves(moves: &[RenameMoveItem], cleanup_source_dir: Option<&std::path::Path>) -> AppResult<()> {
    for mv in moves {
        let from_p = PathBuf::from(&mv.from);
        let to_p = PathBuf::from(&mv.to);
        if from_p == to_p {
            continue;
        }
        if let Some(parent) = to_p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if let Err(_rename_err) = std::fs::rename(&from_p, &to_p) {
            if from_p.is_file() {
                std::fs::copy(&from_p, &to_p)?;
                std::fs::remove_file(&from_p)?;
            } else {
                return Err(AppError::Internal(format!(
                    "跨文件系统移动目录失败：{} -> {}",
                    mv.from, mv.to
                )));
            }
        }
    }
    if let Some(old_dir) = cleanup_source_dir {
        if old_dir.is_dir() {
            cleanup_empty_dirs(old_dir);
        }
    }
    Ok(())
}

#[utoipa::path(post, path = "/api/media/{id}/rename", request_body = RenameMediaInput, responses((status = 200, body = RenameMediaResponse)))]
async fn rename_media(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<RenameMediaInput>,
) -> AppResult<Json<RenameMediaResponse>> {
    let media = state
        .db
        .get_media(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{id} not found")))?;
    let seasons = state.db.list_seasons(id).await.unwrap_or_default();
    let settings = state.db.get_app_settings(&state.config).await?;
    let (target_str, source_exists, moves, skipped) =
        plan_media_rename_moves(&media, &seasons, &settings, input.target_path)?;

    if input.dry_run {
        let dst_already_exists = std::path::Path::new(&target_str).exists();
        let message = if !source_exists && dst_already_exists {
            let _ = state.db.mark_media_renamed(id, &target_str).await;
            "目标规范路径已存在于磁盘（重命名已完成，等待 Jellyfin 后台扫描更新，已自动修正状态）"
                .to_string()
        } else if !source_exists {
            format!(
                "当前主机找不到源路径 `{}`（请检查 Jellyfin 路径前缀映射）",
                moves.first().map(|m| m.from.as_str()).unwrap_or("")
            )
        } else if moves.is_empty() {
            if !media.naming_compliant {
                let _ = state.db.mark_media_renamed(id, &target_str).await;
            }
            if skipped > 0 {
                format!("无可自动重命名的文件（已安全跳过 {skipped} 个无法解析集数的文件）")
            } else {
                "该目录及内部全部文件均已符合当前命名模板，无需改动".to_string()
            }
        } else if skipped > 0 {
            format!(
                "预览完成：将移动 {} 个视频/字幕文件（已安全跳过 {} 个无法解析集数的文件）",
                moves.len(),
                skipped
            )
        } else {
            format!("预览完成：将移动 {} 个文件/目录（尚未修改磁盘）", moves.len())
        };
        return Ok(Json(RenameMediaResponse {
            dry_run: true,
            executed: false,
            source_exists,
            moves,
            message,
        }));
    }

    if !source_exists {
        return Err(AppError::BadRequest("源路径不存在，无法重命名".into()));
    }

    let old_dir_cleanup = media.library_path.as_deref().map(|p| {
        PathBuf::from(map_jellyfin_path_to_local(
            p,
            &settings.jellyfin.path_prefix,
            &settings.jellyfin.local_path_prefix,
        ))
    });
    execute_rename_moves(&moves, old_dir_cleanup.as_deref())?;
    state.db.mark_media_renamed(id, &target_str).await?;
    if let Ok(mut guard) = state.disk_stats_cache.lock() {
        *guard = None;
    }

    if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
        let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
        let _ = jf.refresh_library().await;
    }

    if !input.dry_run {
        if let Ok(jid) = state
            .db
            .start_job("organize", &format!("整理重命名：{}", media.title))
            .await
        {
            let _ = state
                .db
                .finish_job(
                    jid,
                    "completed",
                    Some(&format!("移动 {} 个文件，跳过 {} 个", moves.len(), skipped)),
                    None,
                )
                .await;
        }
    }

    Ok(Json(RenameMediaResponse {
        dry_run: false,
        executed: true,
        source_exists: true,
        moves,
        message: format!(
            "重命名整理完成（移动成功，安全跳过 {skipped} 个未识别文件），已通知 Jellyfin 后台刷新"
        ),
    }))
}

#[utoipa::path(post, path = "/api/media/batch-rename", request_body = BatchRenameMediaInput, responses((status = 200, body = BatchRenameMediaResponse)))]
async fn batch_rename_media(
    State(state): State<AppState>,
    Json(input): Json<BatchRenameMediaInput>,
) -> AppResult<Json<BatchRenameMediaResponse>> {
    if input.ids.is_empty() {
        return Err(AppError::BadRequest("请至少选择一条媒体记录".into()));
    }

    let job_id = if !input.dry_run {
        state
            .db
            .start_job("organize", &format!("批量整理 {} 部媒体", input.ids.len()))
            .await
            .ok()
    } else {
        None
    };

    let settings = state.db.get_app_settings(&state.config).await?;
    let total_req = input.ids.len().max(1);
    let mut items = Vec::with_capacity(input.ids.len());
    let mut succeeded = 0usize;
    let mut failed = 0usize;

    for (idx, id) in input.ids.into_iter().enumerate() {
        let Some(media) = state.db.get_media(id).await? else {
            failed += 1;
            items.push(BatchRenameItemResult {
                media_id: id,
                title: format!("#{id}"),
                ok: false,
                source_exists: false,
                moves: vec![],
                message: "未找到对应媒体记录".into(),
            });
            continue;
        };
        let seasons = state.db.list_seasons(id).await.unwrap_or_default();

        let planned = match plan_media_rename_moves(&media, &seasons, &settings, None) {
            Ok(p) => p,
            Err(err) => {
                failed += 1;
                items.push(BatchRenameItemResult {
                    media_id: id,
                    title: media.title,
                    ok: false,
                    source_exists: false,
                    moves: vec![],
                    message: err.to_string(),
                });
                continue;
            }
        };

        let (target_str, source_exists, moves, skipped) = planned;
        if input.dry_run {
            let actionable = source_exists && !moves.is_empty();
            if actionable {
                succeeded += 1;
            } else {
                failed += 1;
            }
            items.push(BatchRenameItemResult {
                media_id: id,
                title: media.title,
                ok: actionable,
                source_exists,
                message: if actionable {
                    if skipped > 0 {
                        format!("就绪：{} 个文件（跳过 {}）", moves.len(), skipped)
                    } else {
                        format!("就绪：{} 个文件/目录", moves.len())
                    }
                } else if source_exists {
                    "已全部规范，无需移动".into()
                } else {
                    "本机未找到源路径".into()
                },
                moves,
            });
            continue;
        }

        if !source_exists || moves.is_empty() {
            failed += 1;
            items.push(BatchRenameItemResult {
                media_id: id,
                title: media.title,
                ok: false,
                source_exists,
                moves,
                message: if !source_exists {
                    "本机未找到源路径，已跳过".into()
                } else {
                    "无需移动，已跳过".into()
                },
            });
            continue;
        }

        let old_dir_cleanup = media.library_path.as_deref().map(|p| {
            PathBuf::from(map_jellyfin_path_to_local(
                p,
                &settings.jellyfin.path_prefix,
                &settings.jellyfin.local_path_prefix,
            ))
        });

        match execute_rename_moves(&moves, old_dir_cleanup.as_deref()) {
            Ok(()) => {
                state.db.mark_media_renamed(id, &target_str).await?;
                succeeded += 1;
                if let Some(jid) = job_id {
                    let pct = (idx + 1) as f64 / total_req as f64;
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            pct,
                            &format!("整理中 ({}/{total_req})：{}", idx + 1, media.title),
                            &format!("({}/{total_req}) ✓ {}：移动 {} 个文件", idx + 1, media.title, moves.len()),
                        )
                        .await;
                }
                items.push(BatchRenameItemResult {
                    media_id: id,
                    title: media.title,
                    ok: true,
                    source_exists: true,
                    moves,
                    message: if skipped > 0 {
                        format!("已完成（安全跳过 {skipped} 个）")
                    } else {
                        "已完成".into()
                    },
                });
            }
            Err(err) => {
                failed += 1;
                if let Some(jid) = job_id {
                    let pct = (idx + 1) as f64 / total_req as f64;
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            pct,
                            &format!("整理中 ({}/{total_req})：{} 失败", idx + 1, media.title),
                            &format!("({}/{total_req}) ✗ {}：{}", idx + 1, media.title, err),
                        )
                        .await;
                }
                items.push(BatchRenameItemResult {
                    media_id: id,
                    title: media.title,
                    ok: false,
                    source_exists: true,
                    moves,
                    message: err.to_string(),
                });
            }
        }
    }

    if !input.dry_run
        && succeeded > 0
        && settings.jellyfin.auto_refresh
        && !settings.jellyfin.url.trim().is_empty()
    {
        let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
        let _ = jf.refresh_library().await;
    }

    if let Some(jid) = job_id {
        let _ = state
            .db
            .finish_job(
                jid,
                "completed",
                Some(&format!("成功 {} 部，失败/跳过 {} 部", succeeded, failed)),
                None,
            )
            .await;
    }

    Ok(Json(BatchRenameMediaResponse {
        dry_run: input.dry_run,
        total: items.len(),
        succeeded,
        failed,
        items,
    }))
}

#[utoipa::path(get, path = "/api/subtitles/search", responses((status = 200, body = [SubtitleCandidate])))]
async fn search_subtitles(
    State(state): State<AppState>,
    Query(params): Query<SubtitleSearchParams>,
) -> AppResult<Json<Vec<SubtitleCandidate>>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let lang_mode = params.lang.as_deref().unwrap_or("zh");
    let languages = match lang_mode {
        "en" => vec!["en".to_string()],
        "all" => vec!["zh-Hans".to_string(), "zh-Hant".to_string(), "en".to_string()],
        _ => settings.subtitles.languages.clone(),
    };
    let include_r3sub = lang_mode != "en";

    let target_media = match params.media_id {
        Some(mid) if mid > 0 => state.db.get_media(mid).await.ok().flatten(),
        _ => None,
    };
    let effective_tmdb_id = params
        .tmdb_id
        .filter(|id| *id > 0)
        .or_else(|| target_media.as_ref().map(|m| m.tmdb_id).filter(|id| *id > 0));
    let effective_media_type = params
        .media_type
        .clone()
        .or_else(|| target_media.as_ref().map(|m| m.media_type.clone()))
        .or_else(|| (params.season.is_some() || params.episode.is_some()).then(|| "tv".to_string()));

    let multi_titles = match effective_tmdb_id {
        Some(tid) => {
            let mt = effective_media_type.as_deref().unwrap_or("movie");
            resolve_multilingual_titles(&state, &settings, mt, tid).await
        }
        None => None,
    };
    let imdb_id = multi_titles
        .as_ref()
        .and_then(|m| m.imdb_id.clone())
        .or(match effective_tmdb_id {
            Some(tid) => {
                let mt = effective_media_type.as_deref().unwrap_or("movie");
                resolve_imdb_id(&state, &settings, mt, tid).await
            }
            None => None,
        });

    let mut ep_sub_titles: Vec<String> = Vec::new();
    if let (Some(ref m), Some(rel)) = (
        &target_media,
        params.relative_path.as_deref().map(str::trim).filter(|s| !s.is_empty()),
    ) {
        if let Some(raw_lp) = m.library_path.as_deref().filter(|p| !p.trim().is_empty()) {
            let base = PathBuf::from(map_jellyfin_path_to_local(
                raw_lp,
                &settings.jellyfin.path_prefix,
                &settings.jellyfin.local_path_prefix,
            ));
            let ep_path = base.join(rel);
            ep_sub_titles = extract_sub_series_title_from_path(&ep_path);
        }
    }

    let mut extra_refs: Vec<&str> = Vec::new();
    if let Some(ref m) = target_media {
        extra_refs.push(m.title.as_str());
        if let Some(ref orig) = m.original_title {
            extra_refs.push(orig.as_str());
        }
    }
    for st in &ep_sub_titles {
        extra_refs.push(st.as_str());
    }
    let (mut primary_title, mut alt_titles) =
        build_multilingual_query_titles(&params.title, &extra_refs, multi_titles.as_ref(), lang_mode);
    append_season_arc_titles(
        &primary_title,
        &mut alt_titles,
        multi_titles.as_ref(),
        params.season,
    );
    if let Some(kw) = params.keyword.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if !kw.eq_ignore_ascii_case(&primary_title) {
            alt_titles.insert(0, primary_title);
            primary_title = kw.to_string();
        }
    }

    let query = SubtitleSearchQuery {
        tmdb_id: effective_tmdb_id,
        imdb_id,
        media_type: effective_media_type,
        title: primary_title,
        alt_titles,
        season: params.season,
        episode: params.episode,
        languages,
    };

    let selected_providers: Option<HashSet<String>> = params
        .providers
        .as_deref()
        .map(|raw| {
            raw.split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect::<HashSet<_>>()
        })
        .filter(|set| !set.is_empty());
    let allow_prov = |name: &str| -> bool {
        selected_providers
            .as_ref()
            .is_none_or(|set| set.contains(name))
    };

    let subdl = SubDlProvider::new(state.http.clone(), settings.subtitles.subdl_api_key.clone());
    let opensub = OpenSubtitlesProvider::new(
        state.http.clone(),
        settings.subtitles.opensubtitles_api_key.clone(),
    );
    let opensub_pub = OpenSubtitlesPublicProvider::new(state.http.clone());
    let tsukihime = TsukiHimeProvider::new(state.http.clone());
    let r3sub = R3SubProvider::new(state.http.clone()).with_proxy_and_auth(
        settings.subtitles.r3sub_proxy_url.clone(),
        settings.subtitles.r3sub_username.clone(),
        settings.subtitles.r3sub_password.clone(),
    );
    let xunlei = XunleiProvider::new(state.http.clone());
    let tosho = AnimeToshoProvider::new(state.http.clone());
    let subhd = SubhdProvider::new(
        state.http.clone(),
        settings.subtitles.clone(),
        state.config.cache_dir(),
    );
    let assrt = AssrtProvider::new(state.http.clone(), settings.subtitles.assrt_token.clone());
    let zimuku = ZimukuProvider::new(state.http.clone(), settings.subtitles.zimuku_enabled);
    let subcat =
        SubtitleCatProvider::new(state.http.clone(), settings.subtitles.subtitlecat_enabled);

    let (
        subdl_res,
        opensub_res,
        opensub_pub_res,
        tsukihime_res,
        r3sub_res,
        xunlei_res,
        tosho_res,
        subhd_res,
        assrt_res,
        zimuku_res,
        subcat_res,
    ) = tokio::join!(
        async { if allow_prov("subdl") { subdl.search(&query).await } else { Ok(vec![]) } },
        async { if allow_prov("opensubtitles") { opensub.search(&query).await } else { Ok(vec![]) } },
        async { if allow_prov("opensubtitles_v3") { opensub_pub.search(&query).await } else { Ok(vec![]) } },
        async { if allow_prov("tsukihime") { tsukihime.search(&query).await } else { Ok(vec![]) } },
        async { if include_r3sub && allow_prov("r3sub") { r3sub.search(&query).await } else { Ok(vec![]) } },
        async { if allow_prov("xunlei") { xunlei.search(&query).await } else { Ok(vec![]) } },
        async { if allow_prov("animetosho") { tosho.search(&query).await } else { Ok(vec![]) } },
        async { if allow_prov("subhd") { subhd.search(&query).await } else { Ok(vec![]) } },
        async { if allow_prov("assrt") { assrt.search(&query).await } else { Ok(vec![]) } },
        async { if allow_prov("zimuku") { zimuku.search(&query).await } else { Ok(vec![]) } },
        async { if allow_prov("subtitlecat") { subcat.search(&query).await } else { Ok(vec![]) } },
    );

    let mut results = Vec::new();
    let mut seen_keys = HashSet::new();
    for (provider, res) in [
        ("subhd", subhd_res),
        ("assrt", assrt_res),
        ("zimuku", zimuku_res),
        ("r3sub", r3sub_res),
        ("opensubtitles", opensub_res),
        ("opensubtitles_v3", opensub_pub_res),
        ("tsukihime", tsukihime_res),
        ("xunlei", xunlei_res),
        ("subdl", subdl_res),
        ("animetosho", tosho_res),
        ("subtitlecat", subcat_res),
    ] {
        match res {
            Ok(items) => {
                for item in items {
                    let key = canonical_subtitle_rejection_key(
                        &item.provider,
                        &item.id,
                        &item.download_url,
                    );
                    if seen_keys.insert(key) {
                        results.push(item);
                    }
                }
            }
            Err(err) => tracing::warn!(provider, error = %err, "subtitle provider search failed"),
        }
    }

    // Annotate candidates previously rejected for this exact video file (version-aware negative cache)
    if let Some(ref media) = target_media {
        if let Some(raw_path) = media.library_path.as_deref().filter(|p| !p.trim().is_empty()) {
            let local_media_path = PathBuf::from(map_jellyfin_path_to_local(
                raw_path,
                &settings.jellyfin.path_prefix,
                &settings.jellyfin.local_path_prefix,
            ));
            let video_file = if let Some(ref rel) = params.relative_path {
                resolve_safe_relative_video(&local_media_path, rel).ok()
            } else if local_media_path.is_file() {
                Some(local_media_path.clone())
            } else if local_media_path.is_dir() {
                find_video_in_dir(&local_media_path, params.episode)
            } else {
                None
            };
            if let Some(fp) = video_file.as_deref().and_then(compute_video_fingerprint) {
                if let Ok(rejections) = state
                    .db
                    .list_subtitle_rejections_for_video(&fp, SUBTITLE_VERIFIER_VERSION)
                    .await
                {
                    let rej_map: HashMap<String, (String, String)> = rejections
                        .into_iter()
                        .map(|r| (r.candidate_key, (r.reason, r.source)))
                        .collect();
                    for cand in &mut results {
                        let key = canonical_subtitle_rejection_key(
                            &cand.provider,
                            &cand.id,
                            &cand.download_url,
                        );
                        if let Some((reason, source)) = rej_map.get(&key) {
                            cand.rejected = true;
                            cand.rejection_reason = Some(reason.clone());
                            cand.rejection_source = Some(source.clone());
                        }
                    }
                }
            }
        }
    }

    // Sort active (non-rejected) candidates first by score desc, sinking rejected ones to the bottom
    results.sort_by(|a, b| a.rejected.cmp(&b.rejected).then_with(|| b.score.cmp(&a.score)));
    Ok(Json(results))
}

async fn reject_subtitle_candidate(
    State(state): State<AppState>,
    Json(input): Json<RejectSubtitleInput>,
) -> AppResult<Json<RejectSubtitleResponse>> {
    let media = state
        .db
        .get_media(input.media_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{} not found", input.media_id)))?;
    let settings = state.db.get_app_settings(&state.config).await?;
    let raw_path = media
        .library_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("该媒体无本地路径".into()))?;
    let local_media_path = PathBuf::from(map_jellyfin_path_to_local(
        raw_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));
    let video_file = if let Some(ref rel) = input.relative_path {
        Some(resolve_safe_relative_video(&local_media_path, rel)?)
    } else if local_media_path.is_file() {
        Some(local_media_path.clone())
    } else {
        find_video_in_dir(&local_media_path, input.episode)
    };
    let fp = video_file
        .as_deref()
        .and_then(compute_video_fingerprint)
        .ok_or_else(|| AppError::BadRequest("找不到目标视频文件，无法绑定拉黑指纹".into()))?;
    let key = canonical_subtitle_rejection_key(
        &input.provider,
        &input.candidate_id,
        &input.download_url,
    );
    let reason = input
        .reason
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "用户手动标记为错轴/低质字幕".to_string());

    state
        .db
        .record_subtitle_rejection(
            media.id,
            &fp,
            &key,
            None,
            &input.provider,
            &input.filename,
            &reason,
            "user_rejected",
            SUBTITLE_VERIFIER_VERSION,
        )
        .await?;

    Ok(Json(RejectSubtitleResponse {
        ok: true,
        count: 1,
        message: format!("已拉黑字幕《{}》，后续自动抓取与巡检将永久跳过", input.filename),
    }))
}

async fn clear_media_subtitle_rejections(
    State(state): State<AppState>,
    Path(media_id): Path<i64>,
    Query(query): Query<ClearRejectionsQuery>,
) -> AppResult<Json<RejectSubtitleResponse>> {
    let media = state
        .db
        .get_media(media_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{media_id} not found")))?;
    let settings = state.db.get_app_settings(&state.config).await?;
    let fp = if let Some(raw_path) = media.library_path.as_deref().filter(|p| !p.trim().is_empty()) {
        let local_media_path = PathBuf::from(map_jellyfin_path_to_local(
            raw_path,
            &settings.jellyfin.path_prefix,
            &settings.jellyfin.local_path_prefix,
        ));
        if let Some(ref rel) = query.relative_path {
            resolve_safe_relative_video(&local_media_path, rel)
                .ok()
                .as_deref()
                .and_then(compute_video_fingerprint)
        } else if query.episode.is_some() && local_media_path.is_dir() {
            find_video_in_dir(&local_media_path, query.episode)
                .as_deref()
                .and_then(compute_video_fingerprint)
        } else {
            None
        }
    } else {
        None
    };

    if let Some(ckey) = query
        .candidate_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let cleared = state
            .db
            .delete_single_subtitle_rejection(media_id, ckey)
            .await?;
        return Ok(Json(RejectSubtitleResponse {
            ok: true,
            count: cleared,
            message: format!("已取消单条字幕黑名单记录（{cleared} 条）"),
        }));
    }

    let cleared = state
        .db
        .clear_subtitle_rejections_for_media(media_id, fp.as_deref())
        .await?;
    Ok(Json(RejectSubtitleResponse {
        ok: true,
        count: cleared,
        message: format!("已重置 {cleared} 条字幕校验淘汰记录，可重新拉取验证"),
    }))
}

#[utoipa::path(post, path = "/api/subtitles/download", request_body = DownloadSubtitleInput, responses((status = 200, body = DownloadSubtitleResponse)))]
async fn download_subtitle(
    State(state): State<AppState>,
    Json(input): Json<DownloadSubtitleInput>,
) -> AppResult<Json<DownloadSubtitleResponse>> {
    let media = state
        .db
        .get_media(input.media_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{} not found", input.media_id)))?;
    let settings = state.db.get_app_settings(&state.config).await?;

    let raw_media_path = media
        .library_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("该媒体没有已记录的本地路径，请先从 Jellyfin 同步".into()))?;
    let local_media_path = PathBuf::from(map_jellyfin_path_to_local(
        raw_media_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));

    if !local_media_path.exists() {
        return Err(AppError::BadRequest(format!(
            "本机路径不存在：{}（请检查 Jellyfin 路径前缀映射）",
            local_media_path.display()
        )));
    }

    let candidate = SubtitleCandidate {
        id: input.candidate_id,
        provider: input.provider.clone(),
        language: input.language.clone(),
        filename: input.filename.clone(),
        download_url: input.download_url,
        score: 0,
        rejected: false,
        rejection_reason: None,
        rejection_source: None,
    };

    let job_id = state
        .db
        .start_job(
            "subtitle",
            &format!("下载字幕：{} ({})", media.title, input.provider),
        )
        .await
        .ok();

    let raw_bytes = match download_candidate_bytes(&state, &settings, &candidate).await {
        Ok(b) => b,
        Err(err) => {
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .finish_job(jid, "failed", None, Some(&err.to_string()))
                    .await;
            }
            return Err(err);
        }
    };

    let prefer_english = normalize_lang_tag(&input.language) == "en";

    // TV Series Season-Pack / Multi-Episode Unpack Mode
    if media.media_type == "tv"
        && local_media_path.is_dir()
        && input.relative_path.is_none()
        && input.episode.is_none()
    {
        let raw_for_extract = raw_bytes.clone();
        let fname_for_extract = input.filename.clone();
        let extracted = tokio::task::spawn_blocking(move || {
            extract_all_subtitles(&raw_for_extract, &fname_for_extract, prefer_english)
        })
        .await
        .map_err(|e| AppError::Internal(format!("subtitle unpack join error: {e}")))??;

        let dir_for_scan = local_media_path.clone();
        let episodes = tokio::task::spawn_blocking(move || scan_series_episodes(&dir_for_scan))
            .await
            .unwrap_or_default();

        let matched = match_extracted_to_episodes(&extracted, &episodes);
        if !matched.is_empty() {
            let total_matched = matched.len();
            let mut saved_paths: Vec<String> = Vec::new();
            let mut total_bytes = 0usize;
            let mut first_verdict: Option<TimingVerdict> = None;
            let mut rejected_notes: Vec<String> = Vec::new();
            let mut skipped_already_covered = 0usize;

            for (idx, (ep, cand_files)) in matched.into_iter().enumerate() {
                // Skip episodes that already have embedded or external Chinese subtitles so season
                // packs never stack duplicate Chinese tracks onto already-covered episodes.
                if !prefer_english && ep.has_chinese_sub {
                    skipped_already_covered += 1;
                    continue;
                }
                let mut saved_ep = false;
                let mut last_reject: Option<String> = None;

                let timing_ref = if settings.subtitles.timing_validation_enabled
                    && !input.skip_timing_check
                {
                    if let Some(jid) = job_id {
                        let pct = 0.25 + 0.65 * ((idx + 1) as f64 / total_matched.max(1) as f64);
                        let _ = state
                            .db
                            .update_job_step(
                                jid,
                                pct,
                                &format!(
                                    "季包拆解校验 ({}/{total_matched})：S{:02}E{:02}",
                                    idx + 1,
                                    ep.season,
                                    ep.episode
                                ),
                                &format!(
                                    "校验 S{:02}E{:02}（包内 {} 个候选字幕）",
                                    ep.season,
                                    ep.episode,
                                    cand_files.len()
                                ),
                            )
                            .await;
                    }
                    extract_or_load_reference(&ep.path, &state.config.timing_cache_dir())
                        .await
                        .ok()
                } else {
                    None
                };

                for mut file in cand_files {
                    let mut lang_tag = normalize_lang_tag(&input.language);
                    if settings.subtitles.convert_trad_to_simp && lang_tag == "zh-Hant" {
                        let b = file.bytes.clone();
                        if let Ok(Some(converted)) =
                            tokio::task::spawn_blocking(move || convert_trad_to_simp_bytes(&b))
                                .await
                        {
                            file.bytes = converted;
                            lang_tag = "zh-Hans";
                        }
                    }

                    if let Some(ref reference) = timing_ref {
                        let sub_text = decode_subtitle_bytes(&file.bytes);
                        let (verdict, aligned) = validate_and_align_subtitle(
                            reference,
                            &sub_text,
                            settings.subtitles.timing_auto_shift,
                            Some(ep.path.as_path()),
                        )
                        .await;
                        if !verdict.accepted {
                            last_reject = Some(format!(
                                "S{:02}E{:02}: {}",
                                ep.season, ep.episode, verdict.summary
                            ));
                            continue;
                        }
                        if let Some(fixed) = aligned {
                            file.bytes = fixed.into_bytes();
                        }
                        if first_verdict.is_none() {
                            first_verdict = Some(verdict);
                        }
                    }

                    let stem = ep
                        .path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("subtitle");
                    let parent = ep.path.parent().unwrap_or(&local_media_path);
                    let target_path = parent.join(format!("{stem}.{lang_tag}.{}", file.ext));
                    std::fs::write(&target_path, &file.bytes)?;
                    if !prefer_english {
                        remove_stale_chinese_subtitles_for_video(&ep.path, &target_path);
                    }
                    total_bytes += file.bytes.len();
                    saved_paths.push(target_path.to_string_lossy().into_owned());
                    saved_ep = true;
                    break;
                }

                if !saved_ep {
                    if let Some(r) = last_reject {
                        rejected_notes.push(r);
                    }
                }
            }

            if saved_paths.is_empty() {
                if skipped_already_covered > 0 && rejected_notes.is_empty() {
                    let ok_msg = format!(
                        "季包匹配的 {skipped_already_covered} 集均已存在内封或外挂中文字幕，已跳过避免重复叠加"
                    );
                    if let Some(jid) = job_id {
                        let _ = state
                            .db
                            .finish_job(jid, "completed", Some(&ok_msg), None)
                            .await;
                    }
                    return Ok(Json(DownloadSubtitleResponse {
                        saved_path: local_media_path.to_string_lossy().into_owned(),
                        saved_count: 0,
                        bytes: 0,
                        message: ok_msg,
                        timing: None,
                    }));
                }
                let err_msg = format!(
                    "季包中匹配到 {total_matched} 集，但均未通过时间轴校验：{}",
                    rejected_notes.join("；")
                );
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .finish_job(jid, "failed", None, Some(&err_msg))
                        .await;
                }
                return Err(AppError::BadRequest(err_msg));
            }

            let saved_count = saved_paths.len();
            if !prefer_english {
                recompute_series_subtitle_status(
                    &state.db,
                    media.id,
                    &local_media_path,
                    Some(&format!("{} 写入 {} 集", input.provider, saved_count)),
                )
                .await;
            }

            if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
                let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
                let _ = jf.refresh_library().await;
            }

            let reject_note = if rejected_notes.is_empty() {
                String::new()
            } else {
                format!("（跳过 {} 集验轴未通过）", rejected_notes.len())
            };
            let first_saved = saved_paths[0].clone();
            let mut summary_msg = if saved_count > 1 {
                format!(
                    "季包拆解完成：已为 {saved_count}/{} 集写入字幕{reject_note}",
                    episodes.len()
                )
            } else {
                format!("已匹配并保存至 {first_saved}{reject_note}")
            };

            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .finish_job(jid, "completed", Some(&summary_msg), None)
                    .await;
            }

            if input.auto_translate {
                match translate_subtitle_with_job(
                    state.clone(),
                    TranslateSubtitleInput {
                        media_id: media.id,
                        relative_path: None,
                    },
                    None,
                )
                .await
                {
                    Ok(tr) => {
                        summary_msg.push_str(&format!(
                            "；已自动启动后台整季 LLM 双语翻译（{}）",
                            tr.message
                        ));
                    }
                    Err(err) => {
                        summary_msg.push_str(&format!("；但自动启动 LLM 翻译失败：{err}"));
                    }
                }
            }

            if saved_count > 0 {
                crate::engine::translation_quality::notify_telegram_event(
                    &settings.notifications,
                    crate::engine::translation_quality::TelegramEventKind::SubtitleDownload,
                    &media.title,
                    &format!("来源：{}\n{summary_msg}", input.provider),
                )
                .await;
            }

            return Ok(Json(DownloadSubtitleResponse {
                saved_path: first_saved,
                saved_count,
                bytes: total_bytes,
                message: summary_msg,
                timing: first_verdict,
            }));
        }
    }

    let raw_for_extract = raw_bytes.clone();
    let fname_for_extract = input.filename.clone();
    let ep_hint = input.episode;
    let (ext, mut sub_bytes) = tokio::task::spawn_blocking(move || {
        if prefer_english && ep_hint.is_none() {
            extract_all_subtitles(&raw_for_extract, &fname_for_extract, true)
                .map(|mut all| {
                    let top = all.remove(0);
                    (top.ext, top.bytes)
                })
        } else {
            extract_best_subtitle(&raw_for_extract, &fname_for_extract, ep_hint)
        }
    })
    .await
    .map_err(|e| AppError::Internal(format!("subtitle extract join error: {e}")))??;

    let mut lang_tag = normalize_lang_tag(&input.language);
    if settings.subtitles.convert_trad_to_simp && lang_tag == "zh-Hant" {
        let b = sub_bytes.clone();
        if let Ok(Some(converted)) =
            tokio::task::spawn_blocking(move || convert_trad_to_simp_bytes(&b)).await
        {
            sub_bytes = converted;
            lang_tag = "zh-Hans";
        }
    }

    let video_file = if let Some(ref rel) = input.relative_path {
        Some(resolve_safe_relative_video(&local_media_path, rel)?)
    } else if local_media_path.is_file() {
        Some(local_media_path.clone())
    } else {
        find_video_in_dir(&local_media_path, input.episode)
    };

    let target_path = if let Some(ref vf) = video_file {
        let stem = vf
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("subtitle");
        let parent = vf.parent().unwrap_or(&local_media_path);
        parent.join(format!("{stem}.{lang_tag}.{ext}"))
    } else {
        let clean = sanitize_filename(&input.filename);
        local_media_path.join(format!("{clean}.{lang_tag}.{ext}"))
    };

    let mut timing_verdict: Option<TimingVerdict> = None;
    if settings.subtitles.timing_validation_enabled && !input.skip_timing_check {
        if let Some(ref vf) = video_file {
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        0.55,
                        "正在并发抽样视频参考轴并校验字幕时间轴...",
                        &format!("启用离线时间轴校验：{}", vf.display()),
                    )
                    .await;
            }
            match extract_or_load_reference(vf, &state.config.timing_cache_dir()).await {
                Ok(reference) => {
                    let sub_text = decode_subtitle_bytes(&sub_bytes);
                    let (verdict, aligned) = validate_and_align_subtitle(
                        &reference,
                        &sub_text,
                        settings.subtitles.timing_auto_shift,
                        Some(vf.as_path()),
                    )
                    .await;
                    if !verdict.accepted {
                        // Persist ONLY definitive timing mismatches/fragments; never blacklist inconclusive windows
                        if !verdict.inconclusive {
                            if let Some(fp) = compute_video_fingerprint(vf) {
                                let ckey = canonical_subtitle_rejection_key(
                                    &candidate.provider,
                                    &candidate.id,
                                    &candidate.download_url,
                                );
                                let chash = subtitle_content_hash(&sub_bytes);
                                let _ = state
                                    .db
                                    .record_subtitle_rejection(
                                        media.id,
                                        &fp,
                                        &ckey,
                                        Some(&chash),
                                        &candidate.provider,
                                        &candidate.filename,
                                        &verdict.summary,
                                        "auto_timing",
                                        SUBTITLE_VERIFIER_VERSION,
                                    )
                                    .await;
                            }
                        }
                        let err_msg = if verdict.inconclusive {
                            format!("时间轴无法确认（未拉黑，可重试）：{}", verdict.summary)
                        } else {
                            format!(
                                "时间轴校验未通过（已拒绝保存并记入黑名单）：{}",
                                verdict.summary
                            )
                        };
                        if let Some(jid) = job_id {
                            let _ = state
                                .db
                                .finish_job(jid, "failed", None, Some(&err_msg))
                                .await;
                        }
                        return Err(AppError::BadRequest(err_msg));
                    }
                    if let Some(fixed) = aligned {
                        sub_bytes = fixed.into_bytes();
                    }
                    timing_verdict = Some(verdict);
                }
                Err(err) => {
                    if settings.subtitles.timing_fail_closed {
                        let err_msg = format!(
                            "严格验轴模式（Fail-Closed）拒绝保存未验证字幕：参考轴提取失败（{err}）"
                        );
                        if let Some(jid) = job_id {
                            let _ = state
                                .db
                                .finish_job(jid, "failed", None, Some(&err_msg))
                                .await;
                        }
                        return Err(AppError::BadRequest(err_msg));
                    }
                    tracing::warn!(
                        video = %vf.display(),
                        error = %err,
                        "timing reference unavailable, saving subtitle without timing gate"
                    );
                }
            }
        }
    }

    atomic_write_bytes(&target_path, &sub_bytes)?;
    if !prefer_english {
        if let Some(ref vf) = video_file {
            remove_stale_chinese_subtitles_for_video(vf, &target_path);
        }
    }

    let saved_str = target_path.to_string_lossy().into_owned();
    let timing_note = timing_verdict
        .as_ref()
        .map(|v| format!(" · {}", v.summary))
        .unwrap_or_default();
    if !prefer_english {
        if media.media_type == "tv" && local_media_path.is_dir() {
            recompute_series_subtitle_status(
                &state.db,
                media.id,
                &local_media_path,
                Some(&format!("已下载 ({}){timing_note}", input.provider)),
            )
            .await;
        } else {
            let summary = format!("已下载外挂字幕 ({}){timing_note}", input.provider);
            let _ = sqlx::query(
                "UPDATE media_items SET subtitle_status = 'external', subtitle_summary = ?, updated_at = datetime('now') WHERE id = ?",
            )
            .bind(&summary)
            .bind(media.id)
            .execute(state.db.pool())
            .await;
        }
    }

    if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
        let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
        let _ = jf
            .refresh_item_or_library(media.jellyfin_item_id.as_deref())
            .await;
    }

    if let Some(jid) = job_id {
        let _ = state
            .db
            .finish_job(
                jid,
                "completed",
                Some(&format!("已保存：{saved_str}{timing_note}")),
                None,
            )
            .await;
    }

    let mut extra_note = String::new();
    if input.auto_translate {
        match translate_subtitle_with_job(
            state.clone(),
            TranslateSubtitleInput {
                media_id: media.id,
                relative_path: input.relative_path.clone(),
            },
            None,
        )
        .await
        {
            Ok(tr) => {
                extra_note = format!("；已自动启动后台 LLM 双语翻译（{}）", tr.message);
            }
            Err(err) => {
                extra_note = format!("；但自动启动 LLM 翻译失败：{err}");
            }
        }
    }

    let ok_message = format!("字幕已保存到 {saved_str}{timing_note}{extra_note}");
    crate::engine::translation_quality::notify_telegram_event(
        &settings.notifications,
        crate::engine::translation_quality::TelegramEventKind::SubtitleDownload,
        &media.title,
        &format!("来源：{}\n{ok_message}", input.provider),
    )
    .await;

    Ok(Json(DownloadSubtitleResponse {
        saved_path: saved_str.clone(),
        saved_count: 1,
        bytes: sub_bytes.len(),
        message: ok_message,
        timing: timing_verdict,
    }))
}

/// Offline-verifies (and optionally auto-aligns) an existing external `.srt`/`.ass` subtitle file
/// inside a media item's directory against the video's PGS / 5.1 center-channel speech reference.
#[utoipa::path(
    post,
    path = "/api/media/{id}/subtitles/verify",
    params(("id" = i64, Path, description = "Media item ID")),
    request_body = VerifySubtitleTimingInput,
    responses((status = 200, body = VerifySubtitleTimingResponse))
)]
async fn verify_media_subtitle_timing(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<VerifySubtitleTimingInput>,
) -> AppResult<Json<VerifySubtitleTimingResponse>> {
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
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| local_path.clone())
    } else {
        local_path.clone()
    };
    let canonical_root = std::fs::canonicalize(&inspect_dir)?;
    let sub_path = std::fs::canonicalize(inspect_dir.join(&input.relative_path))
        .map_err(|_| AppError::NotFound(format!("未找到字幕文件：{}", input.relative_path)))?;
    if !sub_path.starts_with(&canonical_root) || !sub_path.is_file() {
        return Err(AppError::BadRequest("非法字幕路径".into()));
    }

    let video_path = if local_path.is_file() {
        local_path
    } else {
        subtitle_ext::resolve_video_for_subtitle_path(&inspect_dir, &sub_path).ok_or_else(|| {
            AppError::BadRequest(format!("目录中未找到对应视频文件：{}", inspect_dir.display()))
        })?
    };

    let sub_bytes = std::fs::read(&sub_path)?;
    let sub_text = decode_subtitle_bytes(&sub_bytes);
    let reference = extract_or_load_reference(&video_path, &state.config.timing_cache_dir()).await?;
    let (verdict, aligned) =
        validate_and_align_subtitle(&reference, &sub_text, true, Some(&video_path)).await;

    let mut applied = false;
    if input.apply && verdict.accepted {
        if let Some(fixed) = aligned {
            atomic_write_bytes(&sub_path, fixed.as_bytes())?;
            applied = true;
            if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
                let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
                let _ = jf
                    .refresh_item_or_library(media.jellyfin_item_id.as_deref())
                    .await;
            }
        }
    }

    let message = if applied {
        format!("已写回对齐后的字幕（{}）：{}", input.relative_path, verdict.summary)
    } else {
        verdict.summary.clone()
    };

    Ok(Json(VerifySubtitleTimingResponse {
        relative_path: input.relative_path,
        applied,
        verdict,
        message,
    }))
}

/// Parses an external subtitle file (`.ass`/`.ssa`/`.srt`/`.vtt`) inside a media item's folder
/// into paired bilingual rows (`translated` / `original` / `note`) for side-by-side preview in UI.
#[utoipa::path(
    get,
    path = "/api/media/{id}/subtitles/preview",
    params(
        ("id" = i64, Path, description = "Media item ID"),
        ("relative_path" = String, Query, description = "Relative path inside the media directory")
    ),
    responses((status = 200, body = SubtitlePreviewResponse))
)]
async fn preview_media_subtitle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<SubtitlePreviewQuery>,
) -> AppResult<Json<SubtitlePreviewResponse>> {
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
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| local_path.clone())
    } else {
        local_path
    };
    let canonical_root = std::fs::canonicalize(&inspect_dir)?;
    let sub_path = std::fs::canonicalize(inspect_dir.join(&query.relative_path))
        .map_err(|_| AppError::NotFound(format!("未找到字幕文件：{}", query.relative_path)))?;
    if !sub_path.starts_with(&canonical_root) || !sub_path.is_file() {
        return Err(AppError::BadRequest("非法字幕路径".into()));
    }

    let bytes = std::fs::read(&sub_path)?;
    let text = decode_subtitle_bytes(&bytes);
    let (format, cues) = parse_subtitle_preview(&text);
    let total_cues = cues.len();
    let is_bilingual = cues.iter().any(|c| c.original.is_some());
    let note_count = cues.iter().filter(|c| c.note.is_some()).count();
    let is_llm = query.relative_path.to_lowercase().contains(".llm.");
    let raw_sample: String = text.chars().take(12_000).collect();

    Ok(Json(SubtitlePreviewResponse {
        relative_path: query.relative_path,
        format,
        is_bilingual,
        is_llm,
        total_cues,
        note_count,
        cues,
        raw_sample,
    }))
}

/// Automatically searches and downloads the best subtitle meeting `min_score` for missing-subtitle media items.
/// Set `background: true` to launch immediately and stream live progress/logs to `activity_jobs`.
#[utoipa::path(post, path = "/api/subtitles/auto-grab", request_body = AutoGrabSubtitlesInput, responses((status = 200, body = AutoGrabSubtitlesResponse)))]
async fn auto_grab_subtitles(
    State(state): State<AppState>,
    Json(input): Json<AutoGrabSubtitlesInput>,
) -> AppResult<Json<AutoGrabSubtitlesResponse>> {
    Ok(Json(auto_grab_subtitles_with_job(state, input, None).await?))
}

async fn auto_grab_subtitles_with_job(
    state: AppState,
    input: AutoGrabSubtitlesInput,
    reuse_job_id: Option<i64>,
) -> AppResult<AutoGrabSubtitlesResponse> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let min_score = input.min_score.unwrap_or(settings.subtitles.min_auto_score);
    let llm_configured = settings.subtitles.has_llm_configured();
    let fallback_active = input.fallback_llm.unwrap_or(llm_configured) && llm_configured;
    let job_title = if fallback_active {
        format!("自动补全缺失字幕 + LLM 兜底 (≥{min_score}分)")
    } else {
        format!("自动抓取缺失字幕 (≥{min_score}分)")
    };
    let job_id = acquire_or_reset_job(
        &state.db,
        reuse_job_id,
        "subtitle",
        &job_title,
    )
    .await;

    if input.background {
        let state_bg = state.clone();
        let child_pid = Arc::new(AtomicU32::new(0));
        let handle = tokio::spawn(async move {
            let _ = execute_auto_grab_subtitles(state_bg.clone(), input, job_id).await;
            if let Some(jid) = job_id {
                state_bg.jobs.unregister(jid);
            }
        });
        if let Some(jid) = job_id {
            state.jobs.register(jid, handle.abort_handle(), child_pid);
        }
        return Ok(AutoGrabSubtitlesResponse {
            job_id,
            started_in_background: true,
            min_score,
            processed: 0,
            downloaded: 0,
            skipped: 0,
            failed: 0,
            queued_llm_count: 0,
            llm_queue_job_id: None,
            items: vec![],
        });
    }

    execute_auto_grab_subtitles(state, input, job_id).await
}

async fn execute_auto_grab_subtitles(
    state: AppState,
    input: AutoGrabSubtitlesInput,
    job_id: Option<i64>,
) -> AppResult<AutoGrabSubtitlesResponse> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let min_score = input.min_score.unwrap_or(settings.subtitles.min_auto_score);
    let limit = input.limit.unwrap_or(15).clamp(1, 50);

    let all_media = state.db.list_media().await?;
    let explicit_ids = input.ids.as_ref().is_some_and(|v| !v.is_empty());
    let targets: Vec<MediaItem> = if let Some(ids) = input.ids.filter(|v| !v.is_empty()) {
        let id_set: HashSet<i64> = ids.into_iter().collect();
        all_media
            .into_iter()
            .filter(|m| id_set.contains(&m.id))
            .take(limit)
            .collect()
    } else {
        let mut pool: Vec<MediaItem> = all_media
            .into_iter()
            .filter(|m| {
                (m.subtitle_status == "missing" || m.subtitle_status == "llm")
                    && m.library_path.is_some()
            })
            .collect();
        // Rotate across Autopilot/batch runs so stuck titles never starve the rest of the library
        if pool.len() > limit {
            let offset = state
                .subtitle_autopilot_cursor
                .fetch_add(limit, Ordering::Relaxed)
                % pool.len();
            pool.rotate_left(offset);
        }
        pool.into_iter().take(limit).collect()
    };

    let total_targets = targets.len();
    if let Some(jid) = job_id {
        let _ = state
            .db
            .update_job_step(
                jid,
                0.08,
                &format!("共待检 {total_targets} 部缺中字作品（阈值 ≥{min_score} 分）"),
                &format!("筛选出 {total_targets} 部待处理作品，最低分数阈值 {min_score}"),
            )
            .await;
    }

    let mut items = Vec::with_capacity(total_targets);
    let mut downloaded = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;
    let mut llm_fallback_media: Vec<(MediaItem, PathBuf)> = Vec::new();
    let llm_configured = settings.subtitles.has_llm_configured();
    let fallback_llm = input.fallback_llm.unwrap_or(llm_configured) && llm_configured;

    for (idx, media) in targets.into_iter().enumerate() {
        let step_num = idx + 1;
        let pct = (step_num as f64) / (total_targets.max(1) as f64);

        if let Some(skip_reason) = should_skip_media_live(&state.db, media.id).await {
            skipped += 1;
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        pct,
                        &format!("({step_num}/{total_targets}) 实时跳过《{}》：{skip_reason}", media.title),
                        &format!("({step_num}/{total_targets}) ⏭ 实时跳过《{}》：{skip_reason}", media.title),
                    )
                    .await;
            }
            items.push(AutoGrabItemResult {
                media_id: media.id,
                title: media.title,
                status: "skipped".into(),
                provider: None,
                score: None,
                saved_path: None,
                message: skip_reason.into(),
            });
            continue;
        }

        if settings.subtitles.skip_if_embedded_chinese && media.subtitle_status == "embedded" {
            skipped += 1;
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        pct,
                        &format!("({step_num}/{total_targets}) 跳过《{}》（已有内封中字）", media.title),
                        &format!("({step_num}/{total_targets}) 跳过《{}》：已有内封中字", media.title),
                    )
                    .await;
            }
            items.push(AutoGrabItemResult {
                media_id: media.id,
                title: media.title,
                status: "skipped".into(),
                provider: None,
                score: None,
                saved_path: None,
                message: "已有内封中字，已跳过".into(),
            });
            continue;
        }

        let Some(raw_path) = media.library_path.as_deref().filter(|p| !p.trim().is_empty()) else {
            skipped += 1;
            items.push(AutoGrabItemResult {
                media_id: media.id,
                title: media.title,
                status: "skipped".into(),
                provider: None,
                score: None,
                saved_path: None,
                message: "无本地路径".into(),
            });
            continue;
        };

        let local_path = PathBuf::from(map_jellyfin_path_to_local(
            raw_path,
            &settings.jellyfin.path_prefix,
            &settings.jellyfin.local_path_prefix,
        ));
        if !local_path.exists() {
            skipped += 1;
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        pct,
                        &format!("({step_num}/{total_targets}) 跳过《{}》（路径不存在）", media.title),
                        &format!("({step_num}/{total_targets}) 跳过《{}》：本机未找到 {}", media.title, local_path.display()),
                    )
                    .await;
            }
            items.push(AutoGrabItemResult {
                media_id: media.id,
                title: media.title,
                status: "skipped".into(),
                provider: None,
                score: None,
                saved_path: None,
                message: "本机路径不存在".into(),
            });
            continue;
        }

        // TV Series / Anime: Season-pack unpack + per-episode fallback
        if media.media_type == "tv" && local_path.is_dir() {
            let mut tv_res = auto_grab_tv_series_subtitles(
                &state,
                &settings,
                &media,
                &local_path,
                min_score,
                explicit_ids,
                input.relative_paths.as_deref(),
                fallback_llm,
                job_id,
                step_num,
                total_targets,
                idx,
            )
            .await;
            match tv_res.status.as_str() {
                "downloaded" => downloaded += 1,
                "failed" => failed += 1,
                _ => skipped += 1,
            }
            if fallback_llm {
                let dir_check = local_path.clone();
                let remaining = tokio::task::spawn_blocking(move || {
                    scan_series_episodes(&dir_check)
                        .into_iter()
                        .filter(|e| !e.has_chinese_sub)
                        .count()
                })
                .await
                .unwrap_or(0);
                if remaining > 0 {
                    tv_res
                        .message
                        .push_str(&format!("；剩余 {remaining} 集已加入 LLM 英文兜底翻译队列"));
                    llm_fallback_media.push((media.clone(), local_path.clone()));
                }
            }
            items.push(tv_res);
            continue;
        }

        let search_title = media
            .original_title
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| media.title.clone());

        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(
                    jid,
                    ((idx as f64) + 0.3) / (total_targets.max(1) as f64),
                    &format!("({step_num}/{total_targets}) 正在搜索《{}》字幕...", media.title),
                    &format!("({step_num}/{total_targets}) 搜索《{}》（关键词：{search_title}）", media.title),
                )
                .await;
        }

        let multi_titles =
            resolve_multilingual_titles(&state, &settings, &media.media_type, media.tmdb_id).await;
        let imdb_id = multi_titles
            .as_ref()
            .and_then(|m| m.imdb_id.clone())
            .or(resolve_imdb_id(&state, &settings, &media.media_type, media.tmdb_id).await);
        let (primary_title, alt_titles) = build_multilingual_query_titles(
            &search_title,
            &[media.title.as_str()],
            multi_titles.as_ref(),
            "zh",
        );

        let query = SubtitleSearchQuery {
            tmdb_id: (media.tmdb_id > 0).then_some(media.tmdb_id),
            imdb_id,
            media_type: Some(media.media_type.clone()),
            title: primary_title,
            alt_titles,
            season: None,
            episode: None,
            languages: settings.subtitles.languages.clone(),
        };

        // LocalSibling reuse before hitting external providers (same-duration ±2s encode in same folder)
        if settings.subtitles.local_sibling_enabled {
            let vid_opt = if local_path.is_file() {
                Some(local_path.clone())
            } else {
                find_video_in_dir(&local_path, None)
            };
            if let Some(ref vf) = vid_opt {
                let vf_clone = vf.clone();
                if let Ok(Some(sib_sub)) = tokio::task::spawn_blocking(move || {
                    find_local_sibling_chinese_subtitle(&vf_clone, None)
                })
                .await
                {
                    if let Ok(bytes) = std::fs::read(&sib_sub) {
                        let ext = sib_sub
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("srt");
                        let lang = subtitle_ext::detect_uploaded_subtitle_lang(
                            sib_sub.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                            &bytes,
                        );
                        let stem = vf.file_stem().and_then(|s| s.to_str()).unwrap_or("subtitle");
                        let dest = vf
                            .parent()
                            .unwrap_or(&local_path)
                            .join(format!("{stem}.{lang}.{ext}"));
                        if atomic_write_bytes(&dest, &bytes).is_ok() {
                            let summary = format!(
                                "本地同片源复用字幕（{}）",
                                sib_sub.file_name().and_then(|n| n.to_str()).unwrap_or("sibling")
                            );
                            let _ = state
                                .db
                                .update_media_subtitle_status(media.id, "external", Some(&summary))
                                .await;
                            downloaded += 1;
                            crate::engine::translation_quality::notify_telegram_event(
                                &settings.notifications,
                                crate::engine::translation_quality::TelegramEventKind::SubtitleDownload,
                                &media.title,
                                &format!("{summary}\n路径：{}", dest.display()),
                            )
                            .await;
                            items.push(AutoGrabItemResult {
                                media_id: media.id,
                                title: media.title,
                                status: "downloaded".into(),
                                provider: Some("localsibling".into()),
                                score: Some(100),
                                saved_path: Some(dest.display().to_string()),
                                message: summary,
                            });
                            continue;
                        }
                    }
                }
            }
        }

        let subdl = SubDlProvider::new(state.http.clone(), settings.subtitles.subdl_api_key.clone());
        let opensub = OpenSubtitlesProvider::new(
            state.http.clone(),
            settings.subtitles.opensubtitles_api_key.clone(),
        );
        let opensub_pub = OpenSubtitlesPublicProvider::new(state.http.clone());
        let tsukihime = TsukiHimeProvider::new(state.http.clone());
        let r3sub = R3SubProvider::new(state.http.clone()).with_proxy_and_auth(
            settings.subtitles.r3sub_proxy_url.clone(),
            settings.subtitles.r3sub_username.clone(),
            settings.subtitles.r3sub_password.clone(),
        );
        let xunlei = XunleiProvider::new(state.http.clone());
        let tosho = AnimeToshoProvider::new(state.http.clone());
        let subhd = SubhdProvider::new(
            state.http.clone(),
            settings.subtitles.clone(),
            state.config.cache_dir(),
        );
        let assrt = AssrtProvider::new(state.http.clone(), settings.subtitles.assrt_token.clone());
        let zimuku = ZimukuProvider::new(state.http.clone(), settings.subtitles.zimuku_enabled);
        let subcat =
            SubtitleCatProvider::new(state.http.clone(), settings.subtitles.subtitlecat_enabled);
        let (r1, r1b, r2, r3, r3b, r4, r5, r6, r7, r8, r9) = tokio::join!(
            opensub.search(&query),
            opensub_pub.search(&query),
            tsukihime.search(&query),
            r3sub.search(&query),
            xunlei.search(&query),
            subdl.search(&query),
            tosho.search(&query),
            subhd.search(&query),
            assrt.search(&query),
            zimuku.search(&query),
            subcat.search(&query)
        );

        let mut candidates = Vec::new();
        for r in [r1, r1b, r2, r3, r3b, r4, r5, r6, r7, r8, r9].into_iter().flatten() {
            candidates.extend(r);
        }
        // Dual-title fallback when original_title != media.title (e.g. Japanese original vs Chinese/English title)
        if !media.title.eq_ignore_ascii_case(&search_title)
            && candidates.iter().map(|c| c.score).max().unwrap_or(0) < min_score
        {
            let alt_q = SubtitleSearchQuery {
                title: media.title.clone(),
                ..query.clone()
            };
            let (a1, a2, a3) = tokio::join!(
                tsukihime.search(&alt_q),
                r3sub.search(&alt_q),
                tosho.search(&alt_q)
            );
            let mut seen: HashSet<(String, String)> = candidates
                .iter()
                .map(|c| (c.provider.clone(), c.id.clone()))
                .collect();
            for r in [a1, a2, a3].into_iter().flatten() {
                for c in r {
                    if seen.insert((c.provider.clone(), c.id.clone())) {
                        candidates.push(c);
                    }
                }
            }
        }
        candidates.sort_by(|a, b| b.score.cmp(&a.score));

        // Skip candidates previously rejected for this exact video file (0 network cost; naturally shifts
        // racing window to untested candidates ranked further down!)
        let pre_video_file = if local_path.is_file() {
            Some(local_path.clone())
        } else {
            find_video_in_dir(&local_path, None)
        };
        let video_fp = pre_video_file.as_deref().and_then(compute_video_fingerprint);
        let mut rejected_keys: HashSet<String> = HashSet::new();
        let mut rejected_hashes: HashSet<String> = HashSet::new();
        if let Some(ref fp) = video_fp {
            if let Ok(rejs) = state
                .db
                .list_subtitle_rejections_for_video(fp, SUBTITLE_VERIFIER_VERSION)
                .await
            {
                for r in rejs {
                    rejected_keys.insert(r.candidate_key);
                    if let Some(h) = r.content_sha256 {
                        rejected_hashes.insert(h);
                    }
                }
            }
        }
        let skipped_blacklisted = if !rejected_keys.is_empty() {
            let before = candidates.len();
            candidates.retain(|c| {
                !rejected_keys.contains(&canonical_subtitle_rejection_key(
                    &c.provider,
                    &c.id,
                    &c.download_url,
                ))
            });
            before.saturating_sub(candidates.len())
        } else {
            0
        };
        if skipped_blacklisted > 0 {
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        ((idx as f64) + 0.4) / (total_targets.max(1) as f64),
                        &format!(
                            "({step_num}/{total_targets}) 《{}》已跳过 {skipped_blacklisted} 条已知错轴字幕，剩余 {} 条候选",
                            media.title,
                            candidates.len()
                        ),
                        &format!(
                            "({step_num}/{total_targets}) 命中负缓存：自动跳过 {skipped_blacklisted} 条历史错轴候选，顺延测试剩余 {} 条",
                            candidates.len()
                        ),
                    )
                    .await;
            }
        }

        let top_score = candidates.first().map(|c| c.score);
        let auto_accept = settings.subtitles.llm_auto_accept_score.max(min_score);
        let min_review = settings.subtitles.llm_review_min_score;

        let mut skip_reason: Option<String> = None;
        let race_pool: Vec<SubtitleCandidate> = match top_score {
            Some(s) if s >= auto_accept => {
                // High confidence: interleave up to 6 candidates across diverse providers (filtering CAM/TS)
                let pool = subtitle_ext::select_diverse_movie_candidates(
                    &candidates,
                    min_score.min(auto_accept),
                    6,
                );
                if pool.is_empty() {
                    candidates.iter().take(1).cloned().collect()
                } else {
                    pool
                }
            }
            Some(s) if s >= min_review => {
                // Ambiguous gray zone: escalate Top 5 to LLM reviewer when enabled
                let reviewer = LlmReviewer::new(state.http.clone(), settings.subtitles.clone())
                    .with_db(state.db.clone());
                if reviewer.is_ready() {
                    if let Some(jid) = job_id {
                        let _ = state
                            .db
                            .update_job_step(
                                jid,
                                ((idx as f64) + 0.5) / (total_targets.max(1) as f64),
                                &format!(
                                    "({step_num}/{total_targets}) 《{}》字幕分 {s} 落在模糊灰区，送交 LLM 审核...",
                                    media.title
                                ),
                                &format!(
                                    "({step_num}/{total_targets}) 代码分 {s} 位于灰区 [{min_review}, {auto_accept})，调用 LLM 审核 Top {}",
                                    candidates.len().min(5)
                                ),
                            )
                            .await;
                    }
                    match reviewer.review_subtitles(&media, &candidates).await {
                        Ok(verdict) => {
                            if let Some(jid) = job_id {
                                let _ = state
                                    .db
                                    .update_job_step(
                                        jid,
                                        ((idx as f64) + 0.6) / (total_targets.max(1) as f64),
                                        &format!("({step_num}/{total_targets}) LLM 审核 [{}]：{}", verdict.verdict, verdict.summary),
                                        &format!("({step_num}/{total_targets}) LLM 字幕审核 [{}]：{}", verdict.verdict, verdict.summary),
                                    )
                                    .await;
                            }
                            if verdict.verdict == "approve" {
                                let mut pool = Vec::new();
                                if let Some(chosen) = verdict
                                    .selected_index
                                    .and_then(|i| candidates.get(i).cloned())
                                {
                                    pool.push(chosen);
                                }
                                for c in candidates.iter().filter(|c| c.score >= min_review) {
                                    if pool.len() >= 3 {
                                        break;
                                    }
                                    if !pool.iter().any(|p| p.id == c.id && p.provider == c.provider) {
                                        pool.push(c.clone());
                                    }
                                }
                                pool
                            } else {
                                skip_reason = Some(format!("LLM 审核拦截：{}", verdict.summary));
                                vec![]
                            }
                        }
                        Err(err) => {
                            if s >= min_score && settings.subtitles.timing_validation_enabled {
                                if let Some(jid) = job_id {
                                    let _ = state
                                        .db
                                        .update_job_step(
                                            jid,
                                            ((idx as f64) + 0.6) / (total_targets.max(1) as f64),
                                            &format!(
                                                "({step_num}/{total_targets}) LLM 审核暂不可用，降级由离线验轴兜底..."
                                            ),
                                            &format!(
                                                "({step_num}/{total_targets}) 灰区 LLM 审核失败（{err}），但最高分 {s} ≥ {min_score}，降级交由本地离线音频验轴把关"
                                            ),
                                        )
                                        .await;
                                }
                                candidates
                                    .iter()
                                    .filter(|c| c.score >= min_score)
                                    .take(3)
                                    .cloned()
                                    .collect()
                            } else {
                                skip_reason = Some(format!("灰区 LLM 审核失败：{err}"));
                                vec![]
                            }
                        }
                    }
                } else if s >= min_score {
                    subtitle_ext::select_diverse_movie_candidates(&candidates, min_score, 4)
                } else {
                    skip_reason = Some(format!("最高 {s} 分，低于阈值 {min_score}"));
                    vec![]
                }
            }
            Some(s) => {
                skip_reason = Some(format!("最高仅 {s} 分，低于送审门槛 {min_review}，代码直接淘汰"));
                vec![]
            }
            None => {
                skip_reason = Some("各字幕源均未搜到候选".to_string());
                vec![]
            }
        };

        if race_pool.is_empty() {
            skipped += 1;
            let mut msg = skip_reason.unwrap_or_else(|| "未找到满足条件的候选字幕".to_string());
            if fallback_llm {
                msg.push_str("；已加入 LLM 英文兜底翻译队列");
                llm_fallback_media.push((media.clone(), local_path.clone()));
            }
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        pct,
                        &format!("({step_num}/{total_targets}) 跳过《{}》：{msg}", media.title),
                        &format!("({step_num}/{total_targets}) 跳过《{}》：{msg}", media.title),
                    )
                    .await;
            }
            items.push(AutoGrabItemResult {
                media_id: media.id,
                title: media.title,
                status: "skipped".into(),
                provider: None,
                score: top_score,
                saved_path: None,
                message: msg,
            });
            continue;
        }

        let video_file = if local_path.is_file() {
            Some(local_path.clone())
        } else {
            find_video_in_dir(&local_path, None)
        };

        // Parallel candidate racing with offline timing validation when enabled!
        let mut chosen_download: Option<(SubtitleCandidate, String, Vec<u8>, Option<TimingVerdict>)> =
            None;
        let mut timing_reject_notes: Vec<String> = Vec::new();
        let mut last_dl_err: Option<String> = None;

        let shared_ref = if settings.subtitles.timing_validation_enabled {
            if let Some(ref vf) = video_file {
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            ((idx as f64) + 0.65) / (total_targets.max(1) as f64),
                            &format!(
                                "({step_num}/{total_targets}) 并发验轴赛马（{} 个候选）：《{}》...",
                                race_pool.len(),
                                media.title
                            ),
                            &format!(
                                "({step_num}/{total_targets}) 提取/加载参考轴并并发比对 {} 个字幕候选",
                                race_pool.len()
                            ),
                        )
                        .await;
                }
                extract_or_load_reference(vf, &state.config.timing_cache_dir())
                    .await
                    .ok()
                    .map(Arc::new)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(reference) = shared_ref {
            let mut join_set = tokio::task::JoinSet::new();
            let auto_shift = settings.subtitles.timing_auto_shift;
            let rej_hashes_arc = Arc::new(rejected_hashes.clone());
            // Two-stage validated movie fallback: include up to 6 diverse >=50 candidates when timing check is active
            let effective_pool: Vec<SubtitleCandidate> = if race_pool.len() < 4 {
                let mut combined = race_pool.clone();
                let extra = subtitle_ext::select_diverse_movie_candidates(&candidates, 50, 6);
                for c in extra {
                    if combined.len() >= 6 {
                        break;
                    }
                    if !combined.iter().any(|p| p.provider == c.provider && p.id == c.id) {
                        combined.push(c);
                    }
                }
                combined
            } else {
                race_pool.clone()
            };
            for (rank, cand) in effective_pool.iter().cloned().enumerate() {
                let state_c = state.clone();
                let settings_c = settings.clone();
                let ref_c = reference.clone();
                let vf_c = video_file.clone();
                let rej_h = rej_hashes_arc.clone();
                join_set.spawn(async move {
                    let dl_res = download_candidate_bytes(&state_c, &settings_c, &cand).await;
                    let (ext, mut sub_bytes) =
                        match dl_res.and_then(|b| extract_best_subtitle(&b, &cand.filename, None)) {
                            Ok(pair) => pair,
                            Err(err) => return (rank, cand, Err(err.to_string())),
                        };
                    let content_hash = subtitle_content_hash(&sub_bytes);
                    if rej_h.contains(&content_hash) {
                        let dup_verdict = TimingVerdict {
                            accepted: false,
                            inconclusive: false,
                            method: "rejection_cache".into(),
                            score: 0.0,
                            peak_z: 0.0,
                            offset_secs: 0.0,
                            rate: 1.0,
                            segmented: false,
                            cut_point_secs: None,
                            corrected: false,
                            segments: vec![],
                            window_offsets: vec![],
                            window_scores: vec![],
                            summary: "内容哈希与历史错轴字幕完全一致（跨站搬运），已自动跳过".into(),
                        };
                        return (rank, cand, Ok((ext, sub_bytes, content_hash, dup_verdict)));
                    }
                    let sub_text = decode_subtitle_bytes(&sub_bytes);
                    let (verdict, aligned) =
                        validate_and_align_subtitle(&ref_c, &sub_text, auto_shift, vf_c.as_deref())
                            .await;
                    if let Some(fixed) = aligned {
                        sub_bytes = fixed.into_bytes();
                    }
                    (rank, cand, Ok((ext, sub_bytes, content_hash, verdict)))
                });
            }

            let mut winners: Vec<(f64, usize, SubtitleCandidate, String, Vec<u8>, TimingVerdict)> =
                Vec::new();
            while let Some(joined) = join_set.join_next().await {
                let Ok((rank, cand, res)) = joined else {
                    continue;
                };
                match res {
                    Ok((ext, bytes, content_hash, verdict)) => {
                        if verdict.accepted {
                            let exact_bonus = if !verdict.corrected { 0.08 } else { 0.0 };
                            let seg_penalty = if verdict.segmented { -0.02 } else { 0.0 };
                            let composite = verdict.score
                                + exact_bonus
                                + seg_penalty
                                + (cand.score as f64) * 0.001;
                            winners.push((composite, rank, cand, ext, bytes, verdict));
                        } else {
                            if !verdict.inconclusive {
                                if let Some(ref fp) = video_fp {
                                    let ckey = canonical_subtitle_rejection_key(
                                        &cand.provider,
                                        &cand.id,
                                        &cand.download_url,
                                    );
                                    let _ = state
                                        .db
                                        .record_subtitle_rejection(
                                            media.id,
                                            fp,
                                            &ckey,
                                            Some(&content_hash),
                                            &cand.provider,
                                            &cand.filename,
                                            &verdict.summary,
                                            "auto_timing",
                                            SUBTITLE_VERIFIER_VERSION,
                                        )
                                        .await;
                                }
                            }
                            timing_reject_notes
                                .push(format!("[{}] {}", cand.provider, verdict.summary));
                        }
                    }
                    Err(err) => {
                        last_dl_err = Some(err);
                    }
                }
            }
            winners.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            if let Some((_, _, cand, ext, bytes, verdict)) = winners.into_iter().next() {
                chosen_download = Some((cand, ext, bytes, Some(verdict)));
            }
        } else if settings.subtitles.timing_validation_enabled && settings.subtitles.timing_fail_closed {
            timing_reject_notes.push("严格验轴模式（Fail-Closed）：参考时间轴提取失败，已拒绝保存未验轴字幕".into());
        } else {
            let candidate = race_pool.into_iter().next().unwrap();
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        ((idx as f64) + 0.65) / (total_targets.max(1) as f64),
                        &format!(
                            "({step_num}/{total_targets}) 命中 [{} · {}分]，正在下载《{}》字幕...",
                            candidate.provider, candidate.score, media.title
                        ),
                        &format!(
                            "({step_num}/{total_targets}) 命中 {} ({}分)：{}，开始下载",
                            candidate.provider, candidate.score, candidate.filename
                        ),
                    )
                    .await;
            }
            let dl_res = download_candidate_bytes(&state, &settings, &candidate).await;
            match dl_res.and_then(|bytes| extract_best_subtitle(&bytes, &candidate.filename, None)) {
                Ok((ext, sub_bytes)) => {
                    chosen_download = Some((candidate, ext, sub_bytes, None));
                }
                Err(err) => {
                    last_dl_err = Some(err.to_string());
                }
            }
        }

        let Some((candidate, ext, mut sub_bytes, timing_verdict)) = chosen_download else {
            if !timing_reject_notes.is_empty() {
                skipped += 1;
                let mut msg = format!(
                    "全部 {} 个候选均未通过时间轴校验（已拦截错版本）：{}",
                    timing_reject_notes.len(),
                    timing_reject_notes[0]
                );
                if fallback_llm && media.subtitle_status != "llm" {
                    msg.push_str("；已加入 LLM 英文兜底翻译队列");
                    llm_fallback_media.push((media.clone(), local_path.clone()));
                }
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            pct,
                            &format!("({step_num}/{total_targets}) 验轴拦截《{}》", media.title),
                            &format!("({step_num}/{total_targets}) ✗ {msg}"),
                        )
                        .await;
                }
                items.push(AutoGrabItemResult {
                    media_id: media.id,
                    title: media.title,
                    status: "skipped".into(),
                    provider: None,
                    score: top_score,
                    saved_path: None,
                    message: msg,
                });
            } else {
                failed += 1;
                let err_msg = last_dl_err.unwrap_or_else(|| "下载字幕失败".to_string());
                let mut msg = format!("下载失败：{err_msg}");
                if fallback_llm && media.subtitle_status != "llm" {
                    msg.push_str("；已加入 LLM 英文兜底翻译队列");
                    llm_fallback_media.push((media.clone(), local_path.clone()));
                }
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            pct,
                            &format!("({step_num}/{total_targets}) 下载失败：{}", media.title),
                            &format!("({step_num}/{total_targets}) ✗ 下载失败：{err_msg}"),
                        )
                        .await;
                }
                items.push(AutoGrabItemResult {
                    media_id: media.id,
                    title: media.title,
                    status: "failed".into(),
                    provider: None,
                    score: top_score,
                    saved_path: None,
                    message: msg,
                });
            }
            continue;
        };

        let timing_suffix = timing_verdict
            .as_ref()
            .map(|v| format!(" · {}", v.summary))
            .unwrap_or_default();

        {
            {
                let mut lang_tag = normalize_lang_tag(&candidate.language);
                if settings.subtitles.convert_trad_to_simp && lang_tag == "zh-Hant" {
                    if let Some(converted) = convert_trad_to_simp_bytes(&sub_bytes) {
                        sub_bytes = converted;
                        lang_tag = "zh-Hans";
                    }
                }
                let target_path = if local_path.is_file() {
                    let stem = local_path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("subtitle");
                    local_path
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new("."))
                        .join(format!("{stem}.{lang_tag}.{ext}"))
                } else if let Some(ep_video) = find_video_in_dir(&local_path, None) {
                    let stem = ep_video
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("subtitle");
                    ep_video
                        .parent()
                        .unwrap_or(&local_path)
                        .join(format!("{stem}.{lang_tag}.{ext}"))
                } else {
                    let clean = sanitize_filename(&candidate.filename);
                    local_path.join(format!("{clean}.{lang_tag}.{ext}"))
                };

                if let Err(err) = atomic_write_bytes(&target_path, &sub_bytes) {
                    failed += 1;
                    if let Some(jid) = job_id {
                        let _ = state
                            .db
                            .update_job_step(
                                jid,
                                pct,
                                &format!("({step_num}/{total_targets}) 写入失败：{}", media.title),
                                &format!("({step_num}/{total_targets}) ✗ 写入失败：{err}"),
                            )
                            .await;
                    }
                    items.push(AutoGrabItemResult {
                        media_id: media.id,
                        title: media.title,
                        status: "failed".into(),
                        provider: Some(candidate.provider),
                        score: Some(candidate.score),
                        saved_path: None,
                        message: format!("写入文件失败：{err}"),
                    });
                    continue;
                }

                let saved_str = target_path.to_string_lossy().into_owned();
                let summary = format!(
                    "自动抓取外挂字幕 ({} · {}分){timing_suffix}",
                    candidate.provider, candidate.score
                );
                let _ = sqlx::query(
                    "UPDATE media_items SET subtitle_status = 'external', subtitle_summary = ?, updated_at = datetime('now') WHERE id = ?",
                )
                .bind(&summary)
                .bind(media.id)
                .execute(state.db.pool())
                .await;

                downloaded += 1;
                crate::engine::translation_quality::notify_telegram_event(
                    &settings.notifications,
                    crate::engine::translation_quality::TelegramEventKind::SubtitleDownload,
                    &media.title,
                    &format!("{summary}\n路径：{saved_str}"),
                )
                .await;
                if let Some(jid) = job_id {
                    let _ = state
                        .db
                        .update_job_step(
                            jid,
                            pct,
                            &format!("({step_num}/{total_targets}) 已下载《{}》字幕", media.title),
                            &format!("({step_num}/{total_targets}) ✓ 已保存：{saved_str}{timing_suffix}"),
                        )
                        .await;
                }
                items.push(AutoGrabItemResult {
                    media_id: media.id,
                    title: media.title,
                    status: "downloaded".into(),
                    provider: Some(candidate.provider),
                    score: Some(candidate.score),
                    saved_path: Some(saved_str),
                    message: format!("已自动下载（{}分）{timing_suffix}", candidate.score),
                });
            }
        }
    }

    let mut queued_llm_count = 0usize;
    let mut llm_queue_job_id: Option<i64> = None;
    if fallback_llm
        && !llm_fallback_media.is_empty()
        && settings.subtitles.has_llm_configured()
    {
        queued_llm_count = llm_fallback_media.len();
        llm_queue_job_id = launch_llm_fallback_queue_job(
            state.clone(),
            settings.clone(),
            llm_fallback_media,
            None,
        )
        .await;
    }

    if downloaded > 0 && settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
        let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
        let _ = jf.refresh_library().await;
    }

    if let Some(jid) = job_id {
        let llm_note = if queued_llm_count > 0 {
            format!(
                " · 已启动 LLM 兜底队列（{} 部，任务 #{}）",
                queued_llm_count,
                llm_queue_job_id.unwrap_or(0)
            )
        } else {
            String::new()
        };
        let _ = state
            .db
            .finish_job(
                jid,
                "completed",
                Some(&format!(
                    "检查 {} 部：下载 {} / 跳过 {} / 失败 {}{llm_note}",
                    items.len(),
                    downloaded,
                    skipped,
                    failed
                )),
                None,
            )
            .await;
    }

    Ok(AutoGrabSubtitlesResponse {
        job_id,
        started_in_background: false,
        min_score,
        processed: items.len(),
        downloaded,
        skipped,
        failed,
        queued_llm_count,
        llm_queue_job_id,
        items,
    })
}

/// Launches a single sequential background job that translates remaining missing-Chinese movies
/// or TV episodes using our 3-tier pipeline (local EN -> embedded text track -> online EN + timing check -> LLM ASS).
async fn launch_llm_fallback_queue_job(
    state: AppState,
    settings: AppSettings,
    queue: Vec<(MediaItem, PathBuf)>,
    reuse_job_id: Option<i64>,
) -> Option<i64> {
    let total_media = queue.len();
    let title = if total_media == 1 {
        format!("LLM 英文兜底翻译：{}", queue[0].0.title)
    } else {
        format!("LLM 英文兜底翻译队列（{total_media} 部）")
    };
    let queue_ids_csv: String = queue
        .iter()
        .map(|(m, _)| m.id.to_string())
        .collect::<Vec<_>>()
        .join(",");

    let job_id = acquire_or_reset_job(&state.db, reuse_job_id, "llm", &title).await;
    let state_bg = state.clone();
    let child_pid = Arc::new(AtomicU32::new(0));
    let child_pid_bg = child_pid.clone();

    let handle = tokio::spawn(async move {
        // Expand into concrete (MediaItem, local_root, video_path, season, episode, display_label) units
        let mut units: Vec<(MediaItem, PathBuf, PathBuf, Option<i32>, Option<i32>, String)> =
            Vec::new();
        for (media, local_path) in queue {
            if media.media_type == "tv" && local_path.is_dir() {
                let dir_scan = local_path.clone();
                let missing_eps = tokio::task::spawn_blocking(move || {
                    scan_series_episodes(&dir_scan)
                        .into_iter()
                        .filter(|e| !e.has_chinese_sub)
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default();
                for ep in missing_eps {
                    let lbl = format!("《{}》S{:02}E{:02}", media.title, ep.season, ep.episode);
                    units.push((
                        media.clone(),
                        local_path.clone(),
                        ep.path,
                        Some(ep.season),
                        Some(ep.episode),
                        lbl,
                    ));
                }
            } else {
                let vp = if local_path.is_file() {
                    Some(local_path.clone())
                } else {
                    find_video_in_dir(&local_path, None)
                };
                if let Some(video_path) = vp {
                    let lbl = format!("《{}》", media.title);
                    units.push((media, local_path, video_path, None, None, lbl));
                }
            }
        }

        if units.is_empty() {
            if let Some(jid) = job_id {
                let _ = state_bg
                    .db
                    .finish_job(jid, "completed", Some("队列中所有分集已覆盖中文字幕，无需翻译"), None)
                    .await;
                state_bg.jobs.unregister(jid);
            }
            return;
        }

        let total_units = units.len();
        if let Some(jid) = job_id {
            let _ = state_bg
                .db
                .update_job_step(
                    jid,
                    0.02,
                    &format!("已排入 {total_units} 个缺字视频（串行翻译，自动断点缓存）"),
                    &format!(
                        "LLM 英文兜底翻译队列启动：共 {total_units} 个视频待处理 [queue_ids: {queue_ids_csv}]"
                    ),
                )
                .await;
        }

        let mut succeeded = 0usize;
        let mut skipped_live = 0usize;
        let mut failed_notes: Vec<String> = Vec::new();
        const MAX_AUTO_COOLDOWN_SECS: u64 = 180;
        const MAX_COOLDOWN_WAITS_PER_UNIT: usize = 3;

        for (idx, (media, local_root, video_path, season, episode, lbl)) in
            units.into_iter().enumerate()
        {
            let pct_base = (idx as f64) / (total_units.max(1) as f64);
            let pct_span = 1.0 / (total_units.max(1) as f64);
            let prefix = format!("[{lbl} {}/{total_units}] ", idx + 1);

            if let Some(reason) = should_skip_media_live(&state_bg.db, media.id).await {
                skipped_live += 1;
                if let Some(jid) = job_id {
                    let _ = state_bg
                        .db
                        .update_job_step(
                            jid,
                            pct_base + pct_span,
                            &format!("{prefix}实时跳过（{reason}）"),
                            &format!("{prefix}⏭ {reason}"),
                        )
                        .await;
                }
                continue;
            }
            let vp_check = video_path.clone();
            let already_has_zh = tokio::task::spawn_blocking(move || {
                video_sidecar_chinese_status(&vp_check).0
            })
            .await
            .unwrap_or(false);
            if already_has_zh {
                skipped_live += 1;
                if let Some(jid) = job_id {
                    let _ = state_bg
                        .db
                        .update_job_step(
                            jid,
                            pct_base + pct_span,
                            &format!("{prefix}已有中文字幕，实时跳过"),
                            &format!("{prefix}⏭ 检测到已有中文字幕，实时跳过"),
                        )
                        .await;
                }
                continue;
            }

            let mut cooldown_waits = 0usize;
            loop {
                if let Some(reason) = should_skip_media_live(&state_bg.db, media.id).await {
                    skipped_live += 1;
                    if let Some(jid) = job_id {
                        let _ = state_bg
                            .db
                            .update_job_step(
                                jid,
                                pct_base + pct_span,
                                &format!("{prefix}实时跳过（{reason}）"),
                                &format!("{prefix}⏭ {reason}"),
                            )
                            .await;
                    }
                    break;
                }
                if let Err(cooldown_msg) = llm_guard::check_available(&settings.subtitles) {
                    if let Some(rem) = llm_guard::remaining_cooldown_secs(&settings.subtitles) {
                        if rem <= MAX_AUTO_COOLDOWN_SECS
                            && cooldown_waits < MAX_COOLDOWN_WAITS_PER_UNIT
                        {
                            cooldown_waits += 1;
                            if let Some(jid) = job_id {
                                let _ = state_bg
                                    .db
                                    .update_job_step(
                                        jid,
                                        pct_base,
                                        &format!(
                                            "{prefix}LLM 限流冷却中，自动等待 {rem} 秒后从断点续翻..."
                                        ),
                                        &format!(
                                            "{prefix}触发 LLM 限流冷却（{rem} 秒），自动等待结束后继续续翻（第 {cooldown_waits}/{MAX_COOLDOWN_WAITS_PER_UNIT} 次，可随时点取消）"
                                        ),
                                    )
                                    .await;
                            }
                            tokio::time::sleep(std::time::Duration::from_secs(rem + 2)).await;
                            continue;
                        }
                    }
                    let msg = format!(
                        "已完成 {succeeded}/{total_units}，{cooldown_msg}；所有已完成分集与断点已保留，冷却结束后点「重试」可继续"
                    );
                    if let Some(jid) = job_id {
                        let _ = state_bg
                            .db
                            .finish_job(jid, "failed", None, Some(&msg))
                            .await;
                        state_bg.jobs.unregister(jid);
                    }
                    return;
                }

                match translate_single_video_to_ass(
                    &state_bg,
                    &settings,
                    &media,
                    &video_path,
                    season,
                    episode,
                    &prefix,
                    pct_base,
                    pct_span,
                    job_id,
                    &child_pid_bg,
                )
                .await
                {
                    Ok(TranslateOutcome::Translated(dest, cue_count)) => {
                        succeeded += 1;
                        if media.media_type == "tv" && local_root.is_dir() {
                            recompute_series_subtitle_status(
                                &state_bg.db,
                                media.id,
                                &local_root,
                                Some("LLM 双语兜底"),
                            )
                            .await;
                        } else {
                            let _ = sqlx::query(
                                "UPDATE media_items SET subtitle_status = 'llm', subtitle_summary = 'LLM 双语 ASS 已生成', updated_at = datetime('now') WHERE id = ?",
                            )
                            .bind(media.id)
                            .execute(state_bg.db.pool())
                            .await;
                        }
                        if let Some(jid) = job_id {
                            let _ = state_bg
                                .db
                                .update_job_step(
                                    jid,
                                    pct_base + pct_span,
                                    &format!("{prefix}完成（{cue_count} 条对白）"),
                                    &format!("{prefix}✓ 已保存 {}（{cue_count} 条）", dest.display()),
                                )
                                .await;
                        }
                        break;
                    }
                    Ok(TranslateOutcome::SkippedLive(reason)) => {
                        skipped_live += 1;
                        if let Some(jid) = job_id {
                            let _ = state_bg
                                .db
                                .update_job_step(
                                    jid,
                                    pct_base + pct_span,
                                    &format!("{prefix}实时跳过（{reason}）"),
                                    &format!("{prefix}⏭ {reason}，已中止后续批次"),
                                )
                                .await;
                        }
                        break;
                    }
                    Err(err_msg) => {
                        if llm_guard::is_tripped(&settings.subtitles) {
                            if let Some(rem) =
                                llm_guard::remaining_cooldown_secs(&settings.subtitles)
                            {
                                if rem <= MAX_AUTO_COOLDOWN_SECS
                                    && cooldown_waits < MAX_COOLDOWN_WAITS_PER_UNIT
                                {
                                    cooldown_waits += 1;
                                    if let Some(jid) = job_id {
                                        let _ = state_bg
                                            .db
                                            .update_job_step(
                                                jid,
                                                pct_base,
                                                &format!(
                                                    "{prefix}LLM 限流冷却中，自动等待 {rem} 秒后从断点续翻..."
                                                ),
                                                &format!(
                                                    "{prefix}触发限流冷却（{rem} 秒），自动等待结束后从当前断点续翻（第 {cooldown_waits}/{MAX_COOLDOWN_WAITS_PER_UNIT} 次，可随时点取消）"
                                                ),
                                            )
                                            .await;
                                    }
                                    tokio::time::sleep(std::time::Duration::from_secs(rem + 2))
                                        .await;
                                    continue;
                                }
                            }
                            let suffix = if err_msg.contains("断点") {
                                ""
                            } else {
                                "（已保留断点，冷却后点「重试」即可续翻）"
                            };
                            let msg = format!("已完成 {succeeded}/{total_units}，{err_msg}{suffix}");
                            if let Some(jid) = job_id {
                                let _ = state_bg
                                    .db
                                    .finish_job(jid, "failed", None, Some(&msg))
                                    .await;
                                state_bg.jobs.unregister(jid);
                            }
                            return;
                        }
                        failed_notes.push(format!("{lbl}: {err_msg}"));
                        if let Some(jid) = job_id {
                            let _ = state_bg
                                .db
                                .update_job_step(
                                    jid,
                                    pct_base + pct_span,
                                    &format!("{prefix}跳过失败项，继续下一项..."),
                                    &format!("{prefix}✗ {err_msg}"),
                                )
                                .await;
                        }
                        break;
                    }
                }
            }
        }

        if succeeded > 0
            && settings.jellyfin.auto_refresh
            && !settings.jellyfin.url.trim().is_empty()
        {
            let jf = JellyfinClient::new(state_bg.http.clone(), settings.jellyfin);
            let _ = jf.refresh_library().await;
        }

        if let Some(jid) = job_id {
            let skip_note = if skipped_live > 0 {
                format!("，实时跳过无需字幕 {skipped_live} 项")
            } else {
                String::new()
            };
            if failed_notes.is_empty() {
                let _ = state_bg
                    .db
                    .finish_job(
                        jid,
                        "completed",
                        Some(&format!(
                            "LLM 兜底翻译队列完成：成功 {succeeded}/{total_units} 个视频{skip_note}"
                        )),
                        None,
                    )
                    .await;
            } else if succeeded > 0 || skipped_live > 0 {
                let _ = state_bg
                    .db
                    .finish_job(
                        jid,
                        "completed",
                        Some(&format!(
                            "LLM 兜底完成：成功 {succeeded}/{total_units}{skip_note}，跳过 {} 项（{}）",
                            failed_notes.len(),
                            failed_notes[0]
                        )),
                        None,
                    )
                    .await;
            } else {
                let _ = state_bg
                    .db
                    .finish_job(
                        jid,
                        "failed",
                        None,
                        Some(&format!("队列全部失败：{}", failed_notes[0])),
                    )
                    .await;
            }
            state_bg.jobs.unregister(jid);
        }
    });

    if let Some(jid) = job_id {
        state.jobs.register(jid, handle.abort_handle(), child_pid);
    }
    job_id
}

async fn download_candidate_bytes(
    state: &AppState,
    settings: &AppSettings,
    cand: &SubtitleCandidate,
) -> AppResult<Vec<u8>> {
    match cand.provider.as_str() {
        "opensubtitles" => {
            OpenSubtitlesProvider::new(
                state.http.clone(),
                settings.subtitles.opensubtitles_api_key.clone(),
            )
            .download(cand)
            .await
        }
        "opensubtitles_v3" => OpenSubtitlesPublicProvider::new(state.http.clone())
            .download(cand)
            .await,
        "tsukihime" => TsukiHimeProvider::new(state.http.clone()).download(cand).await,
        "r3sub" => R3SubProvider::new(state.http.clone())
            .with_proxy_and_auth(
                settings.subtitles.r3sub_proxy_url.clone(),
                settings.subtitles.r3sub_username.clone(),
                settings.subtitles.r3sub_password.clone(),
            )
            .download(cand)
            .await,
        "xunlei" => XunleiProvider::new(state.http.clone()).download(cand).await,
        "subdl" => {
            SubDlProvider::new(state.http.clone(), settings.subtitles.subdl_api_key.clone())
                .download(cand)
                .await
        }
        "animetosho" => AnimeToshoProvider::new(state.http.clone()).download(cand).await,
        "subhd" => {
            SubhdProvider::new(
                state.http.clone(),
                settings.subtitles.clone(),
                state.config.cache_dir(),
            )
            .download(cand)
            .await
        }
        "assrt" => {
            AssrtProvider::new(state.http.clone(), settings.subtitles.assrt_token.clone())
                .download(cand)
                .await
        }
        "zimuku" => ZimukuProvider::new(state.http.clone(), settings.subtitles.zimuku_enabled)
            .download(cand)
            .await,
        "subtitlecat" => {
            SubtitleCatProvider::new(state.http.clone(), settings.subtitles.subtitlecat_enabled)
                .download(cand)
                .await
        }
        other => Err(AppError::BadRequest(format!(
            "unsupported subtitle provider: {other}"
        ))),
    }
}

#[allow(clippy::too_many_arguments)]
async fn auto_grab_tv_series_subtitles(
    state: &AppState,
    settings: &AppSettings,
    media: &MediaItem,
    local_path: &std::path::Path,
    min_score: i32,
    explicit_ids: bool,
    relative_paths: Option<&[String]>,
    fallback_llm: bool,
    job_id: Option<i64>,
    step_num: usize,
    total_targets: usize,
    idx: usize,
) -> AutoGrabItemResult {
    let pct_base = (idx as f64) / (total_targets.max(1) as f64);
    let pct_span = 1.0 / (total_targets.max(1) as f64);

    let dir_scan = local_path.to_path_buf();
    let episodes = tokio::task::spawn_blocking(move || scan_series_episodes(&dir_scan))
        .await
        .unwrap_or_default();

    if episodes.is_empty() {
        return AutoGrabItemResult {
            media_id: media.id,
            title: media.title.clone(),
            status: "skipped".into(),
            provider: None,
            score: None,
            saved_path: None,
            message: "剧集目录中未找到可识别分集的视频文件".into(),
        };
    }

    let total_eps = episodes.len();
    let explicit_rel_set: Option<HashSet<String>> = relative_paths
        .filter(|v| !v.is_empty())
        .map(|v| {
            v.iter()
                .map(|s| s.trim().replace('\\', "/"))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .filter(|set: &HashSet<String>| !set.is_empty());

    // When specific episodes are requested, target ONLY those episodes.
    // Otherwise, when any episode truly lacks Chinese subtitles (`!e.has_chinese_sub`), target ONLY
    // the truly missing episodes (only re-check `.llm` episodes when all episodes already have subs).
    let has_truly_missing = episodes.iter().any(|e| !e.has_chinese_sub);
    let mut missing_eps: Vec<EpisodeVideoEntry> = if let Some(ref rel_set) = explicit_rel_set {
        episodes
            .into_iter()
            .filter(|e| rel_set.contains(&e.relative_path.replace('\\', "/")))
            .collect()
    } else if has_truly_missing {
        episodes
            .into_iter()
            .filter(|e| !e.has_chinese_sub)
            .collect()
    } else {
        episodes
            .into_iter()
            .filter(|e| e.has_llm_sub)
            .collect()
    };

    if missing_eps.is_empty() {
        recompute_series_subtitle_status(&state.db, media.id, local_path, None).await;
        return AutoGrabItemResult {
            media_id: media.id,
            title: media.title.clone(),
            status: "skipped".into(),
            provider: None,
            score: None,
            saved_path: None,
            message: format!("全 {total_eps} 集均已有中文字幕，已跳过"),
        };
    }

    let initial_missing = missing_eps.len();
    let search_title = media
        .original_title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| media.title.clone());

    let multi_titles =
        resolve_multilingual_titles(state, settings, &media.media_type, media.tmdb_id).await;
    let imdb_id = multi_titles
        .as_ref()
        .and_then(|m| m.imdb_id.clone())
        .or(resolve_imdb_id(state, settings, &media.media_type, media.tmdb_id).await);
    let (search_title, alt_titles) = build_multilingual_query_titles(
        &search_title,
        &[media.title.as_str()],
        multi_titles.as_ref(),
        "zh",
    );
    let missing_seasons: HashSet<i32> = missing_eps.iter().map(|e| e.season).collect();
    let only_missing_season = if missing_seasons.len() == 1 {
        missing_seasons.iter().next().copied()
    } else {
        None
    };

    let subdl = SubDlProvider::new(state.http.clone(), settings.subtitles.subdl_api_key.clone());
    let opensub = OpenSubtitlesProvider::new(
        state.http.clone(),
        settings.subtitles.opensubtitles_api_key.clone(),
    );
    let opensub_pub = OpenSubtitlesPublicProvider::new(state.http.clone());
    let tsukihime = TsukiHimeProvider::new(state.http.clone());
    let r3sub = R3SubProvider::new(state.http.clone()).with_proxy_and_auth(
        settings.subtitles.r3sub_proxy_url.clone(),
        settings.subtitles.r3sub_username.clone(),
        settings.subtitles.r3sub_password.clone(),
    );
    let xunlei = XunleiProvider::new(state.http.clone());
    let tosho = AnimeToshoProvider::new(state.http.clone());
    let subhd = SubhdProvider::new(
        state.http.clone(),
        settings.subtitles.clone(),
        state.config.cache_dir(),
    );
    let assrt = AssrtProvider::new(state.http.clone(), settings.subtitles.assrt_token.clone());
    let zimuku = ZimukuProvider::new(state.http.clone(), settings.subtitles.zimuku_enabled);
    let subcat =
        SubtitleCatProvider::new(state.http.clone(), settings.subtitles.subtitlecat_enabled);

    let mut saved_total = 0usize;
    let mut last_provider: Option<String> = None;
    let mut first_saved_path: Option<String> = None;
    let mut notes: Vec<String> = Vec::new();

    // Phase 0: LocalSibling reuse for episodes having another same-duration local encode with human Chinese sub
    if settings.subtitles.local_sibling_enabled {
        let mut reused_keys: HashSet<(i32, i32)> = HashSet::new();
        for ep in &missing_eps {
            let ep_path = ep.path.clone();
            let ep_key = (ep.season, ep.episode);
            if let Ok(Some(sib)) = tokio::task::spawn_blocking(move || {
                find_local_sibling_chinese_subtitle(&ep_path, Some(ep_key))
            })
            .await
            {
                if let Ok(bytes) = std::fs::read(&sib) {
                    let ext = sib.extension().and_then(|e| e.to_str()).unwrap_or("srt");
                    let lang = subtitle_ext::detect_uploaded_subtitle_lang(
                        sib.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                        &bytes,
                    );
                    let stem = ep.path.file_stem().and_then(|s| s.to_str()).unwrap_or("sub");
                    let dest = ep
                        .path
                        .parent()
                        .unwrap_or(local_path)
                        .join(format!("{stem}.{lang}.{ext}"));
                    if atomic_write_bytes(&dest, &bytes).is_ok() {
                        saved_total += 1;
                        reused_keys.insert(ep_key);
                        last_provider = Some("localsibling".to_string());
                        if first_saved_path.is_none() {
                            first_saved_path = Some(dest.display().to_string());
                        }
                    }
                }
            }
        }
        if !reused_keys.is_empty() {
            missing_eps.retain(|e| !reused_keys.contains(&(e.season, e.episode)));
        }
    }

    // When only a few individual episodes are missing (<= 4 out of a larger season, or explicitly
    // targeted relative_paths), skip redundant whole-season pack queries and directly run targeted
    // per-episode search for ONLY the missing episodes!
    let targeted_individual_only = explicit_rel_set.is_some()
        || (!missing_eps.is_empty() && missing_eps.len() <= 4 && total_eps > missing_eps.len());
    let mut best_score: Option<i32> = None;

    // ---------------- Phase A: Try Season Pack first (when missing many episodes) ----------------
    if !targeted_individual_only && !missing_eps.is_empty() {
    if let Some(jid) = job_id {
        let _ = state
            .db
            .update_job_step(
                jid,
                pct_base + pct_span * 0.15,
                &format!(
                    "({step_num}/{total_targets}) 《{}》缺 {initial_missing}/{total_eps} 集，先尝试整季字幕包...",
                    media.title
                ),
                &format!(
                    "({step_num}/{total_targets}) 剧集《{}》待补 {initial_missing}/{total_eps} 集，先检索整季包（关键词：{search_title}）",
                    media.title
                ),
            )
            .await;
    }

    let pack_query = SubtitleSearchQuery {
        tmdb_id: (media.tmdb_id > 0).then_some(media.tmdb_id),
        imdb_id: imdb_id.clone(),
        media_type: Some(media.media_type.clone()),
        title: search_title.clone(),
        alt_titles: alt_titles.clone(),
        season: only_missing_season,
        episode: None,
        languages: settings.subtitles.languages.clone(),
    };
    let (r1, r2, r3, r3b, r4, r5, r6, r7, r8, r9) = tokio::join!(
        opensub.search(&pack_query),
        tsukihime.search(&pack_query),
        r3sub.search(&pack_query),
        xunlei.search(&pack_query),
        subdl.search(&pack_query),
        tosho.search(&pack_query),
        subhd.search(&pack_query),
        assrt.search(&pack_query),
        zimuku.search(&pack_query),
        subcat.search(&pack_query)
    );
    let mut pack_candidates = Vec::new();
    for r in [r1, r2, r3, r3b, r4, r5, r6, r7, r8, r9].into_iter().flatten() {
        pack_candidates.extend(r);
    }
    if !media.title.eq_ignore_ascii_case(&search_title)
        && pack_candidates.iter().map(|c| c.score).max().unwrap_or(0) < min_score
    {
        let alt_q = SubtitleSearchQuery {
            title: media.title.clone(),
            ..pack_query.clone()
        };
        let (a1, a2, a3) = tokio::join!(
            tsukihime.search(&alt_q),
            r3sub.search(&alt_q),
            tosho.search(&alt_q)
        );
        let mut seen: HashSet<(String, String)> = pack_candidates
            .iter()
            .map(|c| (c.provider.clone(), c.id.clone()))
            .collect();
        for r in [a1, a2, a3].into_iter().flatten() {
            for c in r {
                if seen.insert((c.provider.clone(), c.id.clone())) {
                    pack_candidates.push(c);
                }
            }
        }
    }
    pack_candidates.sort_by(|a, b| b.score.cmp(&a.score));
    best_score = pack_candidates.first().map(|c| c.score);

    // Partition candidates into archive season packs vs already-fetched single-episode tracks (e.g. TsukiHime/AnimeTosho .xz)
    let mut archive_cands: Vec<SubtitleCandidate> = Vec::new();
    let mut single_ep_cands: Vec<SubtitleCandidate> = Vec::new();
    for cand in pack_candidates
        .into_iter()
        .filter(|c| c.score >= min_score)
    {
        let dl_lower = cand.download_url.to_lowercase();
        let is_archive = dl_lower.contains(".zip")
            || dl_lower.contains(".rar")
            || dl_lower.contains(".7z")
            || cand.provider == "subdl";
        if is_archive {
            archive_cands.push(cand);
        } else {
            single_ep_cands.push(cand);
        }
    }

    // Phase A1: Try up to top 2 archive season packs
    for cand in archive_cands.into_iter().take(2) {
        if missing_eps.is_empty() {
            break;
        }
        let Ok(raw_bytes) = download_candidate_bytes(state, settings, &cand).await else {
            continue;
        };
        let fname = cand.filename.clone();
        let Ok(Ok(extracted)) = tokio::task::spawn_blocking(move || {
            extract_all_subtitles(&raw_bytes, &fname, false)
        })
        .await
        else {
            continue;
        };

        let matched = match_extracted_to_episodes(&extracted, &missing_eps);
        if matched.is_empty() {
            continue;
        }

        let mut saved_keys: HashSet<(i32, i32)> = HashSet::new();
        let mut sibling_offsets: Vec<f64> = Vec::new();
        let mut deferred_consensus: Vec<(
            EpisodeVideoEntry,
            ExtractedSubtitleFile,
            TimingVerdict,
            String,
            String,
        )> = Vec::new();
        for (ep, cand_files) in matched {
            let timing_ref = if settings.subtitles.timing_validation_enabled {
                extract_or_load_reference(&ep.path, &state.config.timing_cache_dir())
                    .await
                    .ok()
            } else {
                None
            };
            let mut ep_saved = false;
            let mut best_near_miss: Option<(ExtractedSubtitleFile, TimingVerdict, String, String)> =
                None;
            for mut file in cand_files {
                let mut lang_tag = normalize_lang_tag(&cand.language);
                if settings.subtitles.convert_trad_to_simp && lang_tag == "zh-Hant" {
                    let b = file.bytes.clone();
                    if let Ok(Some(converted)) =
                        tokio::task::spawn_blocking(move || convert_trad_to_simp_bytes(&b)).await
                    {
                        file.bytes = converted;
                        lang_tag = "zh-Hans";
                    }
                }

                if let Some(ref reference) = timing_ref {
                    let sub_text = decode_subtitle_bytes(&file.bytes);
                    let (verdict, aligned) = validate_and_align_subtitle(
                        reference,
                        &sub_text,
                        settings.subtitles.timing_auto_shift,
                        Some(ep.path.as_path()),
                    )
                    .await;
                    if !verdict.accepted {
                        let better = best_near_miss
                            .as_ref()
                            .is_none_or(|(_, prev_v, _, _)| verdict.score > prev_v.score);
                        if better {
                            best_near_miss = Some((file, verdict, sub_text, lang_tag.to_string()));
                        }
                        continue;
                    }
                    sibling_offsets.push(verdict.offset_secs);
                    if let Some(fixed) = aligned {
                        file.bytes = fixed.into_bytes();
                    }
                }

                let stem = ep
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("subtitle");
                let dest = ep
                    .path
                    .parent()
                    .unwrap_or(local_path)
                    .join(format!("{stem}.{lang_tag}.{}", file.ext));
                if std::fs::write(&dest, &file.bytes).is_ok() {
                    saved_total += 1;
                    saved_keys.insert((ep.season, ep.episode));
                    last_provider = Some(cand.provider.clone());
                    if first_saved_path.is_none() {
                        first_saved_path = Some(dest.to_string_lossy().into_owned());
                    }
                    ep_saved = true;
                    break;
                }
            }
            if !ep_saved {
                if let Some((file, verdict, sub_text, lang_tag)) = best_near_miss {
                    deferred_consensus.push((ep, file, verdict, sub_text, lang_tag));
                } else {
                    notes.push(format!("S{:02}E{:02} 季包验轴拒绝", ep.season, ep.episode));
                }
            }
        }

        // Pack-level consensus pass: rescue quiet/music-heavy episodes from the SAME verified pack
        // when >= 3 sibling episodes already passed with a tightly consistent offset.
        for (ep, mut file, verdict, sub_text, lang_tag) in deferred_consensus {
            if let Some((_cons_verdict, aligned)) = try_accept_with_pack_consensus(
                &verdict,
                &sub_text,
                settings.subtitles.timing_auto_shift,
                &sibling_offsets,
            ) {
                if let Some(fixed) = aligned {
                    file.bytes = fixed.into_bytes();
                }
                let stem = ep
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("subtitle");
                let dest = ep
                    .path
                    .parent()
                    .unwrap_or(local_path)
                    .join(format!("{stem}.{lang_tag}.{}", file.ext));
                if std::fs::write(&dest, &file.bytes).is_ok() {
                    saved_total += 1;
                    saved_keys.insert((ep.season, ep.episode));
                    last_provider = Some(cand.provider.clone());
                    if first_saved_path.is_none() {
                        first_saved_path = Some(dest.to_string_lossy().into_owned());
                    }
                    continue;
                }
            }
            if !verdict.inconclusive {
                if let Some(fp) = compute_video_fingerprint(&ep.path) {
                    let ckey =
                        canonical_subtitle_rejection_key(&cand.provider, &cand.id, &cand.download_url);
                    let chash = subtitle_content_hash(&file.bytes);
                    let _ = state
                        .db
                        .record_subtitle_rejection(
                            media.id,
                            &fp,
                            &ckey,
                            Some(&chash),
                            &cand.provider,
                            &cand.filename,
                            &verdict.summary,
                            "auto_timing",
                            SUBTITLE_VERIFIER_VERSION,
                        )
                        .await;
                }
            }
            notes.push(format!("S{:02}E{:02} 季包验轴拒绝", ep.season, ep.episode));
        }

        if !saved_keys.is_empty() {
            missing_eps.retain(|e| !saved_keys.contains(&(e.season, e.episode)));
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        pct_base + pct_span * 0.35,
                        &format!(
                            "({step_num}/{total_targets}) 《{}》季包拆解写入 {} 集，剩余 {} 集待补",
                            media.title,
                            saved_keys.len(),
                            missing_eps.len()
                        ),
                        &format!(
                            "({step_num}/{total_targets}) 季包 {} 命中并写入 {} 集（剩余 {} 集）",
                            cand.filename,
                            saved_keys.len(),
                            missing_eps.len()
                        ),
                    )
                    .await;
            }
        }
    }

    // Phase A2: Reuse already-fetched per-episode candidates (e.g. TsukiHime/AnimeTosho batch .xz tracks)
    // without making redundant per-episode HTTP search round-trips!
    if !missing_eps.is_empty() && !single_ep_cands.is_empty() {
        let unique_seasons: HashSet<i32> = missing_eps.iter().map(|e| e.season).collect();
        let single_season = unique_seasons.len() == 1;
        let mut saved_keys: HashSet<(i32, i32)> = HashSet::new();

        for ep in &missing_eps {
            let ep_fp = compute_video_fingerprint(&ep.path);
            let mut ep_rej_keys: HashSet<String> = HashSet::new();
            if let Some(ref fp) = ep_fp {
                if let Ok(rejs) = state
                    .db
                    .list_subtitle_rejections_for_video(fp, SUBTITLE_VERIFIER_VERSION)
                    .await
                {
                    for r in rejs {
                        ep_rej_keys.insert(r.candidate_key);
                    }
                }
            }
            let matching_cands: Vec<&SubtitleCandidate> = single_ep_cands
                .iter()
                .filter(|c| {
                    let ckey =
                        canonical_subtitle_rejection_key(&c.provider, &c.id, &c.download_url);
                    if ep_rej_keys.contains(&ckey) {
                        return false;
                    }
                    let (cs, ce) = parse_episode_key_from_filename(&c.filename);
                    ce == Some(ep.episode)
                        && match cs {
                            Some(s) => s == ep.season,
                            None => single_season || ep.season == 1,
                        }
                })
                .take(3)
                .collect();
            if matching_cands.is_empty() {
                continue;
            }

            let timing_ref = if settings.subtitles.timing_validation_enabled {
                extract_or_load_reference(&ep.path, &state.config.timing_cache_dir())
                    .await
                    .ok()
            } else {
                None
            };

            for cand in matching_cands {
                let Ok(raw_bytes) = download_candidate_bytes(state, settings, cand).await else {
                    continue;
                };
                let fname = cand.filename.clone();
                let Ok(Ok(extracted)) = tokio::task::spawn_blocking(move || {
                    extract_all_subtitles(&raw_bytes, &fname, false)
                })
                .await
                else {
                    continue;
                };
                let Some(mut file) = extracted.into_iter().next() else {
                    continue;
                };

                if let Some(ref reference) = timing_ref {
                    let sub_text = decode_subtitle_bytes(&file.bytes);
                    let (verdict, aligned) = validate_and_align_subtitle(
                        reference,
                        &sub_text,
                        settings.subtitles.timing_auto_shift,
                        Some(ep.path.as_path()),
                    )
                    .await;
                    if !verdict.accepted {
                        if !verdict.inconclusive {
                            if let Some(fp) = compute_video_fingerprint(&ep.path) {
                                let ckey = canonical_subtitle_rejection_key(
                                    &cand.provider,
                                    &cand.id,
                                    &cand.download_url,
                                );
                                let chash = subtitle_content_hash(&file.bytes);
                                let _ = state
                                    .db
                                    .record_subtitle_rejection(
                                        media.id,
                                        &fp,
                                        &ckey,
                                        Some(&chash),
                                        &cand.provider,
                                        &cand.filename,
                                        &verdict.summary,
                                        "auto_timing",
                                        SUBTITLE_VERIFIER_VERSION,
                                    )
                                    .await;
                            }
                        }
                        continue;
                    }
                    if let Some(fixed) = aligned {
                        file.bytes = fixed.into_bytes();
                    }
                }

                let mut lang_tag = normalize_lang_tag(&cand.language);
                if settings.subtitles.convert_trad_to_simp && lang_tag == "zh-Hant" {
                    let b = file.bytes.clone();
                    if let Ok(Some(converted)) =
                        tokio::task::spawn_blocking(move || convert_trad_to_simp_bytes(&b)).await
                    {
                        file.bytes = converted;
                        lang_tag = "zh-Hans";
                    }
                }

                let stem = ep
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("subtitle");
                let dest = ep
                    .path
                    .parent()
                    .unwrap_or(local_path)
                    .join(format!("{stem}.{lang_tag}.{}", file.ext));
                if std::fs::write(&dest, &file.bytes).is_ok() {
                    saved_total += 1;
                    saved_keys.insert((ep.season, ep.episode));
                    last_provider = Some(cand.provider.clone());
                    if first_saved_path.is_none() {
                        first_saved_path = Some(dest.to_string_lossy().into_owned());
                    }
                    break;
                }
            }
        }

        if !saved_keys.is_empty() {
            missing_eps.retain(|e| !saved_keys.contains(&(e.season, e.episode)));
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        pct_base + pct_span * 0.45,
                        &format!(
                            "({step_num}/{total_targets}) 《{}》复用整季列表直接补齐 {} 集，剩余 {} 集待逐集检索",
                            media.title,
                            saved_keys.len(),
                            missing_eps.len()
                        ),
                        &format!(
                            "({step_num}/{total_targets}) 直接复用首轮单集候选写入 {} 集（剩余 {} 集）",
                            saved_keys.len(),
                            missing_eps.len()
                        ),
                    )
                    .await;
            }
        }
    }
    }

    // ---------------- Phase B: Per-Episode Targeted Search (+ Auto-Season Probing) ----------------
    if !missing_eps.is_empty() {
        let ep_cap = if explicit_ids { missing_eps.len() } else { 10 };
        let to_search: Vec<EpisodeVideoEntry> = missing_eps.into_iter().take(ep_cap).collect();
        let to_search_len = to_search.len();
        let mut inferred_root_season: Option<i32> = None;
        let mut season_probe_attempted = false;

        for (ep_idx, ep) in to_search.into_iter().enumerate() {
            let is_root_default = ep.season == 1 && !ep.relative_path.contains('/');
            let eff_season = if is_root_default {
                inferred_root_season.unwrap_or(1)
            } else {
                ep.season
            };

            if let Some(jid) = job_id {
                let ep_pct = pct_base
                    + pct_span * (0.45 + 0.50 * ((ep_idx + 1) as f64 / to_search_len.max(1) as f64));
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        ep_pct,
                        &format!(
                            "({step_num}/{total_targets}) 《{}》逐集搜字幕 S{:02}E{:02} ({}/{to_search_len})...",
                            media.title,
                            eff_season,
                            ep.episode,
                            ep_idx + 1
                        ),
                        &format!(
                            "({step_num}/{total_targets}) 逐集搜索《{}》S{:02}E{:02}",
                            media.title, eff_season, ep.episode
                        ),
                    )
                    .await;
            }

            let mut ep_alts = alt_titles.clone();
            append_season_arc_titles(
                &search_title,
                &mut ep_alts,
                multi_titles.as_ref(),
                Some(eff_season),
            );
            for sub_t in extract_sub_series_title_from_path(&ep.path) {
                for v in clean_subtitle_search_variants(&sub_t) {
                    if !v.eq_ignore_ascii_case(&search_title)
                        && !ep_alts.iter().any(|x| x.eq_ignore_ascii_case(&v))
                    {
                        ep_alts.push(v);
                    }
                }
            }

            let ep_query = SubtitleSearchQuery {
                tmdb_id: (media.tmdb_id > 0).then_some(media.tmdb_id),
                imdb_id: imdb_id.clone(),
                media_type: Some(media.media_type.clone()),
                title: search_title.clone(),
                alt_titles: ep_alts,
                season: Some(eff_season),
                episode: Some(ep.episode),
                languages: settings.subtitles.languages.clone(),
            };
            let (e1, e1b, e2, e3, e3b, e4, e5, e6, e7, e8, e9) = tokio::join!(
                opensub.search(&ep_query),
                opensub_pub.search(&ep_query),
                tsukihime.search(&ep_query),
                r3sub.search(&ep_query),
                xunlei.search(&ep_query),
                subdl.search(&ep_query),
                tosho.search(&ep_query),
                subhd.search(&ep_query),
                assrt.search(&ep_query),
                zimuku.search(&ep_query),
                subcat.search(&ep_query)
            );
            let mut ep_cands = Vec::new();
            for r in [e1, e1b, e2, e3, e3b, e4, e5, e6, e7, e8, e9].into_iter().flatten() {
                ep_cands.extend(r);
            }
            if !media.title.eq_ignore_ascii_case(&search_title)
                && ep_cands.iter().map(|c| c.score).max().unwrap_or(0) < min_score
            {
                let alt_q = SubtitleSearchQuery {
                    title: media.title.clone(),
                    ..ep_query.clone()
                };
                let (a1, a2, a3) = tokio::join!(
                    tsukihime.search(&alt_q),
                    r3sub.search(&alt_q),
                    tosho.search(&alt_q)
                );
                let mut seen: HashSet<(String, String)> = ep_cands
                    .iter()
                    .map(|c| (c.provider.clone(), c.id.clone()))
                    .collect();
                for r in [a1, a2, a3].into_iter().flatten() {
                    for c in r {
                        if seen.insert((c.provider.clone(), c.id.clone())) {
                            ep_cands.push(c);
                        }
                    }
                }
            }
            ep_cands.sort_by(|a, b| b.score.cmp(&a.score));
            if let Some(top) = ep_cands.first().map(|c| c.score) {
                best_score = Some(best_score.map_or(top, |b| b.max(top)));
            }

            let ep_pool: Vec<SubtitleCandidate> = ep_cands
                .into_iter()
                .filter(|c| c.score >= min_score)
                .take(3)
                .collect();
            if ep_pool.is_empty() {
                continue;
            }

            let timing_ref = if settings.subtitles.timing_validation_enabled {
                extract_or_load_reference(&ep.path, &state.config.timing_cache_dir())
                    .await
                    .ok()
            } else {
                None
            };

            let mut ep_saved = false;
            let mut low_corr_rejections = 0usize;
            for cand in ep_pool {
                let Ok(raw_bytes) = download_candidate_bytes(state, settings, &cand).await else {
                    continue;
                };
                let fname = cand.filename.clone();
                let target_s = eff_season;
                let target_e = ep.episode;
                let picked = tokio::task::spawn_blocking(move || {
                    let all = extract_all_subtitles(&raw_bytes, &fname, false)?;
                    // Prefer an entry explicitly matching this episode, else top entry
                    let exact = all.iter().find(|f| {
                        let (fs, fe) = parse_episode_key_from_filename(&f.filename);
                        fe == Some(target_e) && (fs.is_none() || fs == Some(target_s))
                    });
                    if let Some(m) = exact {
                        Ok((m.ext.clone(), m.bytes.clone()))
                    } else {
                        all.into_iter()
                            .next()
                            .map(|f| (f.ext, f.bytes))
                            .ok_or_else(|| AppError::NotFound("no subtitle in archive".into()))
                    }
                })
                .await;

                let Ok(Ok((ext, mut sub_bytes))) = picked else {
                    continue;
                };

                if let Some(ref reference) = timing_ref {
                    let sub_text = decode_subtitle_bytes(&sub_bytes);
                    let (verdict, aligned) = validate_and_align_subtitle(
                        reference,
                        &sub_text,
                        settings.subtitles.timing_auto_shift,
                        Some(ep.path.as_path()),
                    )
                    .await;
                    if !verdict.accepted {
                        if verdict.score < 0.22 {
                            low_corr_rejections += 1;
                        }
                        continue;
                    }
                    if let Some(fixed) = aligned {
                        sub_bytes = fixed.into_bytes();
                    }
                }

                let mut lang_tag = normalize_lang_tag(&cand.language);
                if settings.subtitles.convert_trad_to_simp && lang_tag == "zh-Hant" {
                    let b = sub_bytes.clone();
                    if let Ok(Some(converted)) =
                        tokio::task::spawn_blocking(move || convert_trad_to_simp_bytes(&b)).await
                    {
                        sub_bytes = converted;
                        lang_tag = "zh-Hans";
                    }
                }

                let stem = ep
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("subtitle");
                let dest = ep
                    .path
                    .parent()
                    .unwrap_or(local_path)
                    .join(format!("{stem}.{lang_tag}.{ext}"));
                if std::fs::write(&dest, &sub_bytes).is_ok() {
                    saved_total += 1;
                    ep_saved = true;
                    last_provider = Some(cand.provider.clone());
                    if first_saved_path.is_none() {
                        first_saved_path = Some(dest.to_string_lossy().into_owned());
                    }
                    break;
                }
            }

            // Adaptive Timing-Rejection Auto-Season Probing:
            // If root-level files defaulted to Season 1 and >=2 high-score S01 candidates failed
            // acoustic/embedded timing with low correlation, probe Season 2..3 using timing proof!
            if !ep_saved
                && is_root_default
                && inferred_root_season.is_none()
                && !season_probe_attempted
                && low_corr_rejections >= 2
                && media.tmdb_id > 0
            {
                if let Some(ref reference) = timing_ref {
                    season_probe_attempted = true;
                    let tmdb = TmdbClient::new(state.http.clone(), settings.tmdb.clone());
                    if let Ok(detail) = tmdb.detail("tv", media.tmdb_id).await {
                        let max_s = detail.number_of_seasons.unwrap_or(1).clamp(1, 3) as i32;
                        'probe: for probe_s in 2..=max_s {
                            let pq = SubtitleSearchQuery {
                                season: Some(probe_s),
                                ..ep_query.clone()
                            };
                            let (p1, p2, p3, p4) = tokio::join!(
                                opensub_pub.search(&pq),
                                tsukihime.search(&pq),
                                xunlei.search(&pq),
                                subdl.search(&pq)
                            );
                            let mut pcands: Vec<SubtitleCandidate> = [p1, p2, p3, p4]
                                .into_iter()
                                .flatten()
                                .flatten()
                                .filter(|c| c.score >= min_score)
                                .collect();
                            pcands.sort_by(|a, b| b.score.cmp(&a.score));

                            for cand in pcands.into_iter().take(2) {
                                let Ok(raw_bytes) =
                                    download_candidate_bytes(state, settings, &cand).await
                                else {
                                    continue;
                                };
                                let fname = cand.filename.clone();
                                let te = ep.episode;
                                let Ok(Ok((ext, mut sub_bytes))) =
                                    tokio::task::spawn_blocking(move || {
                                        let all = extract_all_subtitles(&raw_bytes, &fname, false)?;
                                        let exact = all.iter().find(|f| {
                                            let (fs, fe) =
                                                parse_episode_key_from_filename(&f.filename);
                                            fe == Some(te)
                                                && (fs.is_none() || fs == Some(probe_s))
                                        });
                                        if let Some(m) = exact {
                                            Ok((m.ext.clone(), m.bytes.clone()))
                                        } else {
                                            all.into_iter()
                                                .next()
                                                .map(|f| (f.ext, f.bytes))
                                                .ok_or_else(|| {
                                                    AppError::NotFound("no sub".into())
                                                })
                                        }
                                    })
                                    .await
                                else {
                                    continue;
                                };

                                let sub_text = decode_subtitle_bytes(&sub_bytes);
                                let (verdict, aligned) = validate_and_align_subtitle(
                                    reference,
                                    &sub_text,
                                    settings.subtitles.timing_auto_shift,
                                    Some(ep.path.as_path()),
                                )
                                .await;
                                if verdict.accepted
                                    && verdict.score >= 0.28
                                    && verdict.peak_z >= 4.0
                                {
                                    if let Some(fixed) = aligned {
                                        sub_bytes = fixed.into_bytes();
                                    }
                                    let lang_tag = normalize_lang_tag(&cand.language);
                                    let stem = ep
                                        .path
                                        .file_stem()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("subtitle");
                                    let dest = ep
                                        .path
                                        .parent()
                                        .unwrap_or(local_path)
                                        .join(format!("{stem}.{lang_tag}.{ext}"));
                                    if std::fs::write(&dest, &sub_bytes).is_ok() {
                                        saved_total += 1;
                                        inferred_root_season = Some(probe_s);
                                        last_provider = Some(cand.provider.clone());
                                        if first_saved_path.is_none() {
                                            first_saved_path =
                                                Some(dest.to_string_lossy().into_owned());
                                        }
                                        if let Some(jid) = job_id {
                                            let _ = state
                                                .db
                                                .update_job_step(
                                                    jid,
                                                    pct_base + pct_span * 0.55,
                                                    &format!(
                                                        "({step_num}/{total_targets}) 验轴反推《{}》实际为第 {probe_s} 季，后续自动按 S{probe_s:02} 检索",
                                                        media.title
                                                    ),
                                                    &format!(
                                                        "({step_num}/{total_targets}) ✓ 验轴反推探季成功：S01 全拒但 S{probe_s:02}E{:02} 命中（相关 {:.2}，Z={:.1}），自动切换为第 {probe_s} 季",
                                                        ep.episode, verdict.score, verdict.peak_z
                                                    ),
                                                )
                                                .await;
                                        }
                                        break 'probe;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    recompute_series_subtitle_status(
        &state.db,
        media.id,
        local_path,
        last_provider.as_deref(),
    )
    .await;

    if saved_total > 0 {
        let msg = format!(
            "剧集补齐 {saved_total}/{initial_missing} 集缺字分集（总计 {total_eps} 集）"
        );
        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(
                    jid,
                    pct_base + pct_span,
                    &format!("({step_num}/{total_targets}) 《{}》{msg}", media.title),
                    &format!("({step_num}/{total_targets}) ✓ 《{}》{msg}", media.title),
                )
                .await;
        }
        crate::engine::translation_quality::notify_telegram_event(
            &settings.notifications,
            crate::engine::translation_quality::TelegramEventKind::SubtitleDownload,
            &media.title,
            &msg,
        )
        .await;
        AutoGrabItemResult {
            media_id: media.id,
            title: media.title.clone(),
            status: "downloaded".into(),
            provider: last_provider,
            score: best_score,
            saved_path: first_saved_path,
            message: msg,
        }
    } else {
        let detail = if notes.is_empty() {
            if fallback_llm {
                format!(
                    "整季包与逐集搜索均未命中合格中文字幕（待补 {initial_missing}/{total_eps} 集），将自动转入英字 → LLM 兜底翻译队列"
                )
            } else {
                format!(
                    "整季包与逐集搜索均未命中合格中文字幕（待补 {initial_missing}/{total_eps} 集，在设置中配置 LLM 后将自动翻译兜底）"
                )
            }
        } else {
            format!("未能保存字幕：{}", notes.join("；"))
        };
        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(
                    jid,
                    pct_base + pct_span,
                    &format!("({step_num}/{total_targets}) 跳过《{}》：{detail}", media.title),
                    &format!("({step_num}/{total_targets}) 跳过《{}》：{detail}", media.title),
                )
                .await;
        }
        AutoGrabItemResult {
            media_id: media.id,
            title: media.title.clone(),
            status: "skipped".into(),
            provider: None,
            score: best_score,
            saved_path: None,
            message: detail,
        }
    }
}

#[utoipa::path(post, path = "/api/subtitles/translate", request_body = TranslateSubtitleInput, responses((status = 200, body = TranslateSubtitleResponse)))]
async fn translate_subtitle(
    State(state): State<AppState>,
    Json(input): Json<TranslateSubtitleInput>,
) -> AppResult<Json<TranslateSubtitleResponse>> {
    Ok(Json(translate_subtitle_with_job(state, input, None).await?))
}

enum TranslateOutcome {
    Translated(PathBuf, usize),
    SkippedLive(&'static str),
}

/// Re-checks SQLite live before starting the next queued media/episode/batch so that marking
/// a title as "无需字幕" (`ignored`) or deleting it immediately skips all remaining work.
async fn should_skip_media_live(db: &Database, media_id: i64) -> Option<&'static str> {
    match db.get_media(media_id).await {
        Ok(None) => Some("该作品已从媒体库删除，自动跳过"),
        Ok(Some(m)) if m.subtitle_status == "ignored" => Some("已标记为无需字幕，实时跳过"),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
async fn translate_single_video_to_ass(
    state: &AppState,
    settings: &AppSettings,
    media: &MediaItem,
    video_path: &std::path::Path,
    season: Option<i32>,
    episode: Option<i32>,
    prefix_label: &str,
    pct_base: f64,
    pct_span: f64,
    job_id: Option<i64>,
    child_pid: &Arc<AtomicU32>,
) -> Result<TranslateOutcome, String> {
    if let Some(reason) = should_skip_media_live(&state.db, media.id).await {
        return Ok(TranslateOutcome::SkippedLive(reason));
    }
    let cache_dir = state.config.subtitle_cache_dir();
    let cache_path = subtitle_cache_path(&cache_dir, media.id, video_path);

    let mut detected_source_lang = if media.is_anime {
        "jpn".to_string()
    } else {
        "eng".to_string()
    };

    let mut cues = if let Some(cached) = load_cached_cues(&cache_path) {
        let already_done = cached
            .iter()
            .filter(|c| c.translated_text.as_deref().is_some_and(|t| !t.trim().is_empty()))
            .count();
        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(
                    jid,
                    pct_base + pct_span * 0.16,
                    &format!("{prefix_label}命中缓存（{already_done}/{} 条已翻译）", cached.len()),
                    &format!(
                        "{prefix_label}命中项目缓存：{}（共 {} 条，已续传 {} 条）",
                        cache_path.display(),
                        cached.len(),
                        already_done
                    ),
                )
                .await;
        }
        cached
    } else {
        // Priority 1: Local external English subtitle beside this video (verified against timing when enabled!)
        let mut local_en_cues: Option<(PathBuf, Vec<DialogueCue>)> = None;
        if let Some(en_path) = find_local_english_subtitle(video_path) {
            if let Ok(bytes) = std::fs::read(&en_path) {
                let mut sub_text = decode_subtitle_bytes(&bytes);
                let mut timing_ok = true;
                if settings.subtitles.timing_validation_enabled {
                    if let Ok(timing_ref) =
                        extract_or_load_reference(video_path, &state.config.timing_cache_dir()).await
                    {
                        let (verdict, aligned) = validate_and_align_subtitle(
                            &timing_ref,
                            &sub_text,
                            settings.subtitles.timing_auto_shift,
                            Some(video_path),
                        )
                        .await;
                        if verdict.accepted {
                            if let Some(fixed) = aligned {
                                sub_text = fixed;
                            }
                        } else {
                            tracing::warn!(
                                path = %en_path.display(),
                                reason = %verdict.summary,
                                "local external English subtitle failed timing check before LLM translation; skipping"
                            );
                            timing_ok = false;
                        }
                    }
                }
                if timing_ok {
                    let parsed = parse_subtitle_bytes_to_cues(sub_text.as_bytes());
                    if parsed.len() >= 10 {
                        local_en_cues = Some((en_path, parsed));
                    }
                }
            }
        }

        let extracted = if let Some((en_path, parsed)) = local_en_cues {
            detected_source_lang = "eng".to_string();
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        pct_base + pct_span * 0.14,
                        &format!("{prefix_label}使用已验轴本地英文字幕（{} 条对白）", parsed.len()),
                        &format!("{prefix_label}直接读取本地英文字幕：{}", en_path.display()),
                    )
                    .await;
            }
            parsed
        } else {
            // Priority 2: Extract embedded text subtitle track via ffmpeg (prioritizing work's original language)
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        pct_base + pct_span * 0.08,
                        &format!("{prefix_label}正在提取内封文本字幕..."),
                        &format!("{prefix_label}开始处理视频：{}", video_path.display()),
                    )
                    .await;
            }

            let pref_orig_lang: Option<String> = if media.is_anime {
                Some("jpn".to_string())
            } else {
                None
            };
            let video_for_extract = video_path.to_path_buf();
            let pid_for_extract = child_pid.clone();
            let embedded_res = tokio::task::spawn_blocking(move || {
                extract_embedded_text_cues_with_lang_and_pid(
                    &video_for_extract,
                    pref_orig_lang.as_deref(),
                    Some(&pid_for_extract),
                )
            })
            .await;

            match embedded_res {
                Ok(Ok((c, lang))) if c.len() >= 10 => {
                    detected_source_lang = lang;
                    c
                }
                embedded_err => {
                    let reason = match embedded_err {
                        Ok(Ok((c, _))) => format!("内封字幕过短（仅 {} 条）", c.len()),
                        Ok(Err(e)) => e.to_string(),
                        Err(e) => format!("提取任务异常：{e}"),
                    };
                    // Priority 3: Search & download online English subtitle -> timing-align -> translate!
                    if let Some(jid) = job_id {
                        let _ = state
                            .db
                            .update_job_step(
                                jid,
                                pct_base + pct_span * 0.11,
                                &format!("{prefix_label}无可用内封字幕，自动搜索在线英文字幕..."),
                                &format!("{prefix_label}内封字幕不可用（{reason}），切换为搜索在线英文字幕"),
                            )
                            .await;
                    }
                    match fetch_online_english_cues(
                        state,
                        settings,
                        media,
                        video_path,
                        season,
                        episode,
                        job_id,
                    )
                    .await
                    {
                        Ok(en_cues) => {
                            detected_source_lang = "eng".to_string();
                            en_cues
                        }
                        Err(en_err) => {
                            let err_msg = format!(
                                "{prefix_label}无法获取源字幕：内封提取失败（{reason}），在线英文字幕也失败（{en_err}）"
                            );
                            send_llm_translation_notification(
                                &state.http,
                                &settings.subtitles,
                                &media.title,
                                false,
                                &err_msg,
                            )
                            .await;
                            return Err(err_msg);
                        }
                    }
                }
            }
        };

        let extracted = if settings.subtitles.llm_omit_hi_cues {
            let filtered = strip_hi_from_cues(extracted);
            if filtered.is_empty() {
                return Err(format!("{prefix_label}剔除听障(HI)标签后无剩余对白"));
            }
            filtered
        } else {
            extracted
        };

        if let Err(err) = save_cached_cues(&cache_path, &extracted) {
            tracing::warn!(path = %cache_path.display(), error = %err, "failed to write subtitle cue cache");
        } else if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(
                    jid,
                    pct_base + pct_span * 0.16,
                    &format!("{prefix_label}源字幕已就绪并缓存（{} 条对白）", extracted.len()),
                    &format!("{prefix_label}已缓存源字幕至：{}", cache_path.display()),
                )
                .await;
        }
        extracted
    };

    let target_lang = if settings.subtitles.llm_target_language.trim().is_empty() {
        "zh-Hans".to_string()
    } else {
        settings.subtitles.llm_target_language.trim().to_string()
    };
    let translation_ctx = TranslationMediaContext {
        title: media.title.clone(),
        year: media.year,
        overview: media.overview.clone(),
        source_lang: detected_source_lang,
        target_lang: target_lang.clone(),
    };
    let context_overlap = settings.subtitles.llm_context_lines.min(12);

    const BATCH_SIZE: usize = 15;
    let total_batches = cues.len().div_ceil(BATCH_SIZE).max(1);
    let active_endpoints = settings.subtitles.resolved_llm_endpoints();
    let pool_desc = if active_endpoints.len() > 1 {
        let strategy = if settings.subtitles.llm_routing_strategy == "round_robin" {
            "轮询分摊"
        } else {
            "主备切换"
        };
        let names = active_endpoints
            .iter()
            .map(|e| e.label.as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        format!("{} 个模型（{strategy}：{names}）", active_endpoints.len())
    } else {
        active_endpoints
            .first()
            .map(|e| e.label.clone())
            .unwrap_or_else(|| settings.subtitles.llm_model.clone())
    };
    if let Some(jid) = job_id {
        let _ = state
            .db
            .update_job_step(
                jid,
                pct_base + pct_span * 0.18,
                &format!(
                    "{prefix_label}共 {} 条有效对白，分 {} 批 LLM 翻译...",
                    cues.len(),
                    total_batches
                ),
                &format!(
                    "{prefix_label}准备翻译：共 {} 条对白，每批 {} 条（上下文窗口 ±{}），共 {} 批，模型 {pool_desc}",
                    cues.len(),
                    BATCH_SIZE,
                    context_overlap,
                    total_batches,
                ),
            )
            .await;
    }

    let translator = OpenAiSubtitleTranslator::new(state.http.clone(), settings.subtitles.clone())
        .with_db(state.db.clone())
        .with_cache_dir(state.config.cache_dir());
    let total_cues = cues.len();
    for batch_idx in 0..total_batches {
        if let Some(reason) = should_skip_media_live(&state.db, media.id).await {
            let _ = save_cached_cues(&cache_path, &cues);
            return Ok(TranslateOutcome::SkippedLive(reason));
        }
        let start = batch_idx * BATCH_SIZE;
        let end = (start + BATCH_SIZE).min(total_cues);

        let already_translated = cues[start..end]
            .iter()
            .all(|c| c.translated_text.as_deref().is_some_and(|t| !t.trim().is_empty()));
        if already_translated {
            if let Some(jid) = job_id {
                let pct = pct_base
                    + pct_span * (0.18 + 0.72 * ((batch_idx + 1) as f64 / total_batches as f64));
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        pct,
                        &format!("{prefix_label}跳过已缓存的第 {}/{total_batches} 批...", batch_idx + 1),
                        &format!("{prefix_label}第 {}/{total_batches} 批已从缓存断点恢复", batch_idx + 1),
                    )
                    .await;
            }
            continue;
        }

        // Snapshot read-only surrounding context (previous translated + upcoming source lines)
        let ctx_start = start.saturating_sub(context_overlap);
        let ctx_end = (end + context_overlap).min(total_cues);
        let mut surrounding: Vec<DialogueCue> = Vec::with_capacity(context_overlap * 2);
        surrounding.extend_from_slice(&cues[ctx_start..start]);
        surrounding.extend_from_slice(&cues[end..ctx_end]);

        if let Some(jid) = job_id {
            let pct = pct_base
                + pct_span * (0.18 + 0.72 * ((batch_idx + 1) as f64 / total_batches as f64));
            let _ = state
                .db
                .update_job_step(
                    jid,
                    pct,
                    &format!("{prefix_label}正在 LLM 翻译第 {}/{total_batches} 批...", batch_idx + 1),
                    &format!(
                        "{prefix_label}翻译第 {}/{total_batches} 批（{} 条对白，含 ±{} 上下文）",
                        batch_idx + 1,
                        end - start,
                        context_overlap
                    ),
                )
                .await;
        }

        if let Err(err) = translator
            .translate_batch_with_context(&translation_ctx, &mut cues[start..end], &surrounding)
            .await
        {
            let _ = save_cached_cues(&cache_path, &cues);
            let err_msg = format!("{prefix_label}{err}（已保存当前翻译断点，重试可秒级续翻）");
            send_llm_translation_notification(
                &state.http,
                &settings.subtitles,
                &media.title,
                false,
                &err_msg,
            )
            .await;
            return Err(err_msg);
        }

        let _ = save_cached_cues(&cache_path, &cues);
    }

    // Dedicated post-translation cultural & wordplay notes pass (80-cue windows, best-effort)
    let output_is_srt = settings.subtitles.llm_output_format.eq_ignore_ascii_case("srt");
    if settings.subtitles.llm_cultural_notes && !output_is_srt && is_chinese_target(&target_lang) {
        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(
                    jid,
                    pct_base + pct_span * 0.92,
                    &format!("{prefix_label}正在生成顶部双关与文化注释（独立审校 Pass）..."),
                    &format!("{prefix_label}主翻译完成，启动 80 句窗口文化注释审校 Pass"),
                )
                .await;
        }
        let notes_added = translator.generate_cultural_notes(&translation_ctx, &mut cues).await;
        if notes_added > 0 {
            let _ = save_cached_cues(&cache_path, &cues);
            if let Some(jid) = job_id {
                let _ = state
                    .db
                    .update_job_step(
                        jid,
                        pct_base + pct_span * 0.96,
                        &format!("{prefix_label}已生成 {notes_added} 条顶部文化注释"),
                        &format!("{prefix_label}文化注释 Pass 产出 {notes_added} 条高价值注释"),
                    )
                    .await;
            }
        }
    }

    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let ext = if output_is_srt { "srt" } else { "ass" };
    let parent_dir = video_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    let dest = parent_dir.join(llm_subtitle_filename_with_ext(stem, &target_lang, ext));

    let rendered = if output_is_srt {
        render_bilingual_srt(&cues, settings.subtitles.llm_bilingual_ass)
    } else {
        render_bilingual_ass_styled(
            &media.title,
            &cues,
            settings.subtitles.llm_bilingual_ass,
            &settings.subtitles.llm_ass_style,
        )
    };
    atomic_write_bytes(&dest, rendered.as_bytes())
        .map_err(|err| format!("{prefix_label}原子写入字幕失败：{err}"))?;

    // Optional local OpenCC Simplified -> Traditional Chinese derivation (zero extra LLM tokens)
    if settings.subtitles.llm_generate_traditional_opencc
        && target_lang.eq_ignore_ascii_case("zh-Hans")
    {
        let rendered_clone = rendered.clone();
        let trad_dest = parent_dir.join(llm_subtitle_filename_with_ext(stem, "zh-Hant", ext));
        let trad_res =
            tokio::task::spawn_blocking(move || convert_simp_to_trad_text(&rendered_clone)).await;
        match trad_res {
            Ok(Ok(trad_text)) => {
                if let Err(e) = atomic_write_bytes(&trad_dest, trad_text.as_bytes()) {
                    tracing::warn!(error = %e, "failed to write OpenCC Traditional Chinese subtitle");
                }
            }
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "OpenCC s2twp conversion skipped");
            }
            Err(e) => {
                tracing::warn!(error = %e, "OpenCC s2twp task panicked");
            }
        }
    }

    send_llm_translation_notification(
        &state.http,
        &settings.subtitles,
        &media.title,
        true,
        &format!("已写入 {}（{} 条对白）", dest.display(), cues.len()),
    )
    .await;

    Ok(TranslateOutcome::Translated(dest, cues.len()))
}

async fn translate_subtitle_with_job(
    state: AppState,
    input: TranslateSubtitleInput,
    reuse_job_id: Option<i64>,
) -> AppResult<TranslateSubtitleResponse> {
    let media = state
        .db
        .get_media(input.media_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{} not found", input.media_id)))?;
    let settings = state.db.get_app_settings(&state.config).await?;

    if !settings.subtitles.has_llm_configured() {
        return Err(AppError::BadRequest(
            "请先在「设置 → 字幕 & LLM」中填写 LLM Base URL 和模型名称".into(),
        ));
    }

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

    // Whole TV Series sequential translation mode (when no specific relative_path is provided)
    if media.media_type == "tv" && local_path.is_dir() && input.relative_path.is_none() {
        let dir_for_scan = local_path.clone();
        let all_eps = tokio::task::spawn_blocking(move || scan_series_episodes(&dir_for_scan))
            .await
            .unwrap_or_default();
        if all_eps.is_empty() {
            return Err(AppError::BadRequest(format!(
                "目录中未找到视频文件：{}",
                local_path.display()
            )));
        }
        let missing_eps: Vec<EpisodeVideoEntry> = all_eps
            .iter()
            .filter(|e| !e.has_chinese_sub)
            .cloned()
            .collect();
        if missing_eps.is_empty() {
            return Err(AppError::BadRequest(
                "该剧集所有分集均已有中文字幕，如需重翻某集请在「文件」列表中点击单集「LLM 翻译」"
                    .into(),
            ));
        }

        let total_missing = missing_eps.len();
        let job_title = format!("LLM 双语翻译：{}", media.title);
        if let Ok(jobs) = state.db.list_jobs(30).await {
            if let Some(existing) = jobs
                .into_iter()
                .find(|j| j.status == "running" && j.title == job_title && Some(j.id) != reuse_job_id)
            {
                return Ok(TranslateSubtitleResponse {
                    job_id: Some(existing.id),
                    saved_path: local_path.to_string_lossy().into_owned(),
                    cue_count: 0,
                    message: format!(
                        "《{}》已在后台逐集翻译中（任务 #{}），可前往「任务中心」查看进度。",
                        media.title, existing.id
                    ),
                });
            }
        }

        let job_id = acquire_or_reset_job(&state.db, reuse_job_id, "llm", &job_title).await;
        let state_bg = state.clone();
        let media_bg = media.clone();
        let local_path_bg = local_path.clone();
        let child_pid = Arc::new(AtomicU32::new(0));
        let child_pid_bg = child_pid.clone();

        let handle = tokio::spawn(async move {
            let mut completed_eps = 0usize;
            let mut skipped_eps = 0usize;
            let mut last_skip_err: Option<String> = None;
            let mut total_cues = 0usize;
            for (ep_idx, ep) in missing_eps.into_iter().enumerate() {
                if let Some(reason) = should_skip_media_live(&state_bg.db, media_bg.id).await {
                    if let Some(jid) = job_id {
                        let _ = state_bg
                            .db
                            .finish_job(
                                jid,
                                "completed",
                                Some(&format!(
                                    "已停止（{reason}）：已完成 {completed_eps}/{total_missing} 集，剩余分集已实时跳过"
                                )),
                                None,
                            )
                            .await;
                        state_bg.jobs.unregister(jid);
                    }
                    return;
                }
                if let Err(cooldown_msg) = llm_guard::check_available(&settings.subtitles) {
                    let msg = format!(
                        "已完成 {completed_eps}/{total_missing} 集，{cooldown_msg}；冷却结束后点击「重试」可从 S{:02}E{:02} 自动续翻",
                        ep.season, ep.episode
                    );
                    if let Some(jid) = job_id {
                        let _ = state_bg
                            .db
                            .finish_job(jid, "failed", None, Some(&msg))
                            .await;
                        state_bg.jobs.unregister(jid);
                    }
                    return;
                }

                let pct_base = (ep_idx as f64) / (total_missing.max(1) as f64);
                let pct_span = 1.0 / (total_missing.max(1) as f64);
                let prefix = format!(
                    "[S{:02}E{:02} {}/{total_missing}] ",
                    ep.season,
                    ep.episode,
                    ep_idx + 1
                );

                match translate_single_video_to_ass(
                    &state_bg,
                    &settings,
                    &media_bg,
                    &ep.path,
                    Some(ep.season),
                    Some(ep.episode),
                    &prefix,
                    pct_base,
                    pct_span,
                    job_id,
                    &child_pid_bg,
                )
                .await
                {
                    Ok(TranslateOutcome::Translated(dest, cue_count)) => {
                        completed_eps += 1;
                        total_cues += cue_count;
                        recompute_series_subtitle_status(
                            &state_bg.db,
                            media_bg.id,
                            &local_path_bg,
                            Some(&format!("LLM 已翻 {completed_eps}/{total_missing} 集")),
                        )
                        .await;
                        if let Some(jid) = job_id {
                            let _ = state_bg
                                .db
                                .update_job_step(
                                    jid,
                                    pct_base + pct_span,
                                    &format!(
                                        "{prefix}完成（{cue_count} 条对白）"
                                    ),
                                    &format!(
                                        "{prefix}✓ 已写入 {}（{cue_count} 条对白）",
                                        dest.display()
                                    ),
                                )
                                .await;
                        }
                    }
                    Ok(TranslateOutcome::SkippedLive(reason)) => {
                        if let Some(jid) = job_id {
                            let _ = state_bg
                                .db
                                .finish_job(
                                    jid,
                                    "completed",
                                    Some(&format!(
                                        "已停止（{reason}）：已完成 {completed_eps}/{total_missing} 集，剩余分集已实时跳过"
                                    )),
                                    None,
                                )
                                .await;
                            state_bg.jobs.unregister(jid);
                        }
                        return;
                    }
                    Err(err_msg) => {
                        if err_msg.contains("无法获取源字幕") {
                            skipped_eps += 1;
                            last_skip_err = Some(err_msg.clone());
                            if let Some(jid) = job_id {
                                let _ = state_bg
                                    .db
                                    .update_job_step(
                                        jid,
                                        pct_base + pct_span,
                                        &format!("{prefix}无可用源字幕，已跳过并继续下一集..."),
                                        &format!("{prefix}⚠ 跳过无源分集：{err_msg}"),
                                    )
                                    .await;
                            }
                            continue;
                        }
                        let msg = if completed_eps > 0 {
                            format!("已完成 {completed_eps}/{total_missing} 集；{err_msg}")
                        } else {
                            err_msg
                        };
                        if let Some(jid) = job_id {
                            let _ = state_bg
                                .db
                                .finish_job(jid, "failed", None, Some(&msg))
                                .await;
                            state_bg.jobs.unregister(jid);
                        }
                        return;
                    }
                }
            }

            if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
                let jf = JellyfinClient::new(state_bg.http.clone(), settings.jellyfin);
                let _ = jf
                    .refresh_item_or_library(media_bg.jellyfin_item_id.as_deref())
                    .await;
            }
            if let Some(jid) = job_id {
                if completed_eps == 0 && skipped_eps > 0 {
                    let err_summary = last_skip_err.unwrap_or_else(|| {
                        format!("全部 {skipped_eps} 集均未获取到可用源字幕")
                    });
                    let _ = state_bg
                        .db
                        .finish_job(jid, "failed", None, Some(&err_summary))
                        .await;
                } else {
                    let summary = if skipped_eps > 0 {
                        format!(
                            "整季 LLM 翻译完成：成功 {completed_eps} 集 / {total_cues} 条对白，跳过无源 {skipped_eps} 集"
                        )
                    } else {
                        format!("整季 LLM 翻译完成：共 {completed_eps} 集 / {total_cues} 条对白")
                    };
                    let _ = state_bg
                        .db
                        .finish_job(jid, "completed", Some(&summary), None)
                        .await;
                }
                state_bg.jobs.unregister(jid);
            }
        });

        if let Some(jid) = job_id {
            state.jobs.register(jid, handle.abort_handle(), child_pid);
        }

        return Ok(TranslateSubtitleResponse {
            job_id,
            saved_path: local_path.to_string_lossy().into_owned(),
            cue_count: 0,
            message: format!(
                "已启动后台整季 LLM 双语翻译（待翻 {total_missing} 集，按集自动断点缓存），可到「任务中心」查看进度。"
            ),
        });
    }

    // Single video mode (Movie OR specific TV episode via relative_path)
    let video_path = if let Some(ref rel) = input.relative_path {
        resolve_safe_relative_video(&local_path, rel)?
    } else if local_path.is_file() {
        local_path.clone()
    } else {
        find_video_in_dir(&local_path, None).ok_or_else(|| {
            AppError::BadRequest(format!("目录中未找到视频文件：{}", local_path.display()))
        })?
    };

    let (ep_season, ep_number) = if media.media_type == "tv" {
        let rel_for_parse = input
            .relative_path
            .as_deref()
            .or_else(|| video_path.file_name().and_then(|n| n.to_str()))
            .unwrap_or("");
        let (s, e) = parse_episode_key_from_filename(rel_for_parse);
        (s.or_else(|| infer_season_from_path(&video_path).map(|v| v as i32)), e)
    } else {
        (None, None)
    };

    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("movie");
    let dest = video_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join(llm_subtitle_filename(stem, "zh-Hans"));
    let saved_str = dest.to_string_lossy().into_owned();

    let job_title = match (ep_season, ep_number) {
        (Some(s), Some(e)) => format!("LLM 双语翻译：{} S{:02}E{:02}", media.title, s, e),
        (_, Some(e)) => format!("LLM 双语翻译：{} E{:02}", media.title, e),
        _ => format!("LLM 双语翻译：{}", media.title),
    };
    if let Ok(jobs) = state.db.list_jobs(30).await {
        if let Some(existing) = jobs
            .into_iter()
            .find(|j| j.status == "running" && j.title == job_title && Some(j.id) != reuse_job_id)
        {
            return Ok(TranslateSubtitleResponse {
                job_id: Some(existing.id),
                saved_path: saved_str,
                cue_count: 0,
                message: format!(
                    "《{}》已在后台翻译中（任务 #{}），无需重复点击，可前往「任务中心」查看实时进度。",
                    media.title, existing.id
                ),
            });
        }
    }

    let job_id = acquire_or_reset_job(&state.db, reuse_job_id, "llm", &job_title).await;

    let state_bg = state.clone();
    let media_for_bg = media.clone();
    let local_path_bg = local_path.clone();
    let media_id = media.id;
    let saved_str_bg = saved_str.clone();
    let child_pid = Arc::new(AtomicU32::new(0));
    let child_pid_bg = child_pid.clone();
    let handle = tokio::spawn(async move {
        match translate_single_video_to_ass(
            &state_bg,
            &settings,
            &media_for_bg,
            &video_path,
            ep_season,
            ep_number,
            "",
            0.0,
            1.0,
            job_id,
            &child_pid_bg,
        )
        .await
        {
            Ok(TranslateOutcome::Translated(_, cue_count)) => {
                if media_for_bg.media_type == "tv" && local_path_bg.is_dir() {
                    recompute_series_subtitle_status(
                        &state_bg.db,
                        media_id,
                        &local_path_bg,
                        Some("LLM 双语 ASS"),
                    )
                    .await;
                } else {
                    let _ = sqlx::query(
                        "UPDATE media_items SET subtitle_status = 'llm', subtitle_summary = 'LLM 双语 ASS 已生成', updated_at = datetime('now') WHERE id = ?",
                    )
                    .bind(media_id)
                    .execute(state_bg.db.pool())
                    .await;
                }

                if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
                    let jf = JellyfinClient::new(state_bg.http.clone(), settings.jellyfin);
                    let _ = jf
                        .refresh_item_or_library(media_for_bg.jellyfin_item_id.as_deref())
                        .await;
                }

                if let Some(jid) = job_id {
                    let _ = state_bg
                        .db
                        .finish_job(
                            jid,
                            "completed",
                            Some(&format!("翻译 {cue_count} 条对白 → {saved_str_bg}")),
                            None,
                        )
                        .await;
                    state_bg.jobs.unregister(jid);
                }
            }
            Ok(TranslateOutcome::SkippedLive(reason)) => {
                if let Some(jid) = job_id {
                    let _ = state_bg
                        .db
                        .finish_job(jid, "completed", Some(reason), None)
                        .await;
                    state_bg.jobs.unregister(jid);
                }
            }
            Err(err_msg) => {
                if let Some(jid) = job_id {
                    let _ = state_bg
                        .db
                        .finish_job(jid, "failed", None, Some(&err_msg))
                        .await;
                    state_bg.jobs.unregister(jid);
                }
            }
        }
    });

    if let Some(jid) = job_id {
        state.jobs.register(jid, handle.abort_handle(), child_pid);
    }

    Ok(TranslateSubtitleResponse {
        job_id,
        saved_path: saved_str,
        cue_count: 0,
        message: "已启动后台 LLM 双语翻译任务，可到「任务中心」查看实时批次进度。".to_string(),
    })
}

fn find_local_english_subtitle(video_path: &std::path::Path) -> Option<PathBuf> {
    let parent = video_path.parent()?;
    let stem = video_path.file_stem()?.to_str()?.to_lowercase();
    let entries = std::fs::read_dir(parent).ok()?;
    let mut best: Option<(i32, PathBuf)> = None;

    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "ass" | "ssa" | "srt" | "vtt") {
            continue;
        }
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_lowercase())
            .unwrap_or_default();
        if !name.starts_with(&stem) {
            continue;
        }
        let tail = &name[stem.len()..];
        let is_en = tail.contains(".en.")
            || tail.contains(".eng.")
            || tail.contains(".english.")
            || tail.contains(".en-us.");
        if !is_en {
            continue;
        }
        let score = if ext == "ass" { 20 } else { 10 };
        if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
            best = Some((score, p));
        }
    }
    best.map(|(_, p)| p)
}

async fn fetch_online_english_cues(
    state: &AppState,
    settings: &AppSettings,
    media: &MediaItem,
    video_path: &std::path::Path,
    season: Option<i32>,
    episode: Option<i32>,
    job_id: Option<i64>,
) -> AppResult<Vec<DialogueCue>> {
    let raw_search_title = media
        .original_title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| media.title.clone());

    let multi_titles =
        resolve_multilingual_titles(state, settings, &media.media_type, media.tmdb_id).await;
    let imdb_id = multi_titles
        .as_ref()
        .and_then(|m| m.imdb_id.clone())
        .or(resolve_imdb_id(state, settings, &media.media_type, media.tmdb_id).await);
    // Explicitly promote TMDB English title to primary for English subtitle search,
    // and include any sub-series/arc title from filename or release folder
    // (e.g. `Kamen Rider Zeztz`, `Durarara!!×2 Ten`).
    let (search_title, mut alt_titles) = build_multilingual_query_titles(
        &raw_search_title,
        &[media.title.as_str()],
        multi_titles.as_ref(),
        "en",
    );
    append_season_arc_titles(&search_title, &mut alt_titles, multi_titles.as_ref(), season);
    for sub_title in extract_sub_series_title_from_path(video_path) {
        if !sub_title.eq_ignore_ascii_case(&search_title)
            && !alt_titles.iter().any(|t| t.eq_ignore_ascii_case(&sub_title))
        {
            alt_titles.push(sub_title);
        }
    }

    let query = SubtitleSearchQuery {
        tmdb_id: (media.tmdb_id > 0).then_some(media.tmdb_id),
        imdb_id,
        media_type: Some(media.media_type.clone()),
        title: search_title.clone(),
        alt_titles,
        season,
        episode,
        languages: vec!["en".to_string()],
    };

    let opensub = OpenSubtitlesProvider::new(
        state.http.clone(),
        settings.subtitles.opensubtitles_api_key.clone(),
    );
    let opensub_pub = OpenSubtitlesPublicProvider::new(state.http.clone());
    let subdl = SubDlProvider::new(state.http.clone(), settings.subtitles.subdl_api_key.clone());
    let tsukihime = TsukiHimeProvider::new(state.http.clone());
    let xunlei = XunleiProvider::new(state.http.clone());
    let tosho = AnimeToshoProvider::new(state.http.clone());
    let kitsunekko = KitsunekkoProvider::new(state.http.clone());
    let subcat =
        SubtitleCatProvider::new(state.http.clone(), settings.subtitles.subtitlecat_enabled);

    let (r1, r1b, r2, r3, r3b, r4, r5, r6) = tokio::join!(
        opensub.search(&query),
        opensub_pub.search(&query),
        subdl.search(&query),
        tsukihime.search(&query),
        xunlei.search(&query),
        tosho.search(&query),
        async {
            if media.is_anime {
                kitsunekko.search(&query).await
            } else {
                Ok(vec![])
            }
        },
        subcat.search(&query)
    );

    let mut candidates = Vec::new();
    for r in [r1, r1b, r2, r3, r3b, r4, r5, r6].into_iter().flatten() {
        candidates.extend(r);
    }
    candidates.sort_by(|a, b| b.score.cmp(&a.score));

    // Filter out English candidates previously rejected for this exact video file
    let video_fp = compute_video_fingerprint(video_path);
    let mut rejected_keys: HashSet<String> = HashSet::new();
    let mut rejected_hashes: HashSet<String> = HashSet::new();
    if let Some(ref fp) = video_fp {
        if let Ok(rejs) = state
            .db
            .list_subtitle_rejections_for_video(fp, SUBTITLE_VERIFIER_VERSION)
            .await
        {
            for r in rejs {
                rejected_keys.insert(r.candidate_key);
                if let Some(h) = r.content_sha256 {
                    rejected_hashes.insert(h);
                }
            }
        }
    }
    if !rejected_keys.is_empty() {
        candidates.retain(|c| {
            !rejected_keys.contains(&canonical_subtitle_rejection_key(
                &c.provider,
                &c.id,
                &c.download_url,
            ))
        });
    }

    if candidates.is_empty() {
        return Err(AppError::NotFound(format!(
            "未在线搜到《{search_title}》的可用英文字幕（或候选均已验轴淘汰）"
        )));
    }

    if let Some(jid) = job_id {
        let _ = state
            .db
            .update_job_step(
                jid,
                0.12,
                &format!("搜到 {} 条英文字幕，正在拉取并校验时间轴...", candidates.len()),
                &format!(
                    "找到 {} 条在线英文字幕候选（最高：{} / {}）",
                    candidates.len(),
                    candidates[0].provider,
                    candidates[0].filename
                ),
            )
            .await;
    }

    let timing_ref = if settings.subtitles.timing_validation_enabled {
        extract_or_load_reference(video_path, &state.config.timing_cache_dir())
            .await
            .ok()
    } else {
        None
    };

    let mut last_err = String::new();
    for cand in candidates.into_iter().take(8) {
        let dl_bytes = match cand.provider.as_str() {
            "opensubtitles" => opensub.download(&cand).await,
            "opensubtitles_v3" => opensub_pub.download(&cand).await,
            "subdl" => subdl.download(&cand).await,
            "tsukihime" => tsukihime.download(&cand).await,
            "xunlei" => xunlei.download(&cand).await,
            "animetosho" => tosho.download(&cand).await,
            "kitsunekko" => kitsunekko.download(&cand).await,
            "subtitlecat" => subcat.download(&cand).await,
            _ => continue,
        };
        let raw_bytes = match dl_bytes {
            Ok(b) => b,
            Err(e) => {
                last_err = e.to_string();
                continue;
            }
        };
        let fname = cand.filename.clone();
        let picked_list = tokio::task::spawn_blocking(move || {
            let all = extract_all_subtitles(&raw_bytes, &fname, false)?;
            if let Some(target_e) = episode {
                let mut exact: Vec<ExtractedSubtitleFile> = all
                    .iter()
                    .filter(|f| {
                        let (fs, fe) = parse_episode_key_from_filename(&f.filename);
                        fe == Some(target_e) && (fs.is_none() || season.is_none() || fs == season)
                    })
                    .cloned()
                    .collect();
                if exact.is_empty() && all.len() > 1 {
                    // Fallback: match episode number across season renumbering (e.g. TVDB S03 vs TMDB S01)
                    exact = all
                        .iter()
                        .filter(|f| parse_episode_key_from_filename(&f.filename).1 == Some(target_e))
                        .cloned()
                        .collect();
                }
                if !exact.is_empty() {
                    // Prefer full dialogue tracks over Signs/Songs/Forced and larger files first
                    exact.sort_by(|a, b| {
                        let is_sign = |s: &str| {
                            let l = s.to_ascii_lowercase();
                            l.contains("sign") || l.contains("song") || l.contains("forced")
                        };
                        is_sign(&a.filename)
                            .cmp(&is_sign(&b.filename))
                            .then_with(|| b.bytes.len().cmp(&a.bytes.len()))
                    });
                    exact.truncate(3);
                    return Ok(exact);
                }
                if all.len() > 1 {
                    // NEVER silently grab Episode 01 from a multi-episode pack that lacks target_e!
                    return Err(AppError::NotFound(format!(
                        "archive has {} subtitles but none match episode {:02}",
                        all.len(),
                        target_e
                    )));
                }
            }
            let single: Vec<ExtractedSubtitleFile> = all.into_iter().take(1).collect();
            if single.is_empty() {
                Err(AppError::NotFound("no subtitle in archive".into()))
            } else {
                Ok(single)
            }
        })
        .await;
        let cand_files = match picked_list {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                last_err = e.to_string();
                continue;
            }
            Err(e) => {
                last_err = e.to_string();
                continue;
            }
        };

        let mut all_files_rejected_timing = !cand_files.is_empty();
        let mut last_cand_hash: Option<String> = None;
        let mut last_cand_verdict_summary: Option<String> = None;
        let mut last_cand_inconclusive = false;
        let mut accepted_sub: Option<(String, Vec<u8>)> = None;

        for picked_file in cand_files {
            let ext = picked_file.ext;
            let mut sub_bytes = picked_file.bytes;
            let content_hash = subtitle_content_hash(&sub_bytes);
            if rejected_hashes.contains(&content_hash) {
                last_err = format!("英文字幕内容与历史淘汰字幕一致，已跳过（{}）", cand.filename);
                continue;
            }

            if let Some(ref reference) = timing_ref {
                let sub_text = decode_subtitle_bytes(&sub_bytes);
                let (verdict, aligned) = validate_and_align_subtitle(
                    reference,
                    &sub_text,
                    settings.subtitles.timing_auto_shift,
                    Some(video_path),
                )
                .await;
                if !verdict.accepted {
                    last_cand_hash = Some(content_hash);
                    last_cand_verdict_summary = Some(verdict.summary.clone());
                    last_cand_inconclusive = verdict.inconclusive;
                    last_err = format!("英文字幕验轴未通过（{}）：{}", cand.filename, verdict.summary);
                    continue;
                }
                if let Some(fixed) = aligned {
                    sub_bytes = fixed.into_bytes();
                }
            }

            let cues = parse_subtitle_bytes_to_cues(&sub_bytes);
            if cues.len() < 10 {
                all_files_rejected_timing = false;
                last_err = format!("英文字幕有效对白过少（仅 {} 条）", cues.len());
                continue;
            }
            accepted_sub = Some((ext, sub_bytes));
            break;
        }

        let Some((ext, sub_bytes)) = accepted_sub else {
            if all_files_rejected_timing && !last_cand_inconclusive {
                if let (Some(ref fp), Some(summary)) = (&video_fp, last_cand_verdict_summary) {
                    let ckey = canonical_subtitle_rejection_key(
                        &cand.provider,
                        &cand.id,
                        &cand.download_url,
                    );
                    let _ = state
                        .db
                        .record_subtitle_rejection(
                            media.id,
                            fp,
                            &ckey,
                            last_cand_hash.as_deref(),
                            &cand.provider,
                            &cand.filename,
                            &summary,
                            "auto_timing",
                            SUBTITLE_VERIFIER_VERSION,
                        )
                        .await;
                }
            }
            continue;
        };

        let cues = parse_subtitle_bytes_to_cues(&sub_bytes);

        // Save the aligned English subtitle beside the video as a reusable source
        let stem = video_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("video");
        let en_dest = video_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join(format!("{stem}.en.{ext}"));
        let _ = std::fs::write(&en_dest, &sub_bytes);

        if let Some(jid) = job_id {
            let _ = state
                .db
                .update_job_step(
                    jid,
                    0.15,
                    &format!("已获取英文字幕（{} 条），开始 LLM 双语翻译...", cues.len()),
                    &format!(
                        "采用 {} 英文字幕：{}（已保存至 {}，共 {} 条对白）",
                        cand.provider,
                        cand.filename,
                        en_dest.display(),
                        cues.len()
                    ),
                )
                .await;
        }
        return Ok(cues);
    }

    Err(AppError::Upstream(if last_err.is_empty() {
        "所有在线英文字幕候选均拉取失败".into()
    } else {
        last_err
    }))
}

#[derive(Debug, Clone)]
struct EpisodeVideoEntry {
    path: PathBuf,
    relative_path: String,
    season: i32,
    episode: i32,
    has_chinese_sub: bool,
    has_llm_sub: bool,
}

fn subtitle_file_has_chinese_content(path: &std::path::Path) -> bool {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut buf = Vec::with_capacity(24 * 1024);
    if file.take(24 * 1024).read_to_end(&mut buf).is_err() || buf.is_empty() {
        return false;
    }
    let text = decode_subtitle_bytes(&buf);
    text.chars()
        .filter(|&c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
        .take(10)
        .count()
        >= 10
}

fn video_sidecar_chinese_status(video_path: &std::path::Path) -> (bool, bool) {
    let Some(parent) = video_path.parent() else {
        return (false, false);
    };
    let Some(stem) = video_path.file_stem().and_then(|s| s.to_str()) else {
        return (false, false);
    };
    let stem_lower = stem.to_lowercase();
    let Ok(entries) = std::fs::read_dir(parent) else {
        return (false, false);
    };
    let mut has_zh = false;
    let mut has_llm = false;
    let mut untagged_candidates: Vec<PathBuf> = Vec::new();

    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "ass" | "ssa" | "srt" | "vtt") {
            continue;
        }
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_lowercase())
            .unwrap_or_default();
        if !name.starts_with(&stem_lower) {
            continue;
        }
        let tail = &name[stem_lower.len()..];
        if !tail.starts_with('.') {
            continue;
        }
        if tail.contains(".llm.") {
            has_zh = true;
            has_llm = true;
        } else if tail.contains(".zh")
            || tail.contains(".chi")
            || tail.contains(".chs")
            || tail.contains(".cht")
            || tail.contains(".sc.")
            || tail.contains(".tc.")
            || tail.contains(".cn.")
            || tail.contains("简")
            || tail.contains("繁")
            || tail.contains("中")
        {
            has_zh = true;
        } else {
            let explicitly_non_zh = tail.contains(".en.")
                || tail.contains(".eng.")
                || tail.contains(".english.")
                || tail.contains(".jpn.")
                || tail.contains(".ja.")
                || tail.contains(".ita.")
                || tail.contains(".fre.")
                || tail.contains(".spa.")
                || tail.contains(".rus.")
                || tail.contains(".kor.");
            if !explicitly_non_zh && untagged_candidates.len() < 4 {
                untagged_candidates.push(p);
            }
        }
    }
    if !has_zh {
        for p in untagged_candidates {
            if subtitle_file_has_chinese_content(&p) {
                has_zh = true;
                break;
            }
        }
    }
    (has_zh, has_llm)
}

/// Detects Chinese fansub `.mp4` releases with burned-in (hardcoded) Chinese subtitles
/// (e.g. `[SweetSub][FLCL Alternative][01][720P][CHS].mp4`, `[HYSUB]...[BIG5_MP4].mp4`),
/// which have zero soft subtitle streams in `ffprobe` yet already contain Chinese subtitles
/// baked into the video frames. Only matches `.mp4` so `.mkv` files still rely on `ffprobe`.
fn has_hardcoded_chinese_fansub_mp4(video_path: &std::path::Path) -> bool {
    let ext = video_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    if ext != "mp4" {
        return false;
    }
    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(
            r"(?i)(?:[\[\(【\s._-])(?:chs|cht|sc|tc|gb|big5|big5_mp4|gb_mp4|chs_jp|cht_jp|chs_jpn|cht_jpn|(?:简日|繁日|简繁|简体|繁体|简中|繁中)(?:双语|内嵌|字幕)?|中字|中文字幕|双语|内嵌|硬字|硬字幕)(?:[\]\)】\s._-]|$)",
        )
        .unwrap()
    });
    re.is_match(stem)
}

/// Cached `ffprobe` check for embedded Chinese subtitle streams (SRT/ASS/PGS/VobSub) plus
/// hardcoded Chinese fansub MP4 recognition so series with embedded or burned-in Chinese
/// subtitles (e.g. FLCL `[CHS].mp4`, The Fire Hunter `[CHS].mp4`, AOKANA, Monogatari) are
/// accurately recognized as covered instead of being falsely flagged as missing subtitles.
fn video_has_embedded_chinese_sub(video_path: &std::path::Path) -> bool {
    if has_hardcoded_chinese_fansub_mp4(video_path) {
        return true;
    }
    static EMB_CACHE: std::sync::OnceLock<Mutex<HashMap<(String, u64, u64), bool>>> =
        std::sync::OnceLock::new();

    let ext = video_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "mkv" | "mp4" | "m4v" | "ts" | "m2ts") {
        return false;
    }

    let meta_key = std::fs::metadata(video_path).ok().map(|m| {
        let secs = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        (video_path.to_string_lossy().into_owned(), m.len(), secs)
    });

    let cache = EMB_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(ref key) = meta_key {
        if let Ok(guard) = cache.lock() {
            if let Some(&hit) = guard.get(key) {
                return hit;
            }
        }
    }

    let has_zh = std::process::Command::new(crate::config::ffprobe_bin())
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            "-select_streams",
            "s",
        ])
        .arg(video_path)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
        .map(|v| {
            // 1. Check embedded Chinese subtitle streams (ASS/SRT/PGS/VobSub)
            let has_zh_stream = v
                .get("streams")
                .and_then(|s| s.as_array())
                .map(|streams| {
                    streams.iter().any(|st| {
                        let tags = st.get("tags");
                        let lang = tags
                            .and_then(|t| t.get("language"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_lowercase();
                        let title = tags
                            .and_then(|t| t.get("title"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_lowercase();
                        matches!(lang.as_str(), "chi" | "zho" | "zh" | "chs" | "cht" | "cmn")
                            || lang.starts_with("zh-")
                            || lang.starts_with("zh_")
                            || title.contains("chinese")
                            || title.contains("chs")
                            || title.contains("cht")
                            || title.contains("简")
                            || title.contains("繁")
                            || title.contains("中文")
                            || title.contains("国语")
                            || title.contains("國語")
                    })
                })
                .unwrap_or(false);
            if has_zh_stream {
                return true;
            }
            // 2. For MP4 files, check container format.tags for Chinese hardcoded-sub release watermarks
            // (e.g. `[哔嘀影视-bdys.me]`, `YYeTs`, `zimuzu`, `dytt`, `ddrk`)
            if ext == "mp4" {
                if let Some(tags) = v
                    .get("format")
                    .and_then(|f| f.get("tags"))
                    .and_then(|t| t.as_object())
                {
                    let combined = tags
                        .values()
                        .filter_map(|val| val.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                        .to_lowercase();
                    if [
                        "bdys.me",
                        "哔嘀影视",
                        "人人影视",
                        "yyets",
                        "zimuzu",
                        "电影天堂",
                        "dytt",
                        "低端影视",
                        "ddrk",
                        "字幕组",
                        "中英双字",
                        "中文字幕",
                        "硬字幕",
                    ]
                    .iter()
                    .any(|marker| combined.contains(marker))
                    {
                        return true;
                    }
                }
            }
            false
        })
        .unwrap_or(false);

    if let Some(key) = meta_key {
        if let Ok(mut guard) = cache.lock() {
            guard.insert(key, has_zh);
        }
    }
    has_zh
}

fn scan_series_episodes(series_dir: &std::path::Path) -> Vec<EpisodeVideoEntry> {
    let videos = collect_all_videos(series_dir);
    let mut out = Vec::new();
    for path in videos {
        let relative_path = path
            .strip_prefix(series_dir)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let (parsed_s, parsed_e) = parse_episode_key_from_filename(&relative_path);
        let Some(episode) = parsed_e else {
            continue;
        };
        let season = parsed_s
            .or_else(|| infer_season_from_path(&path).map(|v| v as i32))
            .unwrap_or(1);
        let (mut has_chinese_sub, has_llm_sub) = video_sidecar_chinese_status(&path);
        if !has_chinese_sub && video_has_embedded_chinese_sub(&path) {
            has_chinese_sub = true;
        }
        out.push(EpisodeVideoEntry {
            path,
            relative_path,
            season,
            episode,
            has_chinese_sub,
            has_llm_sub,
        });
    }
    out.sort_by(|a, b| {
        a.season
            .cmp(&b.season)
            .then_with(|| a.episode.cmp(&b.episode))
            .then_with(|| a.relative_path.cmp(&b.relative_path))
    });
    out
}

fn match_extracted_to_episodes(
    extracted: &[ExtractedSubtitleFile],
    episodes: &[EpisodeVideoEntry],
) -> Vec<(EpisodeVideoEntry, Vec<ExtractedSubtitleFile>)> {
    let unique_seasons: HashSet<i32> = episodes.iter().map(|e| e.season).collect();
    let single_season = unique_seasons.len() == 1;

    let mut matched = Vec::new();
    for ep in episodes {
        let mut cands: Vec<ExtractedSubtitleFile> = Vec::new();
        for file in extracted {
            let (fs, fe) = parse_episode_key_from_filename(&file.filename);
            let Some(file_ep) = fe else {
                continue;
            };
            if file_ep != ep.episode {
                continue;
            }
            let season_ok = match fs {
                Some(s) => s == ep.season,
                None => single_season || ep.season == 1,
            };
            if !season_ok {
                continue;
            }
            cands.push(file.clone());
        }
        cands.sort_by(|a, b| b.score.cmp(&a.score));
        cands.truncate(3);
        if !cands.is_empty() {
            matched.push((ep.clone(), cands));
        }
    }
    matched
}

fn format_missing_episodes_summary(
    eps: &[EpisodeVideoEntry],
    note: Option<&str>,
) -> String {
    let total = eps.len();
    let covered = eps.iter().filter(|e| e.has_chinese_sub).count();
    let suffix = note.map(|n| format!(" · {n}")).unwrap_or_default();
    if covered >= total {
        return format!("已覆盖 {covered}/{total} 集{suffix}");
    }

    let mut missing: Vec<(i32, i32)> = eps
        .iter()
        .filter(|e| !e.has_chinese_sub)
        .map(|e| (e.season, e.episode))
        .collect();
    missing.sort();
    missing.dedup();

    let missing_count = total - covered;
    if missing.is_empty() {
        return format!("缺中字 {missing_count}/{total} 集（已覆盖 {covered} 集）{suffix}");
    }

    // Compress contiguous episode runs within the same season: S02E01..S02E05 -> "S02E01–E05"
    let mut ranges: Vec<(i32, i32, i32)> = Vec::new();
    for (s, e) in missing {
        if let Some(last) = ranges.last_mut() {
            if last.0 == s && e == last.2 + 1 {
                last.2 = e;
                continue;
            }
        }
        ranges.push((s, e, e));
    }

    let max_segments = 5usize;
    let shown: Vec<String> = ranges
        .iter()
        .take(max_segments)
        .map(|&(s, e_start, e_end)| {
            if e_start == e_end {
                format!("S{s:02}E{e_start:02}")
            } else {
                format!("S{s:02}E{e_start:02}–E{e_end:02}")
            }
        })
        .collect();

    let tail = if ranges.len() > max_segments { " 等" } else { "" };
    format!(
        "缺中字 {missing_count}/{total} 集：{}{tail}{suffix}",
        shown.join(", ")
    )
}

async fn refresh_missing_tv_episode_summaries(state: AppState) {
    let Ok(settings) = state.db.get_app_settings(&state.config).await else {
        return;
    };
    let Ok(items) = state.db.list_media().await else {
        return;
    };
    for m in items {
        if m.media_type != "tv" || m.subtitle_status != "missing" {
            continue;
        }
        let Some(raw_p) = m.library_path.as_deref().filter(|p| !p.trim().is_empty()) else {
            continue;
        };
        let local = PathBuf::from(map_jellyfin_path_to_local(
            raw_p,
            &settings.jellyfin.path_prefix,
            &settings.jellyfin.local_path_prefix,
        ));
        if local.is_dir() {
            recompute_series_subtitle_status(&state.db, m.id, &local, None).await;
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EpisodeSubtitleItem {
    pub season: i32,
    pub episode: i32,
    pub label: String,
    pub relative_path: String,
    pub filename: String,
    pub has_chinese_sub: bool,
    pub has_llm_sub: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MediaSubtitleEpisodesResponse {
    pub media_id: i64,
    pub total_episodes: usize,
    pub covered_episodes: usize,
    pub missing_episodes: Vec<EpisodeSubtitleItem>,
    pub all_episodes: Vec<EpisodeSubtitleItem>,
    pub recommended_zh_query: String,
    pub recommended_en_query: String,
    pub effective_search_titles: Vec<String>,
}

async fn get_media_subtitle_episodes(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<MediaSubtitleEpisodesResponse>> {
    let media = state
        .db
        .get_media(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{id} not found")))?;
    let settings = state.db.get_app_settings(&state.config).await?;

    let multi = if media.tmdb_id > 0 {
        resolve_multilingual_titles(&state, &settings, &media.media_type, media.tmdb_id).await
    } else {
        None
    };

    let mut extra_refs: Vec<&str> = vec![media.title.as_str()];
    if let Some(ref orig) = media.original_title {
        extra_refs.push(orig.as_str());
    }
    let (zh_primary, zh_alts) =
        build_multilingual_query_titles(&media.title, &extra_refs, multi.as_ref(), "zh");
    let (en_primary, _) = build_multilingual_query_titles(
        media.original_title.as_deref().unwrap_or(&media.title),
        &extra_refs,
        multi.as_ref(),
        "en",
    );
    let mut effective_search_titles = vec![zh_primary.clone()];
    for a in zh_alts.into_iter().take(5) {
        if !effective_search_titles.iter().any(|x| x.eq_ignore_ascii_case(&a)) {
            effective_search_titles.push(a);
        }
    }

    let mut all_episodes = Vec::new();
    let mut missing_episodes = Vec::new();
    if media.media_type == "tv" {
        if let Some(raw_p) = media.library_path.as_deref().filter(|p| !p.trim().is_empty()) {
            let local = PathBuf::from(map_jellyfin_path_to_local(
                raw_p,
                &settings.jellyfin.path_prefix,
                &settings.jellyfin.local_path_prefix,
            ));
            if local.is_dir() {
                let eps = tokio::task::spawn_blocking(move || scan_series_episodes(&local))
                    .await
                    .unwrap_or_default();
                for e in eps {
                    let fname = e
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&e.relative_path)
                        .to_string();
                    let item = EpisodeSubtitleItem {
                        season: e.season,
                        episode: e.episode,
                        label: format!("S{:02}E{:02}", e.season, e.episode),
                        relative_path: e.relative_path,
                        filename: fname,
                        has_chinese_sub: e.has_chinese_sub,
                        has_llm_sub: e.has_llm_sub,
                    };
                    if !item.has_chinese_sub {
                        missing_episodes.push(item.clone());
                    }
                    all_episodes.push(item);
                }
            }
        }
    }

    let total_episodes = all_episodes.len();
    let covered_episodes = total_episodes.saturating_sub(missing_episodes.len());

    Ok(Json(MediaSubtitleEpisodesResponse {
        media_id: id,
        total_episodes,
        covered_episodes,
        missing_episodes,
        all_episodes,
        recommended_zh_query: zh_primary,
        recommended_en_query: en_primary,
        effective_search_titles,
    }))
}

pub(crate) async fn recompute_series_subtitle_status(
    db: &Database,
    media_id: i64,
    series_dir: &std::path::Path,
    note: Option<&str>,
) {
    let dir = series_dir.to_path_buf();
    let eps = tokio::task::spawn_blocking(move || scan_series_episodes(&dir))
        .await
        .unwrap_or_default();
    if eps.is_empty() {
        return;
    }
    let total = eps.len();
    let covered = eps.iter().filter(|e| e.has_chinese_sub).count();
    let llm_count = eps.iter().filter(|e| e.has_llm_sub).count();
    let suffix = note.map(|n| format!(" · {n}")).unwrap_or_default();

    let (status, summary) = if covered >= total {
        let st = if llm_count == total { "llm" } else { "external" };
        (st, format!("已覆盖 {covered}/{total} 集{suffix}"))
    } else {
        ("missing", format_missing_episodes_summary(&eps, note))
    };

    let _ = sqlx::query(
        "UPDATE media_items SET subtitle_status = ?, subtitle_summary = ?, updated_at = datetime('now') WHERE id = ?",
    )
    .bind(status)
    .bind(&summary)
    .bind(media_id)
    .execute(db.pool())
    .await;
}

fn resolve_safe_relative_video(base_dir: &std::path::Path, rel: &str) -> AppResult<PathBuf> {
    let trimmed = rel.trim().replace('\\', "/");
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains("..") {
        return Err(AppError::BadRequest("无效的分集相对路径".into()));
    }
    let candidate = base_dir.join(&trimmed);
    if !candidate.exists() || !candidate.is_file() {
        return Err(AppError::NotFound(format!(
            "未找到指定分集视频：{}",
            candidate.display()
        )));
    }
    Ok(candidate)
}

fn find_video_in_dir(dir: &std::path::Path, episode: Option<i32>) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    let mut fallback: Option<PathBuf> = None;

    while let Some(cur) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if is_video_file(&p) {
                if let Some(ep) = episode {
                    let name = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_lowercase();
                    let ep2 = format!("{ep:02}");
                    if name.contains(&format!("e{ep2}")) || name.contains(&format!("[{ep2}]")) {
                        return Some(p);
                    }
                } else {
                    return Some(p);
                }
                if fallback.is_none() {
                    fallback = Some(p);
                }
            }
        }
    }
    fallback
}

#[derive(Debug, Deserialize, Default)]
pub struct AuditIdentityInput {
    pub ids: Option<Vec<i64>>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct FixIdentityInput {
    pub media_id: i64,
    /// `"rebind_tmdb"` | `"move_to_season"`
    pub action: String,
    pub target_tmdb_id: Option<i64>,
    pub target_season: Option<i32>,
    #[serde(default = "default_true_bool")]
    pub write_nfo: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FixIdentityResponse {
    pub ok: bool,
    pub media_id: i64,
    pub action: String,
    pub nfo_path: Option<String>,
    pub moved_files: usize,
    pub message: String,
}

fn strip_year_from_title_for_search(s: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"\s*[\(（](?:19|20)\d{2}[\)）]\s*").unwrap())
        .replace_all(s, " ")
        .trim()
        .to_string()
}

async fn audit_single_tv_identity(
    state: &AppState,
    settings: &AppSettings,
    media: &MediaItem,
) -> Option<IdentityAuditIssue> {
    let raw_path = media.library_path.as_deref()?.trim();
    if raw_path.is_empty() {
        return None;
    }
    let local_path = PathBuf::from(map_jellyfin_path_to_local(
        raw_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));
    if !local_path.is_dir() {
        return None;
    }

    let dir_scan = local_path.clone();
    let rel_paths: Vec<String> = tokio::task::spawn_blocking(move || {
        collect_all_videos(&dir_scan)
            .into_iter()
            .filter(|p| !is_ad_spam_video(p))
            .filter_map(|p| {
                let rel = p
                    .strip_prefix(&dir_scan)
                    .ok()?
                    .to_string_lossy()
                    .replace('\\', "/");
                Some(rel)
            })
            .collect()
    })
    .await
    .unwrap_or_default();

    if rel_paths.is_empty() {
        return None;
    }

    let local_ep_keys: Vec<(i32, i32)> = rel_paths
        .iter()
        .filter_map(|r| {
            let (s, e) = parse_episode_key_from_filename(r);
            Some((s.unwrap_or(1), e?))
        })
        .collect();
    let unique_ep_set: HashSet<(i32, i32)> = local_ep_keys.iter().copied().collect();
    let local_ep_count = if !unique_ep_set.is_empty() {
        unique_ep_set.len()
    } else {
        rel_paths.len()
    };
    let local_max_season = local_ep_keys.iter().map(|(s, _)| *s).max().unwrap_or(1);
    let evidence_files: Vec<String> = rel_paths.iter().take(5).cloned().collect();

    // 0. Check for multi-work franchise collection packs or legacy abnormal `Season_>=50` dirs
    let dir_pack = local_path.clone();
    if let Ok(Some(pack)) = tokio::task::spawn_blocking(move || {
        detect_franchise_collection_or_abnormal_seasons(&dir_pack)
    })
    .await
    {
        let mut parts = Vec::new();
        let mut pack_evidence = Vec::new();
        if !pack.sub_collection_dirs.is_empty() {
            parts.push(format!(
                "目录内混装了 {} 个独立作品子目录（疑似系列全集打包，建议按单部电影/剧集拆分）",
                pack.sub_collection_dirs.len()
            ));
            pack_evidence.extend(pack.sub_collection_dirs.iter().take(4).cloned());
        }
        if !pack.abnormal_season_dirs.is_empty() {
            parts.push(format!(
                "存在 {} 个畸形季号目录（{}，疑似旧工具将分辨率/年份误认作季号）",
                pack.abnormal_season_dirs.len(),
                pack.abnormal_season_dirs
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、")
            ));
            pack_evidence.extend(pack.abnormal_season_dirs.iter().take(3).cloned());
        }
        let suggested_action = if !pack.abnormal_season_dirs.is_empty() {
            "archive_abnormal_seasons"
        } else {
            "split_collection"
        };
        return Some(IdentityAuditIssue {
            media_id: media.id,
            current_title: media.title.clone(),
            current_original_title: media.original_title.clone(),
            current_year: media.year,
            current_tmdb_id: media.tmdb_id,
            library_path: raw_path.to_string(),
            issue_kind: "franchise_pack".to_string(),
            confidence: "high".to_string(),
            reason: parts.join("；"),
            evidence_files: pack_evidence,
            local_episode_count: local_ep_count,
            tmdb_episode_count: None,
            suggested_action: suggested_action.to_string(),
            suggested_tmdb_id: None,
            suggested_title: None,
            suggested_original_title: None,
            suggested_year: None,
            suggested_tmdb_episodes: None,
            suggested_season: None,
        });
    }

    let tmdb = TmdbClient::new(state.http.clone(), settings.tmdb.clone());
    let local_year = extract_dominant_filename_year(&rel_paths);
    let anime_hint = infer_library_anime_hint(raw_path, &rel_paths);
    let dom_title_opt = extract_dominant_filename_title(&rel_paths);

    // 1. Check dominant filename title vs scraped title (`wrong_title`)
    if let Some((ref dom_title, matched_cnt, total_cnt)) = dom_title_opt {
        if is_title_strongly_mismatched(dom_title, &media.title, media.original_title.as_deref()) {
            let mut sug_id = None;
            let mut sug_title = None;
            let mut sug_orig = None;
            let mut sug_year = None;
            let mut sug_eps = None;

            if let Ok(hits) = tmdb.search_tv(dom_title).await {
                // If TMDB's top 3 results include the CURRENT tmdb_id, the filename is an alias
                // of the same IP — don't trigger `wrong_title` (let Check 2b check anime vs live-action!).
                let current_in_top3 = hits.iter().take(3).any(|h| h.tmdb_id == media.tmdb_id);
                if !current_in_top3 {
                    let mut best_cand: Option<(i32, TmdbDetail)> = None;
                    for h in hits.into_iter().take(6) {
                        if h.tmdb_id == media.tmdb_id {
                            continue;
                        }
                        if let Ok(det) = tmdb.detail("tv", h.tmdb_id).await {
                            let eps = det.number_of_episodes.unwrap_or(0);
                            if local_ep_count >= 4 && eps > 0 && eps < (local_ep_count as i64 / 2) {
                                continue;
                            }
                            let rel_score = score_title_relevance(&det.summary.title, dom_title)
                                .max(
                                    det.summary
                                        .original_title
                                        .as_deref()
                                        .map(|o| score_title_relevance(o, dom_title))
                                        .unwrap_or(0),
                                );
                            let cand_year = det
                                .summary
                                .release_date
                                .as_deref()
                                .and_then(|d| d.get(0..4))
                                .and_then(|y| y.parse::<i32>().ok());
                            let total_s = score_identity_tmdb_candidate(
                                rel_score,
                                cand_year,
                                eps,
                                det.summary.is_anime,
                                local_year,
                                local_ep_count,
                                anime_hint,
                            );
                            if best_cand.as_ref().is_none_or(|(bs, _)| total_s > *bs) {
                                best_cand = Some((total_s, det));
                            }
                        }
                    }
                    if let Some((_, det)) = best_cand {
                        sug_id = Some(det.summary.tmdb_id);
                        sug_title = Some(det.summary.title.clone());
                        sug_orig = det.summary.original_title.clone();
                        sug_year = det
                            .summary
                            .release_date
                            .as_deref()
                            .and_then(|d| d.get(0..4))
                            .and_then(|y| y.parse::<i32>().ok());
                        sug_eps = det.number_of_episodes;
                    }
                }
            }

            if sug_id.is_some() {
                return Some(IdentityAuditIssue {
                    media_id: media.id,
                    current_title: media.title.clone(),
                    current_original_title: media.original_title.clone(),
                    current_year: media.year,
                    current_tmdb_id: media.tmdb_id,
                    library_path: raw_path.to_string(),
                    issue_kind: "wrong_title".to_string(),
                    confidence: "high".to_string(),
                    reason: format!(
                        "目录内 {matched_cnt}/{total_cnt} 个文件指向《{dom_title}》，与当前刮削片名《{}》严重不符",
                        media.title
                    ),
                    evidence_files,
                    local_episode_count: local_ep_count,
                    tmdb_episode_count: None,
                    suggested_action: "rebind_tmdb".to_string(),
                    suggested_tmdb_id: sug_id,
                    suggested_title: sug_title,
                    suggested_original_title: sug_orig,
                    suggested_year: sug_year,
                    suggested_tmdb_episodes: sug_eps,
                    suggested_season: None,
                });
            }
        }
    }

    if media.tmdb_id <= 0 {
        return None;
    }

    let detail = tmdb.detail("tv", media.tmdb_id).await.ok()?;
    let tmdb_eps = detail.number_of_episodes.unwrap_or(0);
    let tmdb_seasons = detail.number_of_seasons.unwrap_or(1);

    // 2. Check local episode / season count vs TMDB (`episode_count_mismatch`, e.g. Merlin 1998 vs 2008)
    let ep_overflow = tmdb_eps > 0 && (local_ep_count as i64) > (tmdb_eps * 3 / 2 + 3);
    let season_overflow = tmdb_seasons > 0
        && (local_max_season as i64) > (tmdb_seasons + 1)
        && local_ep_count >= 5
        && (local_ep_count as i64) > tmdb_eps;
    if ep_overflow || season_overflow {
        let query_name = strip_year_from_title_for_search(
            media
                .original_title
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&media.title),
        );
        let mut best_remake: Option<(i32, TmdbDetail)> = None;
        if let Ok(hits) = tmdb.search_tv(&query_name).await {
            for h in hits.into_iter().take(6) {
                if h.tmdb_id == media.tmdb_id {
                    continue;
                }
                if let Ok(cand) = tmdb.detail("tv", h.tmdb_id).await {
                    let c_eps = cand.number_of_episodes.unwrap_or(0);
                    let c_seasons = cand.number_of_seasons.unwrap_or(1);
                    if c_eps <= tmdb_eps || c_eps < (local_ep_count as i64 * 2 / 3) {
                        continue;
                    }
                    let rel = score_title_relevance(&cand.summary.title, &query_name).max(
                        cand.summary
                            .original_title
                            .as_deref()
                            .map(|o| score_title_relevance(o, &query_name))
                            .unwrap_or(0),
                    );
                    if rel < 60 {
                        continue;
                    }
                    let fit = if c_eps >= local_ep_count as i64 && c_seasons >= local_max_season as i64 {
                        30
                    } else {
                        10
                    };
                    let total_s = rel + fit;
                    if best_remake.as_ref().is_none_or(|(bs, _)| total_s > *bs) {
                        best_remake = Some((total_s, cand));
                    }
                }
            }
        }

        if let Some((_, cand)) = best_remake {
            let sug_year = cand
                .summary
                .release_date
                .as_deref()
                .and_then(|d| d.get(0..4))
                .and_then(|y| y.parse::<i32>().ok());
            return Some(IdentityAuditIssue {
                media_id: media.id,
                current_title: media.title.clone(),
                current_original_title: media.original_title.clone(),
                current_year: media.year,
                current_tmdb_id: media.tmdb_id,
                library_path: raw_path.to_string(),
                issue_kind: "episode_count_mismatch".to_string(),
                confidence: "high".to_string(),
                reason: format!(
                    "本地共有 {local_ep_count} 集（最高第 {local_max_season} 季），但当前 TMDB #{} 仅 {tmdb_eps} 集 / {tmdb_seasons} 季，疑似刮错同名旧版",
                    media.tmdb_id
                ),
                evidence_files,
                local_episode_count: local_ep_count,
                tmdb_episode_count: Some(tmdb_eps),
                suggested_action: "rebind_tmdb".to_string(),
                suggested_tmdb_id: Some(cand.summary.tmdb_id),
                suggested_title: Some(cand.summary.title.clone()),
                suggested_original_title: cand.summary.original_title.clone(),
                suggested_year: sug_year,
                suggested_tmdb_episodes: cand.number_of_episodes,
                suggested_season: None,
            });
        }
    }

    // 2b. Check Live-Action vs Anime adaptation mismatch (`wrong_adaptation`, e.g. Hakozume 2021 J-drama vs 2022 anime)
    let cur_year = detail
        .summary
        .release_date
        .as_deref()
        .and_then(|d| d.get(0..4))
        .and_then(|y| y.parse::<i32>().ok());
    let cur_is_anime = detail.summary.is_anime;
    let anime_conflict = anime_hint.is_some_and(|exp| exp != cur_is_anime);
    let year_and_ep_conflict = local_year.is_some()
        && cur_year.is_some()
        && local_year != cur_year
        && tmdb_eps > 0
        && tmdb_eps != local_ep_count as i64;
    if anime_conflict || year_and_ep_conflict {
        let query_name = dom_title_opt
            .as_ref()
            .map(|(t, _, _)| t.clone())
            .unwrap_or_else(|| {
                strip_year_from_title_for_search(
                    media
                        .original_title
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&media.title),
                )
            });
        let cur_rel = score_title_relevance(&detail.summary.title, &query_name).max(
            detail
                .summary
                .original_title
                .as_deref()
                .map(|o| score_title_relevance(o, &query_name))
                .unwrap_or(0),
        );
        let cur_score = score_identity_tmdb_candidate(
            cur_rel,
            cur_year,
            tmdb_eps,
            cur_is_anime,
            local_year,
            local_ep_count,
            anime_hint,
        );

        let local_max_ep = local_ep_keys.iter().map(|(_, e)| *e as i64).max().unwrap_or(0);
        let mut best_alt: Option<(i32, TmdbDetail)> = None;
        if let Ok(hits) = tmdb.search_tv(&query_name).await {
            for h in hits.into_iter().take(6) {
                if h.tmdb_id == media.tmdb_id {
                    continue;
                }
                if let Ok(cand) = tmdb.detail("tv", h.tmdb_id).await {
                    let c_eps = cand.number_of_episodes.unwrap_or(0);
                    // Reject candidates whose total episode count cannot even hold our highest local episode number
                    // (e.g. local has S01E07..E11 anime eps -> max_ep=11 > 8-ep live-action drama).
                    if local_max_ep > 0 && c_eps > 0 && c_eps < local_max_ep {
                        continue;
                    }
                    let c_year = cand
                        .summary
                        .release_date
                        .as_deref()
                        .and_then(|d| d.get(0..4))
                        .and_then(|y| y.parse::<i32>().ok());
                    let c_rel = score_title_relevance(&cand.summary.title, &query_name).max(
                        cand.summary
                            .original_title
                            .as_deref()
                            .map(|o| score_title_relevance(o, &query_name))
                            .unwrap_or(0),
                    );
                    let c_score = score_identity_tmdb_candidate(
                        c_rel,
                        c_year,
                        c_eps,
                        cand.summary.is_anime,
                        local_year,
                        local_ep_count,
                        anime_hint,
                    );
                    if c_score >= cur_score + 35
                        && best_alt.as_ref().is_none_or(|(bs, _)| c_score > *bs)
                    {
                        best_alt = Some((c_score, cand));
                    }
                }
            }
        }

        if let Some((_, cand)) = best_alt {
            let sug_year = cand
                .summary
                .release_date
                .as_deref()
                .and_then(|d| d.get(0..4))
                .and_then(|y| y.parse::<i32>().ok());
            let cur_kind = if cur_is_anime { "动画版" } else { "真人版" };
            let alt_kind = if cand.summary.is_anime { "动画版" } else { "真人版" };
            let year_note = local_year
                .map(|y| format!("{y} 年"))
                .unwrap_or_else(|| "本地".into());
            return Some(IdentityAuditIssue {
                media_id: media.id,
                current_title: media.title.clone(),
                current_original_title: media.original_title.clone(),
                current_year: media.year,
                current_tmdb_id: media.tmdb_id,
                library_path: raw_path.to_string(),
                issue_kind: "wrong_adaptation".to_string(),
                confidence: "high".to_string(),
                reason: format!(
                    "当前误绑定为{cur_kind}《{}》（{} · {tmdb_eps} 集），但本地目录特征为 {year_note} {local_ep_count} 集，高度匹配{alt_kind}《{}》",
                    media.title,
                    cur_year.map(|y| y.to_string()).unwrap_or_else(|| "未知年份".into()),
                    cand.summary.title
                ),
                evidence_files,
                local_episode_count: local_ep_count,
                tmdb_episode_count: Some(tmdb_eps),
                suggested_action: "rebind_tmdb".to_string(),
                suggested_tmdb_id: Some(cand.summary.tmdb_id),
                suggested_title: Some(cand.summary.title.clone()),
                suggested_original_title: cand.summary.original_title.clone(),
                suggested_year: sug_year,
                suggested_tmdb_episodes: cand.number_of_episodes,
                suggested_season: None,
            });
        }
    }

    // 3. Check root-level episodes whose embedded episode titles match Season 2+ (`wrong_season_at_root`)
    if tmdb_seasons >= 2 {
        let root_eps = root_episodes_without_explicit_season(&rel_paths);
        if root_eps.len() >= 2 {
            if let Some(ep_lang) = detect_episode_title_language(&root_eps) {
                let s1_eps = tmdb
                    .fetch_season_episodes(media.tmdb_id, 1, Some(ep_lang))
                    .await
                    .unwrap_or_default();
                let (m1, score1) = score_root_episodes_against_season(&root_eps, &s1_eps);

                let mut best_season: Option<(i32, usize, i32)> = None;
                let max_check = (tmdb_seasons as i32).min(4);
                for s_num in 2..=max_check {
                    let sk_eps = tmdb
                        .fetch_season_episodes(media.tmdb_id, s_num, Some(ep_lang))
                        .await
                        .unwrap_or_default();
                    let (mk, scorek) = score_root_episodes_against_season(&root_eps, &sk_eps);
                    if mk >= 2 && scorek >= score1 + 100 && mk > m1 {
                        if best_season.as_ref().is_none_or(|(_, _, bs)| scorek > *bs) {
                            best_season = Some((s_num, mk, scorek));
                        }
                    }
                }

                if let Some((target_s, matched_k, _)) = best_season {
                    return Some(IdentityAuditIssue {
                        media_id: media.id,
                        current_title: media.title.clone(),
                        current_original_title: media.original_title.clone(),
                        current_year: media.year,
                        current_tmdb_id: media.tmdb_id,
                        library_path: raw_path.to_string(),
                        issue_kind: "wrong_season_at_root".to_string(),
                        confidence: "high".to_string(),
                        reason: format!(
                            "根目录散落 {} 集未分季文件，其中 {matched_k} 集分集标题精确匹配第 {target_s} 季（第 1 季仅匹配 {m1} 集）",
                            root_eps.len()
                        ),
                        evidence_files,
                        local_episode_count: local_ep_count,
                        tmdb_episode_count: Some(tmdb_eps),
                        suggested_action: "move_to_season".to_string(),
                        suggested_tmdb_id: None,
                        suggested_title: None,
                        suggested_original_title: None,
                        suggested_year: None,
                        suggested_tmdb_episodes: None,
                        suggested_season: Some(target_s),
                    });
                }
            }
        }
    }

    None
}

async fn audit_library_identity(
    State(state): State<AppState>,
    Json(input): Json<AuditIdentityInput>,
) -> AppResult<Json<IdentityAuditReport>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    if settings.tmdb.api_key.trim().is_empty() {
        return Err(AppError::BadRequest(
            "请先在「设置 → TMDB & Jellyfin」中配置 TMDB API Key".into(),
        ));
    }

    let all_media = state.db.list_media().await?;
    let limit = input.limit.unwrap_or(100).clamp(1, 300);
    let targets: Vec<MediaItem> = if let Some(ids) = input.ids.filter(|v| !v.is_empty()) {
        let id_set: HashSet<i64> = ids.into_iter().collect();
        all_media
            .into_iter()
            .filter(|m| m.media_type == "tv" && id_set.contains(&m.id))
            .take(limit)
            .collect()
    } else {
        all_media
            .into_iter()
            .filter(|m| m.media_type == "tv" && m.library_path.is_some())
            .take(limit)
            .collect()
    };

    let scanned = targets.len();
    let sem = Arc::new(tokio::sync::Semaphore::new(6));
    let mut handles = Vec::with_capacity(scanned);
    for media in targets {
        let st = state.clone();
        let cfg = settings.clone();
        let sem_c = sem.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem_c.acquire().await.ok()?;
            audit_single_tv_identity(&st, &cfg, &media).await
        }));
    }

    let mut issues = Vec::new();
    for h in handles {
        if let Ok(Some(issue)) = h.await {
            issues.push(issue);
        }
    }
    issues.sort_by(|a, b| a.media_id.cmp(&b.media_id));

    Ok(Json(IdentityAuditReport { scanned, issues }))
}

async fn fix_library_identity(
    State(state): State<AppState>,
    Json(input): Json<FixIdentityInput>,
) -> AppResult<Json<FixIdentityResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let media = state
        .db
        .get_media(input.media_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{} not found", input.media_id)))?;

    let raw_path = media
        .library_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("该媒体无本地路径".into()))?;
    let local_path = PathBuf::from(map_jellyfin_path_to_local(
        raw_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));

    match input.action.as_str() {
        "rebind_tmdb" => {
            let target_tmdb_id = input
                .target_tmdb_id
                .filter(|id| *id > 0)
                .ok_or_else(|| AppError::BadRequest("缺少有效的 target_tmdb_id".into()))?;
            let tmdb = TmdbClient::new(state.http.clone(), settings.tmdb.clone());
            let detail = tmdb.detail("tv", target_tmdb_id).await?;
            let new_title = detail.summary.title.clone();
            let new_orig = detail.summary.original_title.clone();
            let new_year = detail
                .summary
                .release_date
                .as_deref()
                .and_then(|d| d.get(0..4))
                .and_then(|y| y.parse::<i64>().ok());

            // Check if another row already holds (target_tmdb_id, media_type)
            let conflict: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM media_items WHERE tmdb_id = ? AND media_type = ? AND id != ?",
            )
            .bind(target_tmdb_id)
            .bind(&media.media_type)
            .bind(media.id)
            .fetch_optional(state.db.pool())
            .await?;
            if let Some(other_id) = conflict {
                return Err(AppError::BadRequest(format!(
                    "媒体库中已存在 TMDB #{target_tmdb_id}（媒体 #{other_id}），请先合并或删除重复条目"
                )));
            }

            // 1. Purge stale artwork (poster.jpg / fanart.jpg / banner.jpg / *-thumb.jpg), stale
            //    episode .nfo files, and tiny ad-spam videos before writing new metadata.
            let mut active_local_dir = local_path.clone();
            let mut active_raw_path = raw_path.to_string();
            let mut folder_renamed = false;
            if active_local_dir.is_dir() {
                let purge_dir = active_local_dir.clone();
                let _ = tokio::task::spawn_blocking(move || purge_stale_identity_sidecars(&purge_dir))
                    .await;

                // 2. Rename stale directory if its `[tmdbid-OLD]` tag disagrees with target_tmdb_id
                //    (Jellyfin gives `[tmdbid-OLD]` in folder names priority over tvshow.nfo!).
                let folder_tmdb = extract_folder_tmdbid(raw_path);
                let safe_title = sanitize_pack_folder_segment(&new_title);
                let canonical_folder_name = match new_year {
                    Some(y) => format!("{safe_title}({y})[tmdbid-{target_tmdb_id}]"),
                    None => format!("{safe_title}[tmdbid-{target_tmdb_id}]"),
                };
                let cur_folder_name = active_local_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                let should_rename = folder_tmdb.is_some_and(|id| id != target_tmdb_id)
                    || cur_folder_name != canonical_folder_name;

                if should_rename {
                    if let Some(parent_local) = active_local_dir.parent() {
                        let target_local = parent_local.join(&canonical_folder_name);
                        if !target_local.exists() {
                            let src_c = active_local_dir.clone();
                            let dst_c = target_local.clone();
                            if tokio::task::spawn_blocking(move || std::fs::rename(&src_c, &dst_c))
                                .await
                                .ok()
                                .and_then(|r| r.ok())
                                .is_some()
                            {
                                active_local_dir = target_local;
                                if let Some(parent_raw) = std::path::Path::new(raw_path).parent() {
                                    active_raw_path = parent_raw
                                        .join(&canonical_folder_name)
                                        .to_string_lossy()
                                        .into_owned();
                                }
                                folder_renamed = true;
                            }
                        }
                    }
                }
            }

            // 3. Update SQLite record with full TMDB metadata and clear stale `jellyfin_item_id`
            //    so `get_media_image` immediately serves the fresh poster and Jellyfin re-links cleanly.
            sqlx::query(
                "UPDATE media_items SET tmdb_id = ?, title = ?, original_title = ?, year = ?, \
                 overview = ?, poster_path = ?, backdrop_path = ?, is_anime = ?, \
                 library_path = ?, suggested_path = CASE WHEN ? = 1 THEN NULL ELSE suggested_path END, \
                 naming_compliant = CASE WHEN ? = 1 THEN 1 ELSE naming_compliant END, \
                 jellyfin_item_id = NULL, updated_at = datetime('now') WHERE id = ?",
            )
            .bind(target_tmdb_id)
            .bind(&new_title)
            .bind(&new_orig)
            .bind(new_year)
            .bind(&detail.summary.overview)
            .bind(&detail.summary.poster_path)
            .bind(&detail.summary.backdrop_path)
            .bind(if detail.summary.is_anime { 1 } else { 0 })
            .bind(&active_raw_path)
            .bind(if folder_renamed { 1 } else { 0 })
            .bind(if folder_renamed { 1 } else { 0 })
            .bind(media.id)
            .execute(state.db.pool())
            .await?;

            // 4. Write fresh tvshow.nfo and immediately download fresh poster.jpg & fanart.jpg from TMDB
            let mut nfo_written = None;
            if input.write_nfo && active_local_dir.is_dir() {
                let dir_c = active_local_dir.clone();
                let t_c = new_title.clone();
                let o_c = new_orig.clone();
                let y_c = new_year.map(|v| v as i32);
                let nfo = tokio::task::spawn_blocking(move || {
                    write_tvshow_nfo(&dir_c, target_tmdb_id, &t_c, o_c.as_deref(), y_c)
                })
                .await
                .map_err(|e| AppError::Internal(format!("写入 NFO 线程异常: {e}")))??;
                nfo_written = Some(nfo.to_string_lossy().into_owned());
            }

            if active_local_dir.is_dir() {
                for (tmdb_rel, size, filename) in [
                    (detail.summary.poster_path.as_deref(), "w500", "poster.jpg"),
                    (detail.summary.backdrop_path.as_deref(), "w1280", "fanart.jpg"),
                ] {
                    if let Some(rel) = tmdb_rel.filter(|s| !s.trim().is_empty()) {
                        let url = format!("https://image.tmdb.org/t/p/{size}{rel}");
                        if let Ok(resp) = state
                            .http
                            .get(&url)
                            .timeout(std::time::Duration::from_secs(10))
                            .send()
                            .await
                        {
                            if resp.status().is_success() {
                                if let Ok(bytes) = resp.bytes().await {
                                    if !bytes.is_empty() {
                                        let dest = active_local_dir.join(filename);
                                        let _ = tokio::task::spawn_blocking(move || {
                                            std::fs::write(dest, &bytes)
                                        })
                                        .await;
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if let Ok(mut guard) = state.disk_stats_cache.lock() {
                *guard = None;
            }
            if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
                let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
                let _ = jf.refresh_library().await;
            }

            let rename_note = if folder_renamed {
                "、重命名旧目录并替换为新封面"
            } else {
                "并清理旧封面与 NFO"
            };
            Ok(Json(FixIdentityResponse {
                ok: true,
                media_id: media.id,
                action: "rebind_tmdb".into(),
                nfo_path: nfo_written,
                moved_files: 0,
                message: format!(
                    "已修正为《{new_title}》(TMDB #{target_tmdb_id}){rename_note}，已写入 tvshow.nfo 锁定并通知 Jellyfin 刷新"
                ),
            }))
        }
        "move_to_season" => {
            let target_season = input
                .target_season
                .filter(|s| (1..=99).contains(s))
                .ok_or_else(|| AppError::BadRequest("缺少有效的 target_season (1-99)".into()))?;
            let dir_c = local_path.clone();
            let moved = tokio::task::spawn_blocking(move || {
                move_root_episodes_to_season_dir(&dir_c, target_season)
            })
            .await
            .map_err(|e| AppError::Internal(format!("移动分季目录线程异常: {e}")))??;

            recompute_series_subtitle_status(&state.db, media.id, &local_path, None).await;
            if let Ok(mut guard) = state.disk_stats_cache.lock() {
                *guard = None;
            }
            if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
                let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
                let _ = jf.refresh_library().await;
            }

            Ok(Json(FixIdentityResponse {
                ok: true,
                media_id: media.id,
                action: "move_to_season".into(),
                nfo_path: None,
                moved_files: moved,
                message: format!(
                    "已将根目录 {moved} 个分集视频（及配套字幕）安全移入 Season {target_season:02}/"
                ),
            }))
        }
        "archive_abnormal_seasons" => {
            let dir_c = local_path.clone();
            let moved = tokio::task::spawn_blocking(move || archive_abnormal_season_dirs(&dir_c))
                .await
                .map_err(|e| AppError::Internal(format!("归档异常分季线程异常: {e}")))??;

            if let Ok(mut guard) = state.disk_stats_cache.lock() {
                *guard = None;
            }
            if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
                let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
                let _ = jf.refresh_library().await;
            }

            Ok(Json(FixIdentityResponse {
                ok: true,
                media_id: media.id,
                action: "archive_abnormal_seasons".into(),
                nfo_path: None,
                moved_files: moved,
                message: format!(
                    "已将 {moved} 个异常季号目录安全归档至 extras/archived-seasons/（零文件删除）"
                ),
            }))
        }
        other => Err(AppError::BadRequest(format!(
            "不支持的修正动作：{other}"
        ))),
    }
}

#[derive(Debug, Deserialize, Default)]
struct SyncCollectionsInput {
    #[serde(default)]
    collection_keys: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct SyncCollectionsResponse {
    ok: bool,
    synced_collections: usize,
    created_collections: usize,
    added_items: usize,
    message: String,
}

async fn compute_and_enrich_collections(
    state: &AppState,
    settings: &AppSettings,
) -> AppResult<(usize, usize, Vec<PlannedCollection>)> {
    let mut all_media = state.db.list_media().await?;
    let total_scanned = all_media.len();
    let mut tmdb_enriched = 0usize;

    // Lazily enrich movies whose TMDB collection_id hasn't been checked yet (`collection_id IS NULL`)
    if !settings.tmdb.api_key.trim().is_empty() {
        let to_check: Vec<(i64, i64)> = all_media
            .iter()
            .filter(|m| m.media_type == "movie" && m.tmdb_id > 0 && m.collection_id.is_none())
            .take(120)
            .map(|m| (m.id, m.tmdb_id))
            .collect();

        if !to_check.is_empty() {
            let sem = Arc::new(tokio::sync::Semaphore::new(6));
            let mut handles = Vec::with_capacity(to_check.len());
            for (media_id, tmdb_id) in to_check {
                let http = state.http.clone();
                let tmdb_cfg = settings.tmdb.clone();
                let sem_c = sem.clone();
                handles.push(tokio::spawn(async move {
                    let _permit = sem_c.acquire().await.ok()?;
                    let client = TmdbClient::new(http, tmdb_cfg);
                    let detail = client.detail("movie", tmdb_id).await.ok()?;
                    Some((media_id, detail.belongs_to_collection))
                }));
            }

            let mut updates: HashMap<i64, (i64, Option<String>)> = HashMap::new();
            for h in handles {
                if let Ok(Some((mid, col_opt))) = h.await {
                    let (cid, cname) = match col_opt {
                        Some(c) => (c.id, Some(c.name)),
                        None => (0, None), // 0 sentinel = checked, standalone movie
                    };
                    let _ = sqlx::query(
                        "UPDATE media_items SET collection_id = ?, collection_name = COALESCE(?, collection_name), updated_at = datetime('now') WHERE id = ?",
                    )
                    .bind(cid)
                    .bind(&cname)
                    .bind(mid)
                    .execute(state.db.pool())
                    .await;
                    updates.insert(mid, (cid, cname));
                    tmdb_enriched += 1;
                }
            }
            for m in &mut all_media {
                if let Some((cid, cname)) = updates.get(&m.id) {
                    m.collection_id = Some(*cid);
                    if cname.is_some() {
                        m.collection_name = cname.clone();
                    }
                }
            }
        }
    }

    let collections = build_franchise_collections(&all_media);

    // Persist unified franchise collection_name onto every member so the Poster Wall can fold instantly
    for col in &collections {
        for mem in &col.members {
            let _ = sqlx::query(
                "UPDATE media_items SET collection_name = ? WHERE id = ? AND (collection_name IS NULL OR collection_name != ?)",
            )
            .bind(&col.name)
            .bind(mem.media_id)
            .bind(&col.name)
            .execute(state.db.pool())
            .await;
        }
    }

    Ok((total_scanned, tmdb_enriched, collections))
}

async fn plan_library_collections(
    State(state): State<AppState>,
) -> AppResult<Json<CollectionPlanResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let (total_media_scanned, tmdb_enriched, collections) =
        compute_and_enrich_collections(&state, &settings).await?;
    Ok(Json(CollectionPlanResponse {
        total_media_scanned,
        tmdb_enriched,
        collections,
    }))
}

async fn sync_library_collections_to_jellyfin(
    State(state): State<AppState>,
    Json(input): Json<SyncCollectionsInput>,
) -> AppResult<Json<SyncCollectionsResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    if settings.jellyfin.url.trim().is_empty() || settings.jellyfin.api_key.trim().is_empty() {
        return Err(AppError::BadRequest(
            "请先在「设置 → TMDB & Jellyfin」中配置 Jellyfin 地址与 API Key".into(),
        ));
    }

    let (_, _, all_collections) = compute_and_enrich_collections(&state, &settings).await?;
    let key_filter: HashSet<String> = input.collection_keys.into_iter().collect();
    let targets: Vec<PlannedCollection> = if key_filter.is_empty() {
        all_collections
    } else {
        all_collections
            .into_iter()
            .filter(|c| key_filter.contains(&c.key))
            .collect()
    };

    let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin.clone());
    let existing = jf.list_collections().await.unwrap_or_default();

    let mut synced_collections = 0usize;
    let mut created_collections = 0usize;
    let mut added_items = 0usize;

    for col in targets {
        let jf_ids: Vec<String> = col
            .members
            .iter()
            .filter_map(|m| m.jellyfin_item_id.clone())
            .filter(|s| !s.trim().is_empty())
            .collect();
        if jf_ids.len() < 2 {
            continue;
        }
        match jf.upsert_collection(&col.name, &jf_ids, &existing).await {
            Ok((_, created, added)) => {
                synced_collections += 1;
                if created {
                    created_collections += 1;
                }
                added_items += added;
            }
            Err(err) => {
                tracing::warn!(collection = %col.name, error = %err, "failed to sync Jellyfin collection");
            }
        }
    }

    if synced_collections > 0 {
        let _ = jf.refresh_library().await;
    }

    Ok(Json(SyncCollectionsResponse {
        ok: true,
        synced_collections,
        created_collections,
        added_items,
        message: format!(
            "已同步 {synced_collections} 个系列合集到 Jellyfin（新建 {created_collections} 个，新增关联 {added_items} 部影片）"
        ),
    }))
}

#[derive(Debug, Deserialize)]
struct SplitPackPreviewInput {
    media_id: i64,
}

#[derive(Debug, Deserialize)]
struct SplitPackExecuteInput {
    media_id: i64,
    items: Vec<SplitPackPlanItem>,
}

fn sanitize_pack_folder_segment(title: &str) -> String {
    title
        .replace([':', '：', '/', '\\', '?', '*', '"', '<', '>', '|'], ".")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(".")
        .replace("..", ".")
        .trim_matches('.')
        .to_string()
}

async fn preview_split_franchise_pack(
    State(state): State<AppState>,
    Json(input): Json<SplitPackPreviewInput>,
) -> AppResult<Json<SplitPackPreviewResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let media = state
        .db
        .get_media(input.media_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{} not found", input.media_id)))?;
    let raw_path = media
        .library_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("该媒体无本地路径".into()))?;
    let local_path = PathBuf::from(map_jellyfin_path_to_local(
        raw_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));
    if !local_path.is_dir() {
        return Err(AppError::BadRequest(format!(
            "本地目录不存在：{}",
            local_path.display()
        )));
    }

    let dir_c = local_path.clone();
    let scanned = tokio::task::spawn_blocking(move || scan_franchise_pack_subworks(&dir_c))
        .await
        .map_err(|e| AppError::Internal(format!("扫描合集包异常: {e}")))?;

    let movies_root = PathBuf::from(map_jellyfin_path_to_local(
        &settings.organizer.movies_dir,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));
    let anime_root = PathBuf::from(map_jellyfin_path_to_local(
        if media.is_anime {
            &settings.organizer.anime_dir
        } else {
            &settings.organizer.series_dir
        },
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));

    let tmdb = TmdbClient::new(state.http.clone(), settings.tmdb.clone());
    let has_tmdb = !settings.tmdb.api_key.trim().is_empty();
    let mut items = Vec::with_capacity(scanned.len());

    for sub in scanned {
        if sub.detected_kind == "extra" {
            let target_dir = local_path
                .join("extras")
                .join(if sub.is_abnormal_season {
                    "archived-seasons"
                } else {
                    "franchise-archive"
                })
                .to_string_lossy()
                .into_owned();
            items.push(SplitPackPlanItem {
                source_subdir: sub.dir_name,
                action: "archive_extra".into(),
                detected_kind: "extra".into(),
                detected_title: sub.search_title,
                detected_year: None,
                video_count: sub.video_count,
                matched_tmdb_id: None,
                matched_title: None,
                matched_original_title: None,
                matched_year: None,
                target_season: None,
                target_dir,
                note: if sub.is_abnormal_season {
                    "畸形季号目录，安全归档至 extras".into()
                } else {
                    "特典/菜单/游戏附件，保留归档至 extras".into()
                },
            });
            continue;
        }

        let matched = if has_tmdb {
            if sub.detected_kind == "movie" {
                tmdb.search_movie(&sub.search_title, sub.year)
                    .await
                    .ok()
                    .and_then(|v| v.into_iter().next())
            } else {
                tmdb.search_tv(&sub.search_title)
                    .await
                    .ok()
                    .and_then(|v| v.into_iter().next())
            }
        } else {
            None
        };

        let (m_id, m_title, m_orig, m_year) = match matched {
            Some(hit) => {
                let y = hit
                    .release_date
                    .as_deref()
                    .and_then(|d| d.get(0..4))
                    .and_then(|s| s.parse::<i32>().ok())
                    .or(sub.year);
                (Some(hit.tmdb_id), Some(hit.title), hit.original_title, y)
            }
            None => (None, None, None, sub.year),
        };

        let folder_title = sanitize_pack_folder_segment(
            m_title.as_deref().unwrap_or(&sub.search_title),
        );
        let year_seg = m_year.map(|y| format!("({y})")).unwrap_or_default();
        let tmdb_seg = m_id.map(|id| format!("[tmdbid-{id}]")).unwrap_or_default();
        let folder_name = format!("{folder_title}{year_seg}{tmdb_seg}");

        let (action, target_dir, target_season, note) = if sub.detected_kind == "movie" {
            (
                "move_movie".to_string(),
                movies_root.join(&folder_name).to_string_lossy().into_owned(),
                None,
                "主影片与字幕移至电影目录，菜单/PV/特典归入 extras".to_string(),
            )
        } else {
            (
                "move_tv_season".to_string(),
                anime_root.join(&folder_name).to_string_lossy().into_owned(),
                Some(1),
                "正片与字幕移入 Season01 并写入 tvshow.nfo 锁定".to_string(),
            )
        };

        items.push(SplitPackPlanItem {
            source_subdir: sub.dir_name,
            action,
            detected_kind: sub.detected_kind,
            detected_title: sub.search_title,
            detected_year: sub.year,
            video_count: sub.video_count,
            matched_tmdb_id: m_id,
            matched_title: m_title,
            matched_original_title: m_orig,
            matched_year: m_year,
            target_season,
            target_dir,
            note,
        });
    }

    Ok(Json(SplitPackPreviewResponse {
        media_id: media.id,
        source_path: local_path.to_string_lossy().into_owned(),
        items,
    }))
}

async fn execute_split_franchise_pack(
    State(state): State<AppState>,
    Json(input): Json<SplitPackExecuteInput>,
) -> AppResult<Json<SplitPackExecuteResponse>> {
    if input.items.is_empty() {
        return Err(AppError::BadRequest("请至少勾选 1 个需要拆分的子目录".into()));
    }
    let settings = state.db.get_app_settings(&state.config).await?;
    let media = state
        .db
        .get_media(input.media_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media #{} not found", input.media_id)))?;
    let raw_path = media
        .library_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("该媒体无本地路径".into()))?;
    let local_path = PathBuf::from(map_jellyfin_path_to_local(
        raw_path,
        &settings.jellyfin.path_prefix,
        &settings.jellyfin.local_path_prefix,
    ));

    // Path safety validation
    for it in &input.items {
        if it.source_subdir.contains("..")
            || it.source_subdir.contains('/')
            || it.source_subdir.contains('\\')
        {
            return Err(AppError::BadRequest(format!(
                "非法源子目录名：{}",
                it.source_subdir
            )));
        }
        if it.target_dir.trim().is_empty() || it.target_dir.contains("..") {
            return Err(AppError::BadRequest(format!(
                "非法目标路径：{}",
                it.target_dir
            )));
        }
    }

    let dir_c = local_path.clone();
    let items_c = input.items.clone();
    let (moved_works, archived_extras, created_dirs) = tokio::task::spawn_blocking(move || {
        execute_franchise_pack_split(&dir_c, &items_c)
    })
    .await
    .map_err(|e| AppError::Internal(format!("执行拆分线程异常: {e}")))??;

    if let Ok(mut guard) = state.disk_stats_cache.lock() {
        *guard = None;
    }
    if settings.jellyfin.auto_refresh && !settings.jellyfin.url.trim().is_empty() {
        let jf = JellyfinClient::new(state.http.clone(), settings.jellyfin);
        let _ = jf.refresh_library().await;
    }

    Ok(Json(SplitPackExecuteResponse {
        ok: true,
        media_id: media.id,
        moved_works,
        archived_extras,
        created_dirs,
        message: format!(
            "合集包无损拆分完成：拆出 {moved_works} 部独立作品，归档 {archived_extras} 个特典/异常目录，已通知 Jellyfin 刷新"
        ),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_entry(rel: &str, size_mb: u64, kind: &str) -> DiskFileEntry {
        DiskFileEntry {
            relative_path: rel.to_string(),
            size_bytes: size_mb * 1_000_000,
            kind: kind.to_string(),
            is_primary: false,
        }
    }

    #[test]
    fn detects_same_folder_and_quality_subfolder_duplicates_without_arc_false_positives() {
        let root = std::path::Path::new("/tmp/test-series");

        // 1. Same-folder duplicate (Saint Cecilia: 1.45 GB 1080p MKV vs 384 MB MP4 with sub)
        let files_sc = vec![
            mk_entry("Season 1/Shiro Seijo to Kuro Bokushi S01E01.mkv", 1456, "video"),
            mk_entry("Season 1/白聖女與黑牧師 S01E01.mp4", 384, "video"),
            mk_entry("Season 1/白聖女與黑牧師 S01E01.zh.hi.srt", 1, "subtitle"),
        ];
        let groups_sc = detect_duplicate_video_groups("tv", root, &files_sc);
        assert_eq!(groups_sc.len(), 1);
        assert_eq!(groups_sc[0].label, "S01E01");
        assert!(groups_sc[0].candidates[0].recommended_keep);
        assert!(groups_sc[0].candidates[0].relative_path.ends_with(".mkv"));
        assert!(!groups_sc[0].candidates[1].recommended_keep);
        assert!(groups_sc[0].candidates[1].has_chinese_sub);

        // 2. Quality subfolder duplicate (Berserk BDRip 1080p vs DVDRip 480p WMV)
        let files_bk = vec![
            mk_entry("BDRip.1440x1080.RAW.U2/Season 1/Berserk - S01E01 HDTV-1080p.mkv", 1347, "video"),
            mk_entry("DVDRip.WMV.640x480.RAW.U2/[アニメ] 剣風伝奇ベルセルク 第01話 (DVD 640x480 WMV9).wmv", 274, "video"),
        ];
        let groups_bk = detect_duplicate_video_groups("tv", root, &files_bk);
        assert_eq!(groups_bk.len(), 1);
        assert!(groups_bk[0].candidates[0].relative_path.contains("BDRip"));

        // 3. Monogatari distinct story arc folders MUST NOT collide
        let files_mono = vec![
            mk_entry("4.猫物语（白）/Nekomonogatari - 01.mkv", 1300, "video"),
            mk_entry("5.倾物语/Kabukimonogatari - 01.mkv", 1275, "video"),
        ];
        assert!(detect_duplicate_video_groups("tv", root, &files_mono).is_empty());

        // 4. Steins;Gate 23 vs 23 β MUST NOT collide
        let files_sg = vec![
            mk_entry("[ReinForce] Steins;Gate - 23 (BD 1920x1080).mkv", 1975, "video"),
            mk_entry("[ReinForce] Steins;Gate - 23 β (BDRip 1920x1080).mkv", 1720, "video"),
        ];
        assert!(detect_duplicate_video_groups("tv", root, &files_sg).is_empty());
    }

    #[test]
    fn dedupes_byte_identical_bazarr_subtitles_and_keeps_canonical_file() {
        let dir = tempfile::tempdir().unwrap();
        let body = b"[Script Info]\nTitle: Demo\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello\n";
        let en_body = b"1\n00:00:01,000 --> 00:00:03,000\nDifferent English Subtitle Content!\n";
        std::fs::write(dir.path().join("S01E01.chi.ass"), body).unwrap();
        std::fs::write(dir.path().join("S01E01.chi.0.ass"), body).unwrap();
        std::fs::write(dir.path().join("S01E01.chi.1.ass"), body).unwrap();
        std::fs::write(dir.path().join("S01E01.ass"), body).unwrap();
        std::fs::write(dir.path().join("S01E01.en.srt"), en_body).unwrap();

        let (kept, dups) = scan_duplicate_subtitles_in_dir(dir.path());
        assert_eq!(kept, 1);
        assert_eq!(dups.len(), 3);
        // Must keep canonical `S01E01.chi.ass` and never touch `S01E01.en.srt`
        let dup_names: Vec<String> = dups
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert!(!dup_names.contains(&"S01E01.chi.ass".to_string()));
        assert!(!dup_names.contains(&"S01E01.en.srt".to_string()));
        assert!(dup_names.contains(&"S01E01.chi.0.ass".to_string()));
        assert!(dup_names.contains(&"S01E01.chi.1.ass".to_string()));
    }

    #[test]
    fn cleans_numbered_spam_recursively_and_replaces_stale_chinese_sidecars() {
        let dir = tempfile::tempdir().unwrap();
        let s01 = dir.path().join("S01");
        std::fs::create_dir_all(&s01).unwrap();

        // 1. Recursive numbered subtitle spam inside season subdirectory
        std::fs::write(s01.join("S01E01.mkv"), b"vid").unwrap();
        std::fs::write(s01.join("S01E01.chi.srt"), b"canonical").unwrap();
        for i in 0..6 {
            std::fs::write(s01.join(format!("S01E01.chi.{i}.srt")), format!("spam-{i}")).unwrap();
        }
        let cleaned = cleanup_numbered_subtitle_spam_in_dir(dir.path());
        assert_eq!(cleaned, 6);
        assert!(s01.join("S01E01.chi.srt").exists());
        assert!(!s01.join("S01E01.chi.0.srt").exists());

        // 2. Replacing stale Chinese sidecars preserves English track and new Chinese file
        let vid = s01.join("S01E01.mkv");
        let new_zh = s01.join("S01E01.zh-Hans.ass");
        std::fs::write(&new_zh, b"new-zh").unwrap();
        std::fs::write(s01.join("S01E01.zh-Hant.srt"), b"old-hant").unwrap();
        std::fs::write(s01.join("S01E01.en.srt"), b"keep-en").unwrap();

        let removed = remove_stale_chinese_subtitles_for_video(&vid, &new_zh);
        assert_eq!(removed, 2); // removed `.chi.srt` and `.zh-Hant.srt`
        assert!(new_zh.exists());
        assert!(s01.join("S01E01.en.srt").exists());
        assert!(!s01.join("S01E01.chi.srt").exists());
        assert!(!s01.join("S01E01.zh-Hant.srt").exists());
    }

    #[test]
    fn detects_hardcoded_chinese_fansub_mp4_without_false_positives() {
        assert!(has_hardcoded_chinese_fansub_mp4(std::path::Path::new(
            "[SweetSub][FLCL Alternative][01][720P][CHS].mp4"
        )));
        assert!(has_hardcoded_chinese_fansub_mp4(std::path::Path::new(
            "[orion origin] Hikari no Ou [10] [END] [1080p] [H265 AAC] [CHS].mp4"
        )));
        assert!(has_hardcoded_chinese_fansub_mp4(std::path::Path::new(
            "[HYSUB][BERSERK 2][09.5][BIG5_MP4][1280X720].mp4"
        )));
        assert!(has_hardcoded_chinese_fansub_mp4(std::path::Path::new(
            "[动漫国字幕组][某番][01][简日双语].mp4"
        )));
        // Plain MP4 without Chinese fansub tag must NOT match
        assert!(!has_hardcoded_chinese_fansub_mp4(std::path::Path::new(
            "Memento(2000).mp4"
        )));
        // MKV relies on ffprobe soft-stream check, not filename tag
        assert!(!has_hardcoded_chinese_fansub_mp4(std::path::Path::new(
            "[SweetSub][FLCL Alternative][01][720P][CHS].mkv"
        )));
    }

    #[tokio::test]
    async fn should_skip_media_live_reacts_immediately_to_ignored_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::connect(&dir.path().join("live_skip.db")).await.unwrap();
        let item = db
            .upsert_jellyfin_media(
                99999,
                "tv",
                "测试剧集",
                None,
                Some(2024),
                None,
                false,
                "jf-99999",
                Some("/media/Show/Test"),
                "missing",
                Some("缺中字"),
                true,
                None,
            )
            .await
            .unwrap();

        assert!(should_skip_media_live(&db, item.id).await.is_none());

        sqlx::query("UPDATE media_items SET subtitle_status = 'ignored' WHERE id = ?")
            .bind(item.id)
            .execute(db.pool())
            .await
            .unwrap();
        assert!(should_skip_media_live(&db, item.id)
            .await
            .is_some_and(|r| r.contains("无需字幕")));

        db.delete_media(item.id).await.unwrap();
        assert!(should_skip_media_live(&db, item.id)
            .await
            .is_some_and(|r| r.contains("删除")));
    }

    #[test]
    fn formats_missing_episodes_summary_with_range_compression_and_optimizes_search_titles() {
        let mk_ep = |s: i32, e: i32, has_zh: bool| EpisodeVideoEntry {
            season: s,
            episode: e,
            relative_path: format!("Season {s}/S{s:02}E{e:02}.mkv"),
            path: PathBuf::from(format!("/tmp/S{s:02}E{e:02}.mkv")),
            has_chinese_sub: has_zh,
            has_llm_sub: false,
        };

        let eps = vec![
            mk_ep(1, 1, true),
            mk_ep(1, 4, false),
            mk_ep(1, 12, false),
            mk_ep(2, 5, false),
            mk_ep(2, 6, false),
            mk_ep(2, 7, false),
        ];
        assert_eq!(
            format_missing_episodes_summary(&eps, None),
            "缺中字 5/6 集：S01E04, S01E12, S02E05–E07"
        );

        let variants = clean_subtitle_search_variants("秘密内幕：女警的反击 (2021)[tmdbid-124800]");
        assert!(variants.contains(&"秘密内幕：女警的反击".to_string()));
        assert!(variants.contains(&"秘密内幕 女警的反击".to_string()));
        assert!(variants.contains(&"秘密内幕".to_string()));

        let amp_variants = clean_subtitle_search_variants("Love, Death & Robots (2019)");
        assert!(amp_variants.contains(&"Love Death and Robots".to_string()));

        let mut season_names = std::collections::HashMap::new();
        season_names.insert(17, "Thousand-Year Blood War".to_string());
        let multi = TmdbMultilingualTitles {
            en_title: Some("Odd Taxi".into()),
            zh_cn_title: Some("奇巧计程车".into()),
            zh_tw_title: Some("奇巧計程車".into()),
            original_title: Some("オッドタクシー".into()),
            alt_titles: vec![],
            imdb_id: None,
            season_names,
        };
        let (primary, alts) =
            build_multilingual_query_titles("オッドタクシー", &["奇巧计程车"], Some(&multi), "zh");
        assert_eq!(primary, "奇巧计程车");
        assert!(alts.iter().any(|x| x == "Odd Taxi"));

        // Inline bracketed alias cleaning & CJK+digits splitting
        let yamato_en =
            clean_subtitle_search_variants("Star Blazers [Space Battleship Yamato] 2205: The New Voyage");
        assert!(yamato_en.iter().any(|x| x == "Space Battleship Yamato 2205"));
        assert!(yamato_en.iter().any(|x| x.contains("Star Blazers 2205")));

        let yamato_zh = clean_subtitle_search_variants("宇宙战舰大和号2205 新的旅程");
        assert!(yamato_zh.iter().any(|x| x == "宇宙战舰大和号 2205"));
        assert!(yamato_zh.iter().any(|x| x == "宇宙战舰大和号2205"));

        // Fractional `.5` OVA specials MUST NOT collide with regular integer episode `13`
        assert_eq!(parse_episode_key_from_filename("13.5.mkv"), (None, None));
        assert_eq!(parse_episode_key_from_filename("S02E13.5.mkv"), (None, None));
        assert_eq!(parse_episode_key_from_filename("13.mkv"), (None, Some(13)));

        // Short 5-letter Latin title `Shiki` MUST NOT false-match unrelated anime words
        assert!(score_title_relevance("Romelia Senki: Guntai Soshiki Shita", "Shiki") < 45);
        assert!(score_title_relevance("Game Chishiki de Musou Suru", "Shiki") < 45);
        assert!(score_title_relevance("Inuyashiki Last Hero", "Shiki") < 45);
        assert!(score_title_relevance("Shiki 04", "Shiki") >= 85);

        // Season arc injection (Bleach S17 -> Thousand-Year Blood War)
        let mut bleach_alts = vec![];
        let bleach_multi = TmdbMultilingualTitles {
            en_title: Some("Bleach".into()),
            season_names: [(17, "Thousand-Year Blood War".to_string())].into_iter().collect(),
            ..Default::default()
        };
        append_season_arc_titles("Bleach", &mut bleach_alts, Some(&bleach_multi), Some(17));
        assert!(bleach_alts.iter().any(|x| x == "Bleach Thousand-Year Blood War"));

        // Pack consensus rescues a quiet episode agreeing with 3 sibling offsets & rejects mismatch
        let near_miss = TimingVerdict {
            accepted: false,
            inconclusive: false,
            method: "audio_vad_mono".into(),
            score: 0.22,
            peak_z: 2.5,
            offset_secs: -1.0,
            rate: 1.0,
            segmented: false,
            cut_point_secs: None,
            corrected: false,
            segments: vec![],
            window_offsets: vec![-1.0, -0.9],
            window_scores: vec![0.22, 0.21],
            summary: "near miss".into(),
        };
        let rescued = try_accept_with_pack_consensus(
            &near_miss,
            "1\n00:00:05,000 --> 00:00:07,000\nHello\n",
            true,
            &[-0.9, -1.0, -1.1],
        );
        assert!(rescued.is_some_and(|(v, _)| v.accepted && v.method.contains("pack_consensus")));

        let wrong_ep = TimingVerdict {
            offset_secs: 45.0,
            ..near_miss
        };
        assert!(try_accept_with_pack_consensus(
            &wrong_ep,
            "1\n00:00:05,000 --> 00:00:07,000\nHello\n",
            true,
            &[-0.9, -1.0, -1.1],
        )
        .is_none());
    }
}
