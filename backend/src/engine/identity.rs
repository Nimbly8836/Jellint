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
}
