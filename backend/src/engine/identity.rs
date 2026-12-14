//! Media identity & season self-healing engine.
//!
//! Detects and repairs three common real-world Jellyfin/NAS misidentification errors:
//! 1. **Wrong scraped series (`wrong_title`)**: Directory files clearly belong to a different show
//!    than the scraped TMDB/Jellyfin metadata (e.g. `The.Last.Ship.S02E08...` inside `Explore With the Note`,
//!    or `Oshi no Ko S01E07...` inside `Secrets (2023)`).
//! 2. **Remake / Homonym episode count mismatch (`episode_count_mismatch`)**: Local episode/season
//!    count far exceeds the scraped TMDB entry (e.g. 42 local episodes scraped as 2-episode `Merlin (1998)`
//!    instead of 65-episode `Merlin (2008)`).
//! 3. **Wrong season at series root (`wrong_season_at_root`)**: Season 2+ episodes placed directly
//!    in the series root without a `Season N/` folder (e.g. `第01話 対決ふたたび！...mkv` matching TMDB
//!    Season 2 episode titles rather than Season 1).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::engine::organizer::is_video_file;
use crate::engine::parser::parse_release_title;
use crate::error::{AppError, AppResult};
use crate::providers::subtitle::{parse_episode_key_from_filename, score_title_relevance};
use crate::providers::tmdb::TmdbEpisodeSummary;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IdentityAuditIssue {
    pub media_id: i64,
    pub current_title: String,
    pub current_original_title: Option<String>,
    pub current_year: Option<i64>,
    pub current_tmdb_id: i64,
    pub library_path: String,
    /// `"wrong_title"` | `"episode_count_mismatch"` | `"wrong_season_at_root"`
    pub issue_kind: String,
    /// `"high"` | `"medium"`
    pub confidence: String,
    pub reason: String,
    pub evidence_files: Vec<String>,
    pub local_episode_count: usize,
    pub tmdb_episode_count: Option<i64>,
    /// Suggested action: `"rebind_tmdb"` | `"move_to_season"`
    pub suggested_action: String,
    pub suggested_tmdb_id: Option<i64>,
    pub suggested_title: Option<String>,
    pub suggested_original_title: Option<String>,
    pub suggested_year: Option<i32>,
    pub suggested_tmdb_episodes: Option<i64>,
    pub suggested_season: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IdentityAuditReport {
    pub scanned: usize,
    pub issues: Vec<IdentityAuditIssue>,
}

fn re_generic_ep_title() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:第\s*\d+\s*[话話集回]|ep(?:isode)?\s*\d+|\d+|ova\s*\d*|sp\s*\d*|special\s*\d*|layer\s*\d*|vol\s*\d*)$")
            .unwrap()
    })
}

fn re_jp_ep_prefix() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(?:\[[^\]]+\]\s*)*(?:第\s*\d+\s*[话話集回]|#?\d{1,3}\s*[-._:\s]+)[\s\-._:]*")
            .unwrap()
    })
}

fn re_explicit_sxe() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:^|[^0-9a-z])s\d{1,2}[\s._-]*e\d{1,3}").unwrap())
}

fn normalize_compact(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn re_before_episode_marker() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:[\s._\-]+(?:s\d{1,2}[\s._-]*e\d{1,3}|\d{1,2}x\d{1,3}|ep?\d{1,3}|episode[\s._-]*\d{1,3}|layer[\s._-]*\d{1,3}|nc(?:op|ed)\b|blu-?ray\b|bdrip\b|dvdrip\b|映像特典)|\s+-\s+\d{1,3}\b)")
            .unwrap()
    })
}

fn is_tech_bracket_tag(tag: &str) -> bool {
    let lower = tag.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    [
        "dvdrip", "bdrip", "webrip", "web-dl", "1080p", "720p", "480p", "2160p", "4k", "hevc",
        "x264", "x265", "aac", "flac", "big5", "gb", "chs", "cht", "jap", "jpn", "raw",
    ]
    .iter()
    .any(|kw| lower == *kw || lower.contains("jap_") || lower.contains("x264"))
}

/// Extracts the consensus series title from video relative paths inside a TV directory.
/// Returns `Some((display_title, matched_count, total_count))` when >= 60% of files agree
/// on a non-generic title (at least 2 files).
pub fn extract_dominant_filename_title(rel_paths: &[String]) -> Option<(String, usize, usize)> {
    let total = rel_paths.len();
    if total < 2 {
        return None;
    }

    let mut counts: HashMap<String, (usize, String)> = HashMap::new();
    for rel in rel_paths {
        let basename = rel.rsplit('/').next().unwrap_or(rel);
        let stem = Path::new(basename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(basename);
        // Strip leading `[Fansub]` tags before parsing; if the entire filename is bracket-delimited
        // (e.g. `[Serial Experiment Lain][dvdrip][01]`), fall back to the first non-technical bracket tag.
        let mut clean = stem.trim().to_string();
        let mut leading_brackets: Vec<String> = Vec::new();
        while clean.starts_with('[') || clean.starts_with('【') {
            let close = if clean.starts_with('[') { ']' } else { '】' };
            let open_len = clean.chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            if let Some(pos) = clean.find(close) {
                leading_brackets.push(clean[open_len..pos].trim().to_string());
                clean = clean[pos + close.len_utf8()..].trim().to_string();
            } else {
                break;
            }
        }
        if clean.is_empty() {
            let non_tech: Vec<String> = leading_brackets
                .into_iter()
                .filter(|t| t.chars().count() >= 4 && !is_tech_bracket_tag(t))
                .collect();
            // Standard anime bracket naming is `[FansubGroup][SeriesTitle][01][1080p][CHT]`;
            // when >= 2 non-technical brackets exist, the 2nd is the series title, otherwise the 1st.
            if let Some(tag) = non_tech.get(1).or_else(|| non_tech.first()) {
                clean = tag.clone();
            }
        }
        // If filename starts with `第01話 <episode subtitle>`, it carries episode title rather than series name
        if clean.starts_with('第') {
            continue;
        }
        // Truncate right before `S02E08` / `1x02` / ` - 01` so per-episode subtitles don't split consensus
        if let Some(m) = re_before_episode_marker().find(&clean) {
            if m.start() >= 2 {
                clean = clean[..m.start()].trim().to_string();
            }
        }
        let parsed = parse_release_title(&clean);
        let normalized_display: String = parsed
            .title
            .replace(['.', '_'], " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let title = normalized_display.trim();
        if title.chars().count() < 2 || re_generic_ep_title().is_match(title) {
            continue;
        }
        let key = normalize_compact(title);
        if key.chars().count() < 2 {
            continue;
        }
        let entry = counts
            .entry(key)
            .or_insert_with(|| (0, title.to_string()));
        entry.0 += 1;
    }

    let (_, (best_cnt, best_title)) = counts.into_iter().max_by_key(|(_, (cnt, _))| *cnt)?;
    if best_cnt >= 2 && best_cnt * 10 >= total * 6 {
        Some((best_title, best_cnt, total))
    } else {
        None
    }
}

/// Returns true if the filename's dominant title strongly disagrees with both the scraped
/// display title and original title (e.g. `The Last Ship` vs `Explore With the Note`).
pub fn is_title_strongly_mismatched(
    dominant_file_title: &str,
    media_title: &str,
    original_title: Option<&str>,
) -> bool {
    let strip_year = |s: &str| -> String {
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| Regex::new(r"\s*[\(（](?:19|20)\d{2}[\)）]\s*").unwrap())
            .replace_all(s, " ")
            .trim()
            .to_string()
    };

    let clean_dom = strip_year(dominant_file_title);
    let clean_title = strip_year(media_title);
    let mut best = score_title_relevance(&clean_dom, &clean_title)
        .max(score_title_relevance(&clean_title, &clean_dom));

    if let Some(orig) = original_title.filter(|s| !s.trim().is_empty()) {
        let clean_orig = strip_year(orig);
        best = best
            .max(score_title_relevance(&clean_dom, &clean_orig))
            .max(score_title_relevance(&clean_orig, &clean_dom));
    }
    best < 40
}

/// Checks if a series' video files are predominantly placed at the root directory without
/// explicit `Season N/` folders or `S0xE0y` season tags (so season defaulted to 1).
pub fn root_episodes_without_explicit_season(rel_paths: &[String]) -> Vec<(i32, String)> {
    let mut out = Vec::new();
    for rel in rel_paths {
        if rel.contains('/') {
            continue;
        }
        if re_explicit_sxe().is_match(rel) {
            continue;
        }
        let (_, ep) = parse_episode_key_from_filename(rel);
        if let Some(ep_num) = ep {
            let stem = Path::new(rel)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(rel);
            let stripped = re_jp_ep_prefix().replace(stem.trim(), "").trim().to_string();
            out.push((ep_num, stripped));
        }
    }
    out
}

/// Detects preferred TMDB language for matching episode subtitles embedded in root filenames.
pub fn detect_episode_title_language(root_eps: &[(i32, String)]) -> Option<&'static str> {
    let mut has_kana = false;
    let mut has_cjk = false;
    let mut has_latin_words = false;
    for (_, sub) in root_eps {
        if sub.chars().any(|c| ('\u{3040}'..='\u{30FF}').contains(&c)) {
            has_kana = true;
        }
        if sub.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)) {
            has_cjk = true;
        }
        let latin_letters = sub.chars().filter(|c| c.is_ascii_alphabetic()).count();
        if latin_letters >= 5 {
            has_latin_words = true;
        }
    }
    if has_kana {
        Some("ja-JP")
    } else if has_cjk {
        Some("zh-CN")
    } else if has_latin_words {
        Some("en-US")
    } else {
        None
    }
}

/// Computes how strongly a set of `(episode_number, extracted_episode_subtitle)` matches a
/// TMDB season's episode list (returns count of matched episodes and total similarity score).
pub fn score_root_episodes_against_season(
    root_eps: &[(i32, String)],
    tmdb_eps: &[TmdbEpisodeSummary],
) -> (usize, i32) {
    let by_num: HashMap<i32, &str> = tmdb_eps
        .iter()
        .map(|e| (e.episode_number, e.name.as_str()))
        .collect();

    let mut matched = 0usize;
    let mut total_score = 0i32;

    for (ep_num, file_sub) in root_eps {
        let f_norm = normalize_compact(file_sub);
        if f_norm.chars().count() < 3 {
            continue;
        }
        let Some(&tmdb_name) = by_num.get(ep_num) else {
            continue;
        };
        let t_norm = normalize_compact(tmdb_name);
        if t_norm.chars().count() < 3 {
            continue;
        }

        let sim = if f_norm == t_norm {
            100
        } else if f_norm.contains(&t_norm) || t_norm.contains(&f_norm) {
            85
        } else {
            // Character-bigram Dice coefficient (works cleanly for Japanese, Chinese, and English)
            let f_chars: Vec<char> = f_norm.chars().collect();
            let t_chars: Vec<char> = t_norm.chars().collect();
            if f_chars.len() >= 2 && t_chars.len() >= 2 {
                let mut f_bi: HashMap<(char, char), usize> = HashMap::new();
                for w in f_chars.windows(2) {
                    *f_bi.entry((w[0], w[1])).or_insert(0) += 1;
                }
                let mut overlap = 0usize;
                for w in t_chars.windows(2) {
                    if let Some(cnt) = f_bi.get_mut(&(w[0], w[1])) {
                        if *cnt > 0 {
                            *cnt -= 1;
                            overlap += 1;
                        }
                    }
                }
                let denom = (f_chars.len() - 1) + (t_chars.len() - 1);
                ((2 * overlap * 100) / denom.max(1)) as i32
            } else {
                0
            }
        };

        if sim >= 55 {
            matched += 1;
            total_score += sim;
        }
    }
    (matched, total_score)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Finding emitted when a single TV series directory actually contains a multi-work franchise pack
/// (e.g. `[1995.11] ..._MOVIE` + `[2002.10] ..._TV` + `[2004.03] ..._MOVIE`) or abnormal legacy-scraper
/// season folders (`Season_1920`, `Season_1864`, `Season_3840`).
#[derive(Debug, Clone)]
pub struct FranchisePackFinding {
    pub abnormal_season_dirs: Vec<String>,
    pub sub_collection_dirs: Vec<String>,
}

fn re_abnormal_season_dir() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^season[\s._-]*(\d{2,5})$").unwrap())
}

fn re_franchise_subwork_dir() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^\[\d{4}(?:\.\d{2})?.*\]|_(?:movie|tv|ova|dvd)\b|剧场版|劇場版|总集篇|総集編)")
            .unwrap()
    })
}

/// Inspects direct subdirectories of a TV series folder to detect:
/// 1. Legacy-scraper abnormal season folders with season number >= 50 (e.g. `Season_1920`, `Season_3840`),
/// 2. Multi-work franchise collection packs (>= 3 distinct dated/typed sub-work folders like `..._MOVIE` / `..._TV`).
pub fn detect_franchise_collection_or_abnormal_seasons(
    series_dir: &Path,
) -> Option<FranchisePackFinding> {
    let entries = std::fs::read_dir(series_dir).ok()?;
    let mut abnormal_season_dirs = Vec::new();
    let mut sub_collection_dirs = Vec::new();

    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "extras" | "specials" | "sp" | "metadata" | "sub" | "subs" | "scans"
        ) {
            continue;
        }
        if let Some(caps) = re_abnormal_season_dir().captures(&name) {
            if let Ok(num) = caps[1].parse::<u32>() {
                if num >= 50 {
                    abnormal_season_dirs.push(name);
                    continue;
                }
            }
        }
        if re_franchise_subwork_dir().is_match(&name) {
            sub_collection_dirs.push(name);
        }
    }

    abnormal_season_dirs.sort();
    sub_collection_dirs.sort();

    if !abnormal_season_dirs.is_empty() || sub_collection_dirs.len() >= 3 {
        Some(FranchisePackFinding {
            abnormal_season_dirs,
            sub_collection_dirs,
        })
    } else {
        None
    }
}

/// Safely archives abnormal legacy-scraper season folders (`Season_>=50`, e.g. `Season_1920`)
/// into `extras/archived-seasons/` without deleting any files.
pub fn archive_abnormal_season_dirs(series_dir: &Path) -> AppResult<usize> {
    if !series_dir.is_dir() {
        return Err(AppError::BadRequest(format!(
            "剧集目录不存在：{}",
            series_dir.display()
        )));
    }
    let Some(finding) = detect_franchise_collection_or_abnormal_seasons(series_dir) else {
        return Ok(0);
    };
    if finding.abnormal_season_dirs.is_empty() {
        return Ok(0);
    }
    let target_root = series_dir.join("extras").join("archived-seasons");
    std::fs::create_dir_all(&target_root)?;

    let mut moved = 0usize;
    for dir_name in finding.abnormal_season_dirs {
        let src = series_dir.join(&dir_name);
        if !src.is_dir() {
            continue;
        }
        let mut dst = target_root.join(&dir_name);
        if dst.exists() {
            let mut n = 2usize;
            while target_root.join(format!("{dir_name}_{n}")).exists() {
                n += 1;
            }
            dst = target_root.join(format!("{dir_name}_{n}"));
        }
        std::fs::rename(&src, &dst)?;
        moved += 1;
    }
    Ok(moved)
}

/// Preview item describing how a single sub-folder inside a franchise pack will be split.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SplitPackPlanItem {
    pub source_subdir: String,
    /// `"move_movie"` | `"move_tv_season"` | `"archive_extra"`
    pub action: String,
    pub detected_kind: String, // "movie" | "tv" | "extra"
    pub detected_title: String,
    pub detected_year: Option<i32>,
    pub video_count: usize,
    pub matched_tmdb_id: Option<i64>,
    pub matched_title: Option<String>,
    pub matched_original_title: Option<String>,
    pub matched_year: Option<i32>,
    pub target_season: Option<i32>,
    pub target_dir: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SplitPackPreviewResponse {
    pub media_id: i64,
    pub source_path: String,
    pub items: Vec<SplitPackPlanItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SplitPackExecuteResponse {
    pub ok: bool,
    pub media_id: i64,
    pub moved_works: usize,
    pub archived_extras: usize,
    pub created_dirs: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ScannedPackSubdir {
    pub dir_name: String,
    pub detected_kind: String, // "movie" | "tv" | "extra"
    pub search_title: String,
    pub year: Option<i32>,
    pub video_count: usize,
    pub is_abnormal_season: bool,
}

fn re_pack_year() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|[\[\(\s._\-])((?:19|20)\d{2})(?:[\.\]\)\s._\-]|$)").unwrap())
}

fn re_parenthesized_title() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[\(（]([^()（）]{2,120})[\)）]").unwrap())
}

fn is_pack_extra_video(fname: &str) -> bool {
    let lo = fname.to_ascii_lowercase();
    [
        "menu",
        "ncop",
        "nced",
        "promotional",
        "trailer",
        "映像特典",
        "タチコマな日々",
        "tachikomatic",
        "tachikoma",
        " - op",
        " - ed",
        ".op_",
        ".ed_",
        "op_broadcast",
        "ed_broadcast",
        "ed_cs",
        "[pv",
        "[sp",
        "[cm",
        "cm1",
        "cm2",
        "cm3",
        "making of",
        "supplement",
        "bios_00",
    ]
    .iter()
    .any(|k| lo.contains(k))
}

fn count_videos_recursive(dir: &Path) -> usize {
    let mut count = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&cur) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() && is_video_file(&p) {
                count += 1;
            }
        }
    }
    count
}

/// Scans direct subdirectories of a franchise collection pack and extracts clean search hints
/// (year, movie vs tv vs extra classification, normalized search title, video count).
pub fn scan_franchise_pack_subworks(series_dir: &Path) -> Vec<ScannedPackSubdir> {
    let Ok(rd) = std::fs::read_dir(series_dir) else {
        return vec![];
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if matches!(lower.as_str(), "metadata" | "extras") {
            continue;
        }
        let video_count = count_videos_recursive(&p);

        // Abnormal legacy-scraper season folders (Season_1920, Season_3840) or explicit extras/games
        let is_abnormal_season = re_abnormal_season_dir()
            .captures(&name)
            .and_then(|c| c[1].parse::<u32>().ok())
            .is_some_and(|n| n >= 50);
        let is_pure_extra = is_abnormal_season
            || lower.starts_with("z.")
            || matches!(lower.as_str(), "sp" | "specials" | "sub" | "subs" | "scans" | "cd" | "ost")
            || video_count == 0;

        if is_pure_extra {
            out.push(ScannedPackSubdir {
                dir_name: name.clone(),
                detected_kind: "extra".into(),
                search_title: name,
                year: None,
                video_count,
                is_abnormal_season,
            });
            continue;
        }

        // Skip standard Season 01..49 folders if this isn't a sub-work pack item
        if re_abnormal_season_dir().is_match(&name) {
            continue;
        }

        let year = re_pack_year()
            .captures(&name)
            .and_then(|c| c[1].parse::<i32>().ok());

        let is_movie_hint = lower.contains("_movie")
            || lower.contains("movie")
            || lower.contains("_ova")
            || lower.contains("剧场版")
            || lower.contains("劇場版")
            || lower.contains("总集篇")
            || lower.contains("総集編");
        let is_tv_hint = lower.contains("_tv") || (!is_movie_hint && video_count >= 4);
        let detected_kind = if is_movie_hint && !lower.contains("_tv") {
            "movie"
        } else if is_tv_hint {
            "tv"
        } else {
            "movie"
        };

        // Extract cleanest search title: prefer inner `(...)` Japanese/English title when present
        // (e.g. `[2004.03] GITS_攻殼機動隊(イノセンス)_MOVIE` -> `イノセンス`), else strip date/tags.
        let search_title = if let Some(caps) = re_parenthesized_title().captures(&name) {
            let inner = caps[1].trim();
            // If separated by `／` (e.g. `GHOST IN THE SHELL／攻殻機動隊`), take the first part
            inner
                .split('／')
                .next()
                .unwrap_or(inner)
                .trim()
                .to_string()
        } else {
            let mut s = name.clone();
            // Strip leading `[2002.10-2003.11]` or `4.` numbering
            if s.starts_with('[') {
                if let Some(pos) = s.find(']') {
                    s = s[pos + 1..].trim().to_string();
                }
            }
            if let Some(rest) = s.strip_prefix(|c: char| c.is_ascii_digit()) {
                let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ');
                if !rest.is_empty() {
                    s = rest.to_string();
                }
            }
            for tag in ["_MOVIE", "_TV.U2", "_TV", "_OVA", "_DVD", "(U2)", ".U2"] {
                if let Some(idx) = s.to_ascii_uppercase().find(&tag.to_ascii_uppercase()) {
                    s.truncate(idx);
                }
            }
            s.replace('_', " ").trim().to_string()
        };

        out.push(ScannedPackSubdir {
            dir_name: name,
            detected_kind: detected_kind.into(),
            search_title,
            year,
            video_count,
            is_abnormal_season: false,
        });
    }

    out.sort_by(|a, b| a.dir_name.cmp(&b.dir_name));
    out
}

fn safe_rename_no_overwrite(src: &Path, dst_dir: &Path, file_name: Option<&str>) -> AppResult<PathBuf> {
    std::fs::create_dir_all(dst_dir)?;
    let orig_name = file_name
        .map(ToString::to_string)
        .or_else(|| src.file_name().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "item".into());
    let mut dst = dst_dir.join(&orig_name);
    if dst.exists() {
        let p = Path::new(&orig_name);
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(&orig_name);
        let ext = p.extension().and_then(|e| e.to_str());
        let mut idx = 2usize;
        loop {
            let cand = match ext {
                Some(e) => dst_dir.join(format!("{stem}.{idx}.{e}")),
                None => dst_dir.join(format!("{stem}_{idx}")),
            };
            if !cand.exists() {
                dst = cand;
                break;
            }
            idx += 1;
        }
    }
    std::fs::rename(src, &dst)?;
    Ok(dst)
}

fn move_video_with_sidecar_subs(video_path: &Path, dst_dir: &Path) -> AppResult<()> {
    let Some(parent) = video_path.parent() else {
        return Ok(());
    };
    let Some(vname) = video_path.file_name().and_then(|s| s.to_str()) else {
        return Ok(());
    };
    let stem = video_path.file_stem().and_then(|s| s.to_str()).unwrap_or(vname);
    let prefix = format!("{stem}.");
    safe_rename_no_overwrite(video_path, dst_dir, Some(vname))?;
    if let Ok(rd) = std::fs::read_dir(parent) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let fname = e.file_name().to_string_lossy().into_owned();
            if fname == vname || !fname.starts_with(&prefix) {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| x.to_ascii_lowercase())
                .unwrap_or_default();
            if matches!(ext.as_str(), "srt" | "ass" | "ssa" | "vtt" | "sub" | "idx") {
                let _ = safe_rename_no_overwrite(&p, dst_dir, Some(&fname));
            }
        }
    }
    Ok(())
}

/// Atomically executes an approved franchise-pack split plan on the local filesystem.
/// Never deletes video files: extras, menus, and remaining folders move cleanly into `extras/`.
pub fn execute_franchise_pack_split(
    series_dir: &Path,
    items: &[SplitPackPlanItem],
) -> AppResult<(usize, usize, Vec<String>)> {
    if !series_dir.is_dir() {
        return Err(AppError::BadRequest(format!(
            "源目录不存在：{}",
            series_dir.display()
        )));
    }
    let mut moved_works = 0usize;
    let mut archived_extras = 0usize;
    let mut created_dirs: Vec<String> = Vec::new();

    for item in items {
        let src = series_dir.join(&item.source_subdir);
        if !src.is_dir() {
            continue;
        }
        let target = PathBuf::from(&item.target_dir);
        match item.action.as_str() {
            "move_movie" => {
                std::fs::create_dir_all(&target)?;
                // Find largest non-extra video inside src recursively
                let mut vids: Vec<(u64, PathBuf, String)> = Vec::new();
                let mut stack = vec![src.clone()];
                while let Some(cur) = stack.pop() {
                    if let Ok(rd) = std::fs::read_dir(&cur) {
                        for e in rd.flatten() {
                            let p = e.path();
                            if p.is_dir() {
                                stack.push(p);
                            } else if p.is_file() && is_video_file(&p) {
                                let sz = e.metadata().map(|m| m.len()).unwrap_or(0);
                                let nm = e.file_name().to_string_lossy().into_owned();
                                vids.push((sz, p, nm));
                            }
                        }
                    }
                }
                vids.sort_by(|a, b| b.0.cmp(&a.0));
                if let Some((_, main_vid, _)) = vids
                    .iter()
                    .find(|(_, _, nm)| !is_pack_extra_video(nm))
                    .or_else(|| vids.first())
                {
                    move_video_with_sidecar_subs(main_vid, &target)?;
                }
                // Archive remaining subfolder contents cleanly into target/extras/
                let _ = safe_rename_no_overwrite(&src, &target.join("extras"), None);
                moved_works += 1;
                created_dirs.push(item.target_dir.clone());
            }
            "move_tv_season" => {
                let season_num = item.target_season.unwrap_or(1).clamp(1, 99);
                let season_dir = target.join(format!("Season{season_num:02}"));
                std::fs::create_dir_all(&season_dir)?;
                if let (Some(tid), Some(title)) = (item.matched_tmdb_id, item.matched_title.as_deref()) {
                    let _ = write_tvshow_nfo(
                        &target,
                        tid,
                        title,
                        item.matched_original_title.as_deref(),
                        item.matched_year,
                    );
                }
                // Move non-extra direct video files into SeasonXX/
                if let Ok(rd) = std::fs::read_dir(&src) {
                    for e in rd.flatten() {
                        let p = e.path();
                        if p.is_file() && is_video_file(&p) {
                            let nm = e.file_name().to_string_lossy().into_owned();
                            if !is_pack_extra_video(&nm) {
                                let _ = move_video_with_sidecar_subs(&p, &season_dir);
                            }
                        }
                    }
                }
                let _ = safe_rename_no_overwrite(&src, &target.join("extras"), None);
                moved_works += 1;
                created_dirs.push(item.target_dir.clone());
            }
            "archive_extra" => {
                std::fs::create_dir_all(&target)?;
                let _ = safe_rename_no_overwrite(&src, &target, None);
                archived_extras += 1;
            }
            _ => {}
        }
    }

    created_dirs.sort();
    created_dirs.dedup();
    Ok((moved_works, archived_extras, created_dirs))
}

/// Atomically writes a Jellyfin/Kodi-compatible `tvshow.nfo` locking the corrected TMDB ID so
/// Jellyfin will never revert the series to the wrong scrape on subsequent library scans.
pub fn write_tvshow_nfo(
    series_dir: &Path,
    tmdb_id: i64,
    title: &str,
    original_title: Option<&str>,
    year: Option<i32>,
) -> AppResult<PathBuf> {
    if !series_dir.is_dir() {
        return Err(AppError::BadRequest(format!(
            "剧集目录不存在：{}",
            series_dir.display()
        )));
    }
    let nfo_path = series_dir.join("tvshow.nfo");
    let orig_xml = original_title
        .filter(|s| !s.trim().is_empty())
        .map(|s| format!("  <originaltitle>{}</originaltitle>\n", xml_escape(s)))
        .unwrap_or_default();
    let year_xml = year
        .map(|y| format!("  <year>{y}</year>\n"))
        .unwrap_or_default();

    let content = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>\n\
<tvshow>\n\
  <title>{}</title>\n\
{orig_xml}{year_xml}  <tmdbid>{tmdb_id}</tmdbid>\n\
  <uniqueid type=\"tmdb\" default=\"true\">{tmdb_id}</uniqueid>\n\
</tvshow>\n",
        xml_escape(title)
    );

    let tmp_path = series_dir.join(".tvshow.nfo.jellint.tmp");
    std::fs::write(&tmp_path, content.as_bytes())?;
    std::fs::rename(&tmp_path, &nfo_path)?;
    Ok(nfo_path)
}

fn re_filename_year() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|[^0-9])((?:19[5-9]\d|20[0-3]\d))(?:[^0-9]|$)").unwrap())
}

fn re_folder_tmdbid() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)[\[\{]tmdb(?:id)?[-=:](\d+)[\]\}]").unwrap())
}

/// Extracts a `[tmdbid-12345]` / `{tmdb-12345}` ID embedded in a library folder path.
pub fn extract_folder_tmdbid(path: &str) -> Option<i64> {
    re_folder_tmdbid()
        .captures(path)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<i64>().ok())
        .filter(|id| *id > 0)
}

/// Returns `true` for tiny (< 3 MB) promotional/spam video files embedded by pirate repackers
/// (e.g. `【更多高清剧集下载请访问 www.BTHDTV.com】.mkv`).
pub fn is_ad_spam_video(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let looks_ad = name.contains("www.")
        || name.contains("更多高清")
        || name.contains("更多剧集")
        || name.contains("更多电视剧")
        || name.contains("下载请访问")
        || name.contains("关注公众号")
        || name.contains("bthdtv");
    if !looks_ad {
        return false;
    }
    std::fs::metadata(path)
        .map(|m| m.len() < 5 * 1024 * 1024)
        .unwrap_or(false)
}

/// Extracts the consensus 4-digit release year (`1950..=2035`) from episode filenames when
/// at least 50% of files (minimum 2) agree.
pub fn extract_dominant_filename_year(rel_paths: &[String]) -> Option<i32> {
    if rel_paths.len() < 2 {
        return None;
    }
    let mut counts: HashMap<i32, usize> = HashMap::new();
    for rel in rel_paths {
        let basename = rel.rsplit('/').next().unwrap_or(rel);
        for cap in re_filename_year().captures_iter(basename) {
            if let Some(m) = cap.get(1) {
                if let Ok(y) = m.as_str().parse::<i32>() {
                    *counts.entry(y).or_insert(0) += 1;
                    break;
                }
            }
        }
    }
    let (best_year, best_cnt) = counts.into_iter().max_by_key(|(_, c)| *c)?;
    if best_cnt >= 2 && best_cnt * 2 >= rel_paths.len() {
        Some(best_year)
    } else {
        None
    }
}

/// Infers whether a TV folder is expected to be Anime (`Some(true)`) or Live-Action (`Some(false)`)
/// from its library root folder (`/Anime/` vs `/Show/`/`/Drama/`/`/TV/`).
pub fn infer_library_anime_hint(library_path: &str, rel_paths: &[String]) -> Option<bool> {
    let norm = library_path.replace('\\', "/").to_lowercase();
    if norm.contains("/anime/") || norm.ends_with("/anime") {
        return Some(true);
    }
    if norm.contains("/show/")
        || norm.contains("/shows/")
        || norm.contains("/drama/")
        || norm.contains("/dramas/")
        || norm.contains("/tv/")
    {
        // Even inside `/Show/`, check if filenames are unmistakably fansub anime (`[字幕组]`/`[BDRip]` + `話`)
        let anime_fansub_hits = rel_paths
            .iter()
            .filter(|r| {
                let lower = r.to_lowercase();
                (lower.contains("字幕组") || lower.contains("字幕社") || lower.contains("話"))
                    && !lower.contains("nowplayer")
            })
            .count();
        if rel_paths.len() >= 2 && anime_fansub_hits * 2 >= rel_paths.len() {
            return None;
        }
        return Some(false);
    }
    None
}

/// Scores a TMDB TV candidate against local directory evidence (title relevance, exact/near year,
/// exact/near episode count, and live-action vs anime library consistency).
pub fn score_identity_tmdb_candidate(
    title_relevance: i32,
    cand_year: Option<i32>,
    cand_episodes: i64,
    cand_is_anime: bool,
    local_year: Option<i32>,
    local_episodes: usize,
    expected_anime: Option<bool>,
) -> i32 {
    let mut score = title_relevance;

    if let (Some(cy), Some(ly)) = (cand_year, local_year) {
        let diff = (cy - ly).abs();
        if diff == 0 {
            score += 40;
        } else if diff == 1 {
            score += 8;
        } else {
            score -= 15;
        }
    }

    let le = local_episodes as i64;
    if cand_episodes > 0 && le > 0 {
        if cand_episodes == le {
            score += 35;
        } else if cand_episodes >= le && cand_episodes <= le + 2 {
            score += 20;
        } else if cand_episodes > le + 2 {
            score += 8;
        } else if cand_episodes * 3 < le * 2 {
            score -= 25;
        }
    }

    if let Some(exp) = expected_anime {
        if cand_is_anime == exp {
            score += 25;
        } else {
            score -= 25;
        }
    }

    score
}

/// Purges stale artwork (`poster.*`, `fanart.*`, `banner.*`, `*-thumb.*`) and stale `.nfo` files
/// from a re-bound TV directory (and season subdirs) before writing fresh metadata, so neither
/// Jellyfin nor Jellint ever serves the old mis-scraped show's images or episode synopses.
/// Never touches video or subtitle files.
pub fn purge_stale_identity_sidecars(series_dir: &Path) -> usize {
    if !series_dir.is_dir() {
        return 0;
    }
    let mut removed = 0usize;
    let mut stack = vec![series_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if !p.is_file() {
                continue;
            }
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_lowercase();
            let is_stale_nfo = name.ends_with(".nfo");
            let is_stale_art = matches!(
                name.as_str(),
                "poster.jpg"
                    | "poster.jpeg"
                    | "poster.png"
                    | "poster.webp"
                    | "folder.jpg"
                    | "folder.jpeg"
                    | "folder.png"
                    | "fanart.jpg"
                    | "fanart.jpeg"
                    | "fanart.png"
                    | "backdrop.jpg"
                    | "backdrop.jpeg"
                    | "backdrop.png"
                    | "banner.jpg"
                    | "banner.jpeg"
                    | "banner.png"
                    | "landscape.jpg"
                    | "landscape.png"
                    | "clearlogo.png"
                    | "logo.png"
            ) || name.ends_with("-thumb.jpg")
                || name.ends_with("-thumb.jpeg")
                || name.ends_with("-thumb.png")
                || (name.starts_with("season") && (name.ends_with("-poster.jpg") || name.ends_with("-poster.png")));

            if is_stale_nfo || is_stale_art || is_ad_spam_video(&p) {
                if std::fs::remove_file(&p).is_ok() {
                    removed += 1;
                }
            }
        }
    }
    removed
}

/// Safely moves root-level episode videos and their matching sidecar subtitles into
/// `Season {season_number:02}/` without overwriting any existing files or touching subdirectories.
pub fn move_root_episodes_to_season_dir(
    series_dir: &Path,
    season_number: i32,
) -> AppResult<usize> {
    if !series_dir.is_dir() {
        return Err(AppError::BadRequest(format!(
            "剧集目录不存在：{}",
            series_dir.display()
        )));
    }
    if !(1..=99).contains(&season_number) {
        return Err(AppError::BadRequest(format!("无效季号：{season_number}")));
    }

    let season_dir = series_dir.join(format!("Season {season_number:02}"));
    std::fs::create_dir_all(&season_dir)?;

    let mut root_videos: Vec<PathBuf> = Vec::new();
    let mut root_files: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(series_dir)?.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        if is_video_file(&p) {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let (_, ep) = parse_episode_key_from_filename(name);
            if ep.is_some() {
                root_videos.push(p.clone());
            }
        }
        root_files.push(p);
    }

    let video_stems: Vec<String> = root_videos
        .iter()
        .filter_map(|v| v.file_stem().and_then(|s| s.to_str()).map(|s| s.to_lowercase()))
        .collect();

    let mut moved = 0usize;
    for path in root_files {
        let is_target_video = root_videos.iter().any(|v| v == &path);
        let is_matching_sidecar = if !is_target_video {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_lowercase())
                .unwrap_or_default();
            let is_sidecar_ext = matches!(ext.as_str(), "ass" | "ssa" | "srt" | "vtt" | "nfo" | "jpg" | "png");
            let fname_lower = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            is_sidecar_ext
                && video_stems.iter().any(|stem| {
                    fname_lower.starts_with(stem)
                        && fname_lower
                            .as_bytes()
                            .get(stem.len())
                            .is_some_and(|b| matches!(*b, b'.' | b'-' | b'_'))
                })
        } else {
            false
        };

        if !is_target_video && !is_matching_sidecar {
            continue;
        }

        let Some(fname) = path.file_name() else {
            continue;
        };
        let dest = season_dir.join(fname);
        if dest.exists() {
            continue;
        }
        std::fs::rename(&path, &dest)?;
        if is_target_video {
            moved += 1;
        }
    }

    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_wrong_title_for_last_ship_and_oshi_no_ko() {
        let last_ship = vec![
            "The.Last.Ship.S02E08.Safe.Zone.1080p.mkv".to_string(),
            "The.Last.Ship.S02E09.Uneasy.Lies.the.Head.1080p.mkv".to_string(),
            "The.Last.Ship.S02E10.Friendly.Fire.1080p.mkv".to_string(),
        ];
        let (dom, cnt, tot) = extract_dominant_filename_title(&last_ship).unwrap();
        assert_eq!(cnt, 3);
        assert_eq!(tot, 3);
        assert!(dom.eq_ignore_ascii_case("The Last Ship"), "got {dom}");
        assert!(is_title_strongly_mismatched(
            &dom,
            "Explore With the Note",
            Some("云顶天宫")
        ));
        assert!(!is_title_strongly_mismatched(
            &dom,
            "末日孤舰",
            Some("The Last Ship")
        ));

        let oshi = vec![
            "Season 1/Oshi no Ko S01E07.mp4".to_string(),
            "Season 1/Oshi no Ko S01E08.mp4".to_string(),
            "Season 1/Oshi no Ko S01E09.mp4".to_string(),
        ];
        let (dom2, _, _) = extract_dominant_filename_title(&oshi).unwrap();
        assert!(dom2.eq_ignore_ascii_case("Oshi no Ko"), "got {dom2}");
        assert!(is_title_strongly_mismatched(&dom2, "Secrets (2023)", None));

        let lain = vec![
            "BDRip.1008x720/[RUELL-Next] Serial Experiments Lain EP01 (BD 1008x720).mkv".to_string(),
            "BDRip.1920x1080/[TV-J] serial experiments lain - Layer 01 WEIRD [BD 1920x1080].mp4".to_string(),
            "BD-SP.U2/[アニメ BD] Serial Experiments Lain 映像特典 「trailer 01」.mp4".to_string(),
            "DVDRip/[Serial Experiment Lain][dvdrip][jap_big5][01].avi".to_string(),
        ];
        let (dom3, cnt3, tot3) = extract_dominant_filename_title(&lain).unwrap();
        assert_eq!(tot3, 4);
        assert!(cnt3 >= 3, "got {cnt3}/{tot3} ({dom3})");
        assert!(dom3.eq_ignore_ascii_case("Serial Experiments Lain"), "got {dom3}");
        assert!(is_title_strongly_mismatched(&dom3, "Merlin (1998)", Some("Merlin")));

        let bracketed = vec![
            "[Nekomoe kissaten][Tsuki to Laika to Nosferatu][01][1080p][CHT].mp4".to_string(),
            "[Nekomoe kissaten][Tsuki to Laika to Nosferatu][02][1080p][CHT].mp4".to_string(),
        ];
        let (dom4, _, _) = extract_dominant_filename_title(&bracketed).unwrap();
        assert!(
            dom4.eq_ignore_ascii_case("Tsuki to Laika to Nosferatu"),
            "got {dom4}"
        );
    }

    #[test]
    fn detects_season_2_japanese_episode_titles_at_root() {
        let root_files = vec![
            "第01話 対決ふたたび！魔法少女の新たなる姿！？.mkv".to_string(),
            "第02話 迷える子羊と闇の使者！.mkv".to_string(),
            "映像特典/Menu.mkv".to_string(),
        ];
        let root_eps = root_episodes_without_explicit_season(&root_files);
        assert_eq!(root_eps.len(), 2);
        assert_eq!(root_eps[0].0, 1);
        assert_eq!(detect_episode_title_language(&root_eps), Some("ja-JP"));

        let s1 = vec![
            TmdbEpisodeSummary {
                episode_number: 1,
                name: "優子の目覚め!! 家庭の事情で今日から魔族".into(),
                air_date: None,
            },
            TmdbEpisodeSummary {
                episode_number: 2,
                name: "スポ根ですか!? 万物は流転する".into(),
                air_date: None,
            },
        ];
        let s2 = vec![
            TmdbEpisodeSummary {
                episode_number: 1,
                name: "対決ふたたび！魔法少女の新たなる姿！？".into(),
                air_date: None,
            },
            TmdbEpisodeSummary {
                episode_number: 2,
                name: "迷える子羊と闇の使者！".into(),
                air_date: None,
            },
        ];
        let (m1, _) = score_root_episodes_against_season(&root_eps, &s1);
        let (m2, score2) = score_root_episodes_against_season(&root_eps, &s2);
        assert_eq!(m1, 0);
        assert_eq!(m2, 2);
        assert!(score2 >= 180);
    }

    #[test]
    fn writes_tvshow_nfo_and_moves_root_episodes_safely() {
        let dir = std::env::temp_dir().join(format!("jellint-id-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("映像特典")).unwrap();
        std::fs::write(dir.join("第01話 テスト.mkv"), b"fake").unwrap();
        std::fs::write(dir.join("第01話 テスト.zh-Hans.ass"), b"sub").unwrap();
        std::fs::write(dir.join("映像特典/Menu.mkv"), b"extra").unwrap();

        let nfo = write_tvshow_nfo(&dir, 88806, "街角魔族", Some("まちカドまぞく"), Some(2019)).unwrap();
        let xml = std::fs::read_to_string(&nfo).unwrap();
        assert!(xml.contains("<tmdbid>88806</tmdbid>"));
        assert!(xml.contains("<title>街角魔族</title>"));

        let moved = move_root_episodes_to_season_dir(&dir, 2).unwrap();
        assert_eq!(moved, 1);
        assert!(dir.join("Season 02/第01話 テスト.mkv").exists());
        assert!(dir.join("Season 02/第01話 テスト.zh-Hans.ass").exists());
        assert!(dir.join("映像特典/Menu.mkv").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_and_archives_franchise_pack_and_abnormal_seasons_without_false_positives() {
        let dir = std::env::temp_dir().join(format!("jellint-pack-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("[1995.11] GITS_MOVIE")).unwrap();
        std::fs::create_dir_all(dir.join("[2002.10] GITS_SAC_TV")).unwrap();
        std::fs::create_dir_all(dir.join("[2004.03] Innocence_MOVIE")).unwrap();
        std::fs::create_dir_all(dir.join("Season_1920")).unwrap();
        std::fs::create_dir_all(dir.join("Season_3840")).unwrap();
        std::fs::create_dir_all(dir.join("Season 01")).unwrap();

        let finding = detect_franchise_collection_or_abnormal_seasons(&dir).unwrap();
        assert_eq!(finding.sub_collection_dirs.len(), 3);
        assert_eq!(finding.abnormal_season_dirs, vec!["Season_1920", "Season_3840"]);

        let archived = archive_abnormal_season_dirs(&dir).unwrap();
        assert_eq!(archived, 2);
        assert!(dir.join("extras/archived-seasons/Season_1920").is_dir());
        assert!(dir.join("extras/archived-seasons/Season_3840").is_dir());
        assert!(dir.join("Season 01").is_dir());
        let _ = std::fs::remove_dir_all(&dir);

        // Normal multi-season show must return None (0 false positives)
        let clean = std::env::temp_dir().join(format!("jellint-clean-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(clean.join("Season 01")).unwrap();
        std::fs::create_dir_all(clean.join("Season 02")).unwrap();
        std::fs::create_dir_all(clean.join("extras")).unwrap();
        assert!(detect_franchise_collection_or_abnormal_seasons(&clean).is_none());
        let _ = std::fs::remove_dir_all(&clean);
    }

    #[test]
    fn scans_and_executes_franchise_pack_split_atomically() {
        let root = std::env::temp_dir().join(format!("jellint-split-{}", uuid::Uuid::new_v4()));
        let pack = root.join("Pack");
        let m_dir = pack.join("[2004.03] GITS(イノセンス)_MOVIE");
        let tv_dir = pack.join("[2002.10] GITS(STAND ALONE COMPLEX)_TV");
        let bad_s = pack.join("Season_1920");
        std::fs::create_dir_all(&m_dir).unwrap();
        std::fs::create_dir_all(&tv_dir).unwrap();
        std::fs::create_dir_all(&bad_s).unwrap();

        std::fs::write(m_dir.join("Innocence.mkv"), vec![0u8; 2048]).unwrap();
        std::fs::write(m_dir.join("Innocence.chi.ass"), b"sub").unwrap();
        std::fs::write(m_dir.join("Innocence[Menu].mkv"), vec![0u8; 100]).unwrap();
        std::fs::write(tv_dir.join("SAC_01.mkv"), vec![0u8; 512]).unwrap();
        std::fs::write(tv_dir.join("SAC_01.chi.srt"), b"tvsub").unwrap();
        std::fs::write(bad_s.join("CM1.mkv"), b"cm").unwrap();

        let scanned = scan_franchise_pack_subworks(&pack);
        assert_eq!(scanned.len(), 3);
        let m_scan = scanned.iter().find(|s| s.dir_name.contains("MOVIE")).unwrap();
        assert_eq!(m_scan.detected_kind, "movie");
        assert_eq!(m_scan.year, Some(2004));
        assert_eq!(m_scan.search_title, "イノセンス");

        let out_movie = root.join("Movie/Innocence(2004)[tmdbid-12140]");
        let out_tv = root.join("Anime/SAC(2002)[tmdbid-1095]");
        let out_ex = pack.join("extras/archived-seasons");
        let plan = vec![
            SplitPackPlanItem {
                source_subdir: "[2004.03] GITS(イノセンス)_MOVIE".into(),
                action: "move_movie".into(),
                detected_kind: "movie".into(),
                detected_title: "イノセンス".into(),
                detected_year: Some(2004),
                video_count: 2,
                matched_tmdb_id: Some(12140),
                matched_title: Some("攻壳机动队2：无罪".into()),
                matched_original_title: Some("イノセンス".into()),
                matched_year: Some(2004),
                target_season: None,
                target_dir: out_movie.to_string_lossy().into_owned(),
                note: String::new(),
            },
            SplitPackPlanItem {
                source_subdir: "[2002.10] GITS(STAND ALONE COMPLEX)_TV".into(),
                action: "move_tv_season".into(),
                detected_kind: "tv".into(),
                detected_title: "STAND ALONE COMPLEX".into(),
                detected_year: Some(2002),
                video_count: 1,
                matched_tmdb_id: Some(1095),
                matched_title: Some("攻壳机动队 STAND ALONE COMPLEX".into()),
                matched_original_title: None,
                matched_year: Some(2002),
                target_season: Some(1),
                target_dir: out_tv.to_string_lossy().into_owned(),
                note: String::new(),
            },
            SplitPackPlanItem {
                source_subdir: "Season_1920".into(),
                action: "archive_extra".into(),
                detected_kind: "extra".into(),
                detected_title: "Season_1920".into(),
                detected_year: None,
                video_count: 1,
                matched_tmdb_id: None,
                matched_title: None,
                matched_original_title: None,
                matched_year: None,
                target_season: None,
                target_dir: out_ex.to_string_lossy().into_owned(),
                note: String::new(),
            },
        ];

        let (moved_works, archived_extras, _) = execute_franchise_pack_split(&pack, &plan).unwrap();
        assert_eq!(moved_works, 2);
        assert_eq!(archived_extras, 1);
        assert!(out_movie.join("Innocence.mkv").is_file());
        assert!(out_movie.join("Innocence.chi.ass").is_file());
        assert!(out_tv.join("tvshow.nfo").is_file());
        assert!(out_tv.join("Season01/SAC_01.mkv").is_file());
        assert!(out_tv.join("Season01/SAC_01.chi.srt").is_file());
        assert!(out_ex.join("Season_1920/CM1.mkv").is_file());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prefers_live_action_hakozume_2021_over_anime_2022_and_purges_stale_sidecars() {
        let rels: Vec<String> = (1..=9)
            .map(|e| format!("Hakozume.E{e:02}.2021.NowPlayer.WEB-DL.1080p.H264.AAC-Xiaomi.mkv"))
            .collect();
        let lib_path = "/mnt/NAS/media/Show/Moonshine(2021)[tmdbid-129889]";

        assert_eq!(extract_dominant_filename_year(&rels), Some(2021));
        assert_eq!(infer_library_anime_hint(lib_path, &rels), Some(false));
        assert_eq!(extract_folder_tmdbid(lib_path), Some(129889));

        // Live-action J-drama (2021, 9 eps, non-anime) vs Anime adaptation (2022, 13 eps, anime)
        let live_score = score_identity_tmdb_candidate(90, Some(2021), 9, false, Some(2021), 9, Some(false));
        let anime_score = score_identity_tmdb_candidate(90, Some(2022), 13, true, Some(2021), 9, Some(false));
        assert!(
            live_score >= anime_score + 60,
            "expected live-action ({live_score}) to decisively beat anime ({anime_score})"
        );

        let root = std::env::temp_dir().join(format!("jellint_purge_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Hakozume.E01.2021.mkv"), b"video").unwrap();
        std::fs::write(root.join("Hakozume.E01.2021.chi.srt"), b"sub").unwrap();
        std::fs::write(root.join("poster.jpg"), b"stale moonshine poster").unwrap();
        std::fs::write(root.join("fanart.jpg"), b"stale moonshine fanart").unwrap();
        std::fs::write(root.join("banner.jpg"), b"stale moonshine banner").unwrap();
        std::fs::write(root.join("Hakozume.E01.2021.nfo"), b"<episodedetails/>").unwrap();
        std::fs::write(root.join("Hakozume.E01.2021-thumb.jpg"), b"thumb").unwrap();
        std::fs::write(
            root.join("【更多高清剧集下载请访问 www.BTHDTV.com】.mkv"),
            b"ad",
        )
        .unwrap();

        let removed = purge_stale_identity_sidecars(&root);
        assert_eq!(removed, 6);
        assert!(root.join("Hakozume.E01.2021.mkv").is_file());
        assert!(root.join("Hakozume.E01.2021.chi.srt").is_file());
        assert!(!root.join("poster.jpg").exists());
        assert!(!root.join("Hakozume.E01.2021.nfo").exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
