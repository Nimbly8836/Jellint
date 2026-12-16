use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use async_trait::async_trait;
use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;

use crate::domain::SubtitleSettings;
use crate::engine::ass_cleaner::{clean_ass_dialogues, DialogueCue};
use crate::engine::llm_guard;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleSource {
    Embedded,
    External,
    Llm,
    Missing,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SubtitleCandidate {
    pub id: String,
    pub provider: String,
    pub language: String,
    pub filename: String,
    pub download_url: String,
    pub score: i32,
    #[serde(default)]
    pub rejected: bool,
    #[serde(default)]
    pub rejection_reason: Option<String>,
    #[serde(default)]
    pub rejection_source: Option<String>,
}

/// Stable deterministic key for persisting subtitle verification rejections across searches
/// (immune to volatile download URL tokens/cookies).
pub fn canonical_subtitle_rejection_key(provider: &str, id: &str, download_url: &str) -> String {
    let prov = provider.trim().to_ascii_lowercase();
    let trimmed_id = id.trim();
    if !trimmed_id.is_empty() && !trimmed_id.starts_with("http") {
        format!("{prov}:{trimmed_id}")
    } else {
        let base_url = download_url.split('?').next().unwrap_or(download_url).trim();
        format!("{prov}:{base_url}")
    }
}

#[derive(Debug, Clone)]
pub struct SubtitleSearchQuery {
    pub tmdb_id: Option<i64>,
    pub imdb_id: Option<String>,
    pub media_type: Option<String>, // "movie" | "tv"
    pub title: String,
    pub alt_titles: Vec<String>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub languages: Vec<String>,
}

fn is_latin_title(s: &str) -> bool {
    let latin = s.chars().filter(|c| c.is_ascii_alphabetic()).count();
    let non_ascii = s
        .chars()
        .filter(|c| !c.is_ascii() && c.is_alphanumeric())
        .count();
    latin >= 3 && latin >= non_ascii * 2
}

impl SubtitleSearchQuery {
    /// Returns all unique non-empty title variants (`title` + `alt_titles`).
    pub fn all_titles(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for raw in std::iter::once(self.title.as_str())
            .chain(self.alt_titles.iter().map(String::as_str))
        {
            let t = raw.trim();
            if !t.is_empty() && !out.iter().any(|existing| existing.eq_ignore_ascii_case(t)) {
                out.push(t);
            }
        }
        out
    }

    /// Returns English/Latin-script titles first (ideal for English search and Western/anime-torrent
    /// providers such as SubDL, OpenSubtitles, AnimeTosho), falling back to remaining titles.
    pub fn english_titles(&self) -> Vec<&str> {
        let mut latin: Vec<&str> = Vec::new();
        let mut others: Vec<&str> = Vec::new();
        for t in self.all_titles() {
            if is_latin_title(t) {
                latin.push(t);
            } else {
                others.push(t);
            }
        }
        latin.extend(others);
        latin
    }

    /// Returns Chinese (CJK non-Kana) titles first, then English/Latin, then Japanese Kana/other.
    pub fn chinese_first_titles(&self) -> Vec<&str> {
        let mut titles = self.all_titles();
        titles.sort_by_key(|t| {
            if is_probably_cjk_title(t) && !is_probably_kana_only_jp(t) {
                0u8
            } else if is_latin_title(t) {
                1u8
            } else {
                2u8
            }
        });
        titles
    }

    /// Best English/Latin title if available, otherwise `self.title`.
    pub fn preferred_english_title(&self) -> &str {
        self.english_titles()
            .into_iter()
            .next()
            .unwrap_or(self.title.as_str())
    }

    /// Best relevance score of `candidate_text` against ALL known multilingual titles.
    pub fn best_title_relevance(&self, candidate_text: &str) -> i32 {
        self.all_titles()
            .into_iter()
            .map(|t| score_title_relevance(candidate_text, t))
            .max()
            .unwrap_or(0)
    }

    /// True when the search explicitly targets English-only (`lang=en`).
    pub fn is_english_only(&self) -> bool {
        let (want_zh, want_en) = query_wants_languages(&self.languages);
        !want_zh && want_en
    }
}

/// Built-in subtitle provider interface (replaces external Bazarr).
#[async_trait]
pub trait SubtitleProvider: Send + Sync {
    fn name(&self) -> &'static str;
    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>>;
    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>>;
}

// ---------------------------------------------------------------------------
// Smart Archive & Subtitle Normalization Helpers
// ---------------------------------------------------------------------------

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn query_wants_languages(languages: &[String]) -> (bool, bool) {
    if languages.is_empty() {
        return (true, false);
    }
    let want_zh = languages.iter().any(|l| {
        let lo = l.to_lowercase();
        lo.starts_with("zh") || lo.contains("chi") || lo.contains("cn") || lo.contains("tw")
    });
    let want_en = languages.iter().any(|l| {
        let lo = l.to_lowercase();
        lo == "en" || lo.starts_with("en-") || lo == "eng" || lo == "english"
    });
    if !want_zh && !want_en {
        (true, false)
    } else {
        (want_zh, want_en)
    }
}

fn is_english_tsukihime_lang(lang: &str) -> bool {
    let l = lang.trim().to_lowercase();
    l == "en" || l == "eng" || l.starts_with("en-") || l.contains("english")
}

#[derive(Debug, Clone)]
pub struct ExtractedSubtitleFile {
    pub filename: String,
    pub ext: String,
    pub bytes: Vec<u8>,
    pub score: i32,
}

fn score_subtitle_entry_with_lang(
    name: &str,
    preferred_episode: Option<i32>,
    prefer_english: bool,
) -> Option<(i32, &'static str)> {
    // Skip macOS archive junk (__MACOSX/._foo.srt)
    let normalized = name.replace('\\', "/");
    let lower = normalized.to_lowercase();
    if lower.contains("__macosx/") {
        return None;
    }
    let basename = lower.rsplit('/').next().unwrap_or(&lower);
    if basename.starts_with("._") {
        return None;
    }

    let ext = if lower.ends_with(".ass") {
        "ass"
    } else if lower.ends_with(".ssa") {
        "ssa"
    } else if lower.ends_with(".srt") {
        "srt"
    } else if lower.ends_with(".vtt") {
        "vtt"
    } else {
        return None;
    };

    let mut score = 0i32;
    if ext == "ass" {
        score += 20;
    } else if ext == "srt" {
        score += 10;
    }

    let is_chs = lower.contains("chs")
        || lower.contains("zh-hans")
        || lower.contains(".sc.")
        || lower.contains("_sc.")
        || lower.contains("简");
    let is_cht = lower.contains("cht")
        || lower.contains("zh-hant")
        || lower.contains(".tc.")
        || lower.contains("_tc.")
        || lower.contains("繁");
    let is_zh = is_chs || is_cht || lower.contains("zh") || lower.contains("chi") || lower.contains("中");
    let is_en = lower.contains(".eng")
        || lower.contains("_eng")
        || lower.contains("-eng")
        || lower.contains(".en.")
        || lower.contains("_en.")
        || lower.contains("-en.")
        || lower.contains("english");

    if prefer_english {
        if is_en {
            score += 50;
        } else if !is_zh {
            score += 15;
        } else {
            score += 5;
        }
    } else {
        if is_chs {
            score += 50;
        } else if is_cht {
            score += 35;
        } else if is_zh {
            score += 30;
        }
        if lower.contains("双语") || lower.contains("bilingual") || lower.contains("简英") {
            score += 15;
        }
    }

    if lower.contains("signs") || lower.contains("songs") || lower.contains("commentary") {
        score -= 25;
    }
    if lower.contains("forced") || lower.contains(".sdh") || lower.contains("sdh.") {
        score -= 10;
    }

    if let Some(ep) = preferred_episode {
        let ep2 = format!("{ep:02}");
        if lower.contains(&format!("e{ep2}"))
            || lower.contains(&format!("[{ep2}]"))
            || lower.contains(&format!(" {ep2} "))
        {
            score += 80;
        }
    }
    Some((score, ext))
}

fn score_subtitle_entry(name: &str, preferred_episode: Option<i32>) -> Option<(i32, &'static str)> {
    score_subtitle_entry_with_lang(name, preferred_episode, false)
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursive(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

fn extract_external_archive(
    raw: &[u8],
    archive_ext: &str,
    preferred_episode: Option<i32>,
) -> AppResult<(String, Vec<u8>)> {
    let work_dir = std::env::temp_dir().join(format!("jellint-sub-{}", uuid::Uuid::new_v4()));
    let out_dir = work_dir.join("out");
    std::fs::create_dir_all(&out_dir)?;
    let _guard = TempDirGuard(work_dir.clone());

    let archive_path = work_dir.join(format!("archive.{archive_ext}"));
    std::fs::write(&archive_path, raw)?;

    // Try 7z first (best RAR4/RAR5/7z/gzip support), fall back to bsdtar
    let extracted = Command::new("7z")
        .arg("x")
        .arg("-y")
        .arg("-bd")
        .arg(format!("-o{}", out_dir.display()))
        .arg(&archive_path)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
        || Command::new("bsdtar")
            .arg("-xf")
            .arg(&archive_path)
            .arg("-C")
            .arg(&out_dir)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);

    if !extracted {
        return Err(AppError::Upstream(format!(
            "无法解压 .{archive_ext} 字幕压缩包（请确认本机已安装 7z 或 bsdtar）"
        )));
    }

    let mut files = Vec::new();
    collect_files_recursive(&out_dir, &mut files);

    let mut best: Option<(i32, String, Vec<u8>)> = None;
    for path in &files {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let Some((score, ext)) = score_subtitle_entry(name, preferred_episode) else {
            continue;
        };
        if let Ok(bytes) = std::fs::read(path) {
            if !bytes.is_empty() {
                let replace = best.as_ref().map(|(s, _, _)| score > *s).unwrap_or(true);
                if replace {
                    best = Some((score, ext.to_string(), bytes));
                }
            }
        }
    }

    if let Some((_, ext, bytes)) = best {
        return Ok((ext, bytes));
    }

    // Handle single-file gzip (e.g. `.ass.gz`) where extracted filename lacks extension
    if files.len() == 1 {
        if let Ok(bytes) = std::fs::read(&files[0]) {
            if let Ok(text) = std::str::from_utf8(&bytes[..bytes.len().min(512)]) {
                if text.contains("[Script Info]") {
                    return Ok(("ass".to_string(), bytes));
                }
                if text.contains("-->") {
                    return Ok(("srt".to_string(), bytes));
                }
            }
        }
    }

    Err(AppError::Upstream(format!(
        ".{archive_ext} 压缩包中未找到 .ass / .srt 字幕文件"
    )))
}

/// If `raw` is a ZIP / RAR / 7z / GZIP archive, extracts the highest-scoring Chinese/matching
/// `.ass`/`.srt` file. Otherwise returns the raw subtitle bytes along with its detected extension.
pub fn extract_best_subtitle(
    raw: &[u8],
    fallback_filename: &str,
    preferred_episode: Option<i32>,
) -> AppResult<(String, Vec<u8>)> {
    // ZIP magic header: PK\x03\x04
    if raw.len() >= 4 && &raw[..4] == b"PK\x03\x04" {
        let reader = Cursor::new(raw);
        let mut archive = zip::ZipArchive::new(reader)
            .map_err(|e| AppError::Upstream(format!("failed to read subtitle ZIP archive: {e}")))?;

        let mut best: Option<(i32, String, Vec<u8>)> = None;

        for idx in 0..archive.len() {
            let Ok(mut entry) = archive.by_index(idx) else {
                continue;
            };
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_string();
            let Some((score, ext)) = score_subtitle_entry(&name, preferred_episode) else {
                continue;
            };

            let mut buf = Vec::new();
            if entry.read_to_end(&mut buf).is_ok() && !buf.is_empty() {
                let replace = best.as_ref().map(|(s, _, _)| score > *s).unwrap_or(true);
                if replace {
                    best = Some((score, ext.to_string(), buf));
                }
            }
        }

        if let Some((_, ext, bytes)) = best {
            return Ok((ext, bytes));
        }
        return Err(AppError::Upstream(
            "ZIP 压缩包中未找到 .ass / .srt 字幕文件".to_string(),
        ));
    }

    // RAR4 / RAR5 magic header: "Rar!\x1a\x07"
    if raw.len() >= 6 && &raw[..6] == b"Rar!\x1a\x07" {
        return extract_external_archive(raw, "rar", preferred_episode);
    }

    // 7z magic header: 37 7A BC AF 27 1C
    if raw.len() >= 6 && &raw[..6] == b"7z\xbc\xaf\x27\x1c" {
        return extract_external_archive(raw, "7z", preferred_episode);
    }

    // GZIP magic header: 1F 8B (e.g. .ass.gz / .srt.gz / .tar.gz)
    if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        return extract_external_archive(raw, "gz", preferred_episode);
    }

    // XZ magic header: FD 37 7A 58 5A 00 (used by TsukiHime & AnimeTosho attachments)
    if raw.len() >= 6 && &raw[..6] == b"\xfd7zXZ\x00" {
        if let Some(decompressed) = run_piped_command("xz", &["-dc"], raw) {
            let ext = sniff_subtitle_ext(&decompressed, fallback_filename);
            return Ok((ext.to_string(), decompressed));
        }
        return extract_external_archive(raw, "xz", preferred_episode);
    }

    let ext = sniff_subtitle_ext(raw, fallback_filename);
    Ok((ext.to_string(), raw.to_vec()))
}

fn extract_all_from_external_archive(
    raw: &[u8],
    archive_ext: &str,
    prefer_english: bool,
) -> AppResult<Vec<ExtractedSubtitleFile>> {
    let work_dir = std::env::temp_dir().join(format!("jellint-sub-{}", uuid::Uuid::new_v4()));
    let out_dir = work_dir.join("out");
    std::fs::create_dir_all(&out_dir)?;
    let _guard = TempDirGuard(work_dir.clone());

    let archive_path = work_dir.join(format!("archive.{archive_ext}"));
    std::fs::write(&archive_path, raw)?;

    let extracted = Command::new("7z")
        .arg("x")
        .arg("-y")
        .arg("-bd")
        .arg(format!("-o{}", out_dir.display()))
        .arg(&archive_path)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
        || Command::new("bsdtar")
            .arg("-xf")
            .arg(&archive_path)
            .arg("-C")
            .arg(&out_dir)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);

    if !extracted {
        return Err(AppError::Upstream(format!(
            "无法解压 .{archive_ext} 字幕压缩包（请确认本机已安装 7z 或 bsdtar）"
        )));
    }

    let mut files = Vec::new();
    collect_files_recursive(&out_dir, &mut files);

    let mut results = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(&out_dir)
            .unwrap_or(path)
            .to_string_lossy()
            .to_string();
        let Some((score, ext)) = score_subtitle_entry_with_lang(&rel, None, prefer_english) else {
            continue;
        };
        if let Ok(bytes) = std::fs::read(path) {
            if !bytes.is_empty() {
                results.push(ExtractedSubtitleFile {
                    filename: rel,
                    ext: ext.to_string(),
                    bytes,
                    score,
                });
            }
        }
    }

    if !results.is_empty() {
        results.sort_by(|a, b| b.score.cmp(&a.score));
        return Ok(results);
    }

    if files.len() == 1 {
        if let Ok(bytes) = std::fs::read(&files[0]) {
            if let Ok(text) = std::str::from_utf8(&bytes[..bytes.len().min(512)]) {
                let ext = if text.contains("[Script Info]") {
                    Some("ass")
                } else if text.contains("-->") {
                    Some("srt")
                } else {
                    None
                };
                if let Some(ext) = ext {
                    let filename = files[0]
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("subtitle")
                        .to_string();
                    return Ok(vec![ExtractedSubtitleFile {
                        filename,
                        ext: ext.to_string(),
                        bytes,
                        score: 10,
                    }]);
                }
            }
        }
    }

    Err(AppError::Upstream(format!(
        ".{archive_ext} 压缩包中未找到 .ass / .srt 字幕文件"
    )))
}

/// Extracts ALL valid subtitle files from a ZIP / RAR / 7z / GZIP / XZ archive or raw subtitle payload.
/// Sorted descending by quality/language score.
pub fn extract_all_subtitles(
    raw: &[u8],
    fallback_filename: &str,
    prefer_english: bool,
) -> AppResult<Vec<ExtractedSubtitleFile>> {
    // ZIP magic header: PK\x03\x04
    if raw.len() >= 4 && &raw[..4] == b"PK\x03\x04" {
        let reader = Cursor::new(raw);
        let mut archive = zip::ZipArchive::new(reader)
            .map_err(|e| AppError::Upstream(format!("failed to read subtitle ZIP archive: {e}")))?;

        let mut results = Vec::new();
        for idx in 0..archive.len() {
            let Ok(mut entry) = archive.by_index(idx) else {
                continue;
            };
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_string();
            let Some((score, ext)) = score_subtitle_entry_with_lang(&name, None, prefer_english)
            else {
                continue;
            };

            let mut buf = Vec::new();
            if entry.read_to_end(&mut buf).is_ok() && !buf.is_empty() {
                results.push(ExtractedSubtitleFile {
                    filename: name,
                    ext: ext.to_string(),
                    bytes: buf,
                    score,
                });
            }
        }

        if !results.is_empty() {
            results.sort_by(|a, b| b.score.cmp(&a.score));
            return Ok(results);
        }
        return Err(AppError::Upstream(
            "ZIP 压缩包中未找到 .ass / .srt 字幕文件".to_string(),
        ));
    }

    if raw.len() >= 6 && &raw[..6] == b"Rar!\x1a\x07" {
        return extract_all_from_external_archive(raw, "rar", prefer_english);
    }
    if raw.len() >= 6 && &raw[..6] == b"7z\xbc\xaf\x27\x1c" {
        return extract_all_from_external_archive(raw, "7z", prefer_english);
    }
    if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        return extract_all_from_external_archive(raw, "gz", prefer_english);
    }
    if raw.len() >= 6 && &raw[..6] == b"\xfd7zXZ\x00" {
        if let Some(decompressed) = run_piped_command("xz", &["-dc"], raw) {
            let ext = sniff_subtitle_ext(&decompressed, fallback_filename);
            let score = score_subtitle_entry_with_lang(
                fallback_filename,
                None,
                prefer_english,
            )
            .map(|(s, _)| s)
            .unwrap_or(10);
            return Ok(vec![ExtractedSubtitleFile {
                filename: fallback_filename.to_string(),
                ext: ext.to_string(),
                bytes: decompressed,
                score,
            }]);
        }
        return extract_all_from_external_archive(raw, "xz", prefer_english);
    }

    let ext = sniff_subtitle_ext(raw, fallback_filename);
    let score = score_subtitle_entry_with_lang(fallback_filename, None, prefer_english)
        .map(|(s, _)| s)
        .unwrap_or(10);
    Ok(vec![ExtractedSubtitleFile {
        filename: fallback_filename.to_string(),
        ext: ext.to_string(),
        bytes: raw.to_vec(),
        score,
    }])
}

/// Parses `(season, episode)` from a subtitle filename or relative archive path
/// (handles `S01E02`, `Chernobyl_S01E02`, `1x02`, `EP02`, `E02`, `第02集`, `[02]`, `02.chs.srt`,
/// and season folder names like `Season 1/02.srt`).
pub fn parse_episode_key_from_filename(name: &str) -> (Option<i32>, Option<i32>) {
    static RE_SXE: OnceLock<Regex> = OnceLock::new();
    static RE_1X02: OnceLock<Regex> = OnceLock::new();
    static RE_EP_ONLY: OnceLock<Regex> = OnceLock::new();
    static RE_LEADING_NUM: OnceLock<Regex> = OnceLock::new();
    static RE_OF_TOTAL: OnceLock<Regex> = OnceLock::new();
    static RE_TRAILING_NUM: OnceLock<Regex> = OnceLock::new();
    static RE_SEASON_DIR: OnceLock<Regex> = OnceLock::new();

    let normalized_path = name.replace('\\', "/");
    let basename = normalized_path.rsplit('/').next().unwrap_or(&normalized_path);
    // Replace underscores with dots so `\b` word-boundary regexes match `_S01E02_`
    let clean_base = basename.replace('_', ".");
    let parsed = crate::engine::parser::parse_release_title(&clean_base);

    let mut season = parsed.season;
    let mut episode = parsed.episode;

    // Try `S01E02` without Unicode `\b` so CJK-adjacent tags like `街角魔族S01E01` match cleanly
    if episode.is_none() {
        let re = RE_SXE.get_or_init(|| {
            Regex::new(r"(?i)(?:^|[^0-9a-z])s(\d{1,2})[\s._-]*e(\d{1,4})(?:[^0-9a-z]|$)").unwrap()
        });
        if let Some(caps) = re.captures(&clean_base) {
            if season.is_none() {
                season = caps[1].parse().ok();
            }
            episode = caps[2].parse().ok();
        }
    }

    // Try `1x02`
    if episode.is_none() {
        let re = RE_1X02.get_or_init(|| {
            Regex::new(r"(?i)(?:^|[^0-9a-z])(\d{1,2})x(\d{1,4})(?:[^0-9a-z]|$)").unwrap()
        });
        if let Some(caps) = re.captures(&clean_base) {
            if season.is_none() {
                season = caps[1].parse().ok();
            }
            episode = caps[2].parse().ok();
        }
    }

    // Try standalone `E02` / `EP02` / `Episode.02` / `Layer.02`
    if episode.is_none() {
        let re = RE_EP_ONLY.get_or_init(|| {
            Regex::new(r"(?i)(?:^|[^0-9a-z])(?:ep?|episode|layer)[\s._-]*(\d{1,4})(?:[^0-9a-z]|$)")
                .unwrap()
        });
        if let Some(caps) = re.captures(&clean_base) {
            let n: Option<i32> = caps[1].parse().ok();
            if matches!(n, Some(v) if (1..=999).contains(&v)) {
                episode = n;
            }
        }
    }

    // Try `#01` / `#12` style Japanese BD-Raws numbering (e.g. `[AI-Raws] 刀語 #01 (BD ...)`)
    if episode.is_none() {
        static RE_HASH_EP: OnceLock<Regex> = OnceLock::new();
        let re = RE_HASH_EP.get_or_init(|| {
            Regex::new(r"(?:^|[\s._\-\[\(])#(\d{1,3})(?:[\s._\-\]\)]|$)").unwrap()
        });
        if let Some(caps) = re.captures(&clean_base) {
            let n: Option<i32> = caps[1].parse().ok();
            if matches!(n, Some(v) if (1..=999).contains(&v)) {
                episode = n;
            }
        }
    }

    // Try leading episode number like `01.srt`, `02.chs.ass`, `03 - Title.srt`
    if episode.is_none() {
        let re = RE_LEADING_NUM
            .get_or_init(|| Regex::new(r"^\s*(\d{1,3})(?:[.\s\-]|$)").unwrap());
        if let Some(caps) = re.captures(&clean_base) {
            let n: Option<i32> = caps[1].parse().ok();
            if matches!(n, Some(v) if (1..=999).contains(&v) && !matches!(v, 264 | 265 | 480 | 720))
            {
                episode = n;
            }
        }
    }

    // Try `[01 of 03]` style OVA numbering
    if episode.is_none() {
        let re = RE_OF_TOTAL
            .get_or_init(|| Regex::new(r"(?i)\[(\d{1,3})\s+of\s+\d{1,3}\]").unwrap());
        if let Some(caps) = re.captures(&clean_base) {
            let n: Option<i32> = caps[1].parse().ok();
            if matches!(n, Some(v) if (1..=999).contains(&v)) {
                episode = n;
            }
        }
    }

    // Try trailing episode number before extension like `Cowboy Bebop 01.mkv`, `死亡笔记-1.mkv`, `Interlude-OVA-01.mkv`
    if episode.is_none() {
        let re = RE_TRAILING_NUM.get_or_init(|| {
            Regex::new(r"(?i)[\s\-](\d{1,3})\.(?:mkv|mp4|avi|wmv|m4v|ts|ass|ssa|srt|vtt)$").unwrap()
        });
        if let Some(caps) = re.captures(&clean_base) {
            let n: Option<i32> = caps[1].parse().ok();
            if matches!(n, Some(v) if (1..=999).contains(&v) && !matches!(v, 264 | 265 | 480 | 720))
            {
                episode = n;
            }
        }
    }

    // Try delimiter-bounded episode number right before a release/quality token
    // (e.g. `[Johnny-subs]_Kamen_Rider_Kiva_37_BDrip_[...].mkv`, `[I.S.S.] Kamen Rider Zeztz 45 FHD.mp4`)
    if episode.is_none() {
        static RE_PRE_TAG_NUM: OnceLock<Regex> = OnceLock::new();
        let re = RE_PRE_TAG_NUM.get_or_init(|| {
            Regex::new(r"(?i)[\s.\-](\d{2,3})[\s.\-](?:bdrip|bd|webdl|web[\-.]?dl|webrip|hdtv|dvdrip|bluray|fhd|hd|1080p|720p|2160p|x264|x265|hevc|avc|ma10p|10bit)\b")
                .unwrap()
        });
        if let Some(caps) = re.captures(&clean_base) {
            let n: Option<i32> = caps[1].parse().ok();
            if matches!(n, Some(v) if (1..=999).contains(&v) && !matches!(v, 264 | 265 | 480 | 720))
            {
                episode = n;
            }
        }
    }

    // Infer season from parent folder in archive path (e.g. `Season 1/02.srt` or `S02/E01.ass` or `Durarara!!×2 Ten/13.mkv`)
    if season.is_none() && normalized_path.contains('/') {
        let parent = normalized_path.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
        let re = RE_SEASON_DIR
            .get_or_init(|| Regex::new(r"(?i)(?:season|s)[\s._-]*(\d{1,2})(?:[^0-9]|$)").unwrap());
        if let Some(caps) = re.captures(parent) {
            season = caps[1].parse().ok();
        } else {
            static RE_ANIME_X_SEASON: OnceLock<Regex> = OnceLock::new();
            let rx = RE_ANIME_X_SEASON
                .get_or_init(|| Regex::new(r"(?i)[×x]\s*([2-9])(?:\b|[\s._\-\[\(])").unwrap());
            if let Some(caps) = rx.captures(parent) {
                season = caps[1].parse().ok();
            }
        }
    }

    (season, episode)
}

/// Extracts a sub-series / arc title from a video file path or its immediate release folder when
/// the file belongs to a long-running franchise or named sequel pack
/// (e.g. `[MagicStar] Kamen Rider Zeztz EP42 [WEBDL].mkv` -> `Kamen Rider Zeztz`,
/// `[VCB-Studio] Durarara!!×2 Ten [Ma10p_1080p]/13.mkv` -> `Durarara!!×2 Ten`).
pub fn extract_sub_series_title_from_path(video_path: &Path) -> Vec<String> {
    static RE_BRACKETS: OnceLock<Regex> = OnceLock::new();
    static RE_EP_TAIL: OnceLock<Regex> = OnceLock::new();
    let re_brackets = RE_BRACKETS
        .get_or_init(|| Regex::new(r"[\[【\(][^\]】\)]*[\]】\)]").unwrap());
    let re_ep_tail = RE_EP_TAIL.get_or_init(|| {
        Regex::new(r"(?i)(?:[\s._\-]+(?:s\d{1,2}\s*e\d{1,4}|ep?\s*\d{1,4}|#\d{1,3}|\d{2,3}\s*(?:fhd|hd|bdrip|webdl|hdtv|1080p|720p)|-\s*\d{1,3}).*)$")
            .unwrap()
    });

    let mut out = Vec::new();
    let mut push_clean = |raw: &str| {
        let no_brackets = re_brackets.replace_all(raw, " ");
        let replaced = no_brackets.replace('_', " ");
        let trimmed = re_ep_tail.replace(&replaced, "");
        let collapsed = trimmed
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let cleaned = collapsed.trim_matches(|c: char| "-._ ".contains(c));
        // Ignore generic folder names like "Season 1", "S02", or pure episode numbers
        let lower = cleaned.to_lowercase();
        let is_generic = cleaned.len() < 4
            || cleaned.chars().all(|c| c.is_ascii_digit() || c == '.')
            || lower.starts_with("season")
            || (lower.starts_with('s')
                && lower[1..].chars().all(|c| c.is_ascii_digit() || c == ' '))
            || lower == "specials"
            || lower == "extras";
        if !is_generic && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(cleaned)) {
            out.push(cleaned.to_string());
        }
    };

    if let Some(stem) = video_path.file_stem().and_then(|s| s.to_str()) {
        push_clean(stem);
    }
    if let Some(parent_name) = video_path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
    {
        push_clean(parent_name);
    }
    out
}

fn sniff_subtitle_ext(raw: &[u8], fallback_filename: &str) -> &'static str {
    let lower = fallback_filename.to_lowercase();
    if lower.ends_with(".ass")
        || raw
            .get(..512)
            .and_then(|s| std::str::from_utf8(s).ok())
            .map(|s| s.contains("[Script Info]"))
            .unwrap_or(false)
    {
        "ass"
    } else if lower.ends_with(".ssa") {
        "ssa"
    } else if lower.ends_with(".vtt") {
        "vtt"
    } else {
        "srt"
    }
}

/// Runs a stdin->stdout filter command (`xz -dc`, `opencc`, etc.) without risking the classic
/// 64KB Unix pipe deadlock when stdout fills before stdin finishes writing.
fn run_piped_command(program: &str, args: &[&str], input: &[u8]) -> Option<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let owned_input = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&owned_input);
    });
    let out = child.wait_with_output().ok();
    let _ = writer.join();
    let out = out?;
    if out.status.success() && !out.stdout.is_empty() {
        Some(out.stdout)
    } else {
        None
    }
}

/// Converts Traditional Chinese subtitle bytes into Simplified Chinese via local `opencc`
/// (`tw2sp.json` -> fallback `t2s.json`). Returns `None` if `opencc` is unavailable or fails.
pub fn convert_trad_to_simp_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    let text = crate::engine::ass_cleaner::decode_subtitle_bytes(raw);
    for cfg in ["tw2sp.json", "t2s.json"] {
        if let Some(out) = run_piped_command("opencc", &["-c", cfg], text.as_bytes()) {
            return Some(out);
        }
    }
    None
}

pub fn normalize_lang_tag(lang: &str) -> &'static str {
    let l = lang.to_lowercase();
    if l.contains("hant") || l.contains("cht") || l.contains("tw") || l.contains("繁") {
        "zh-Hant"
    } else if l.contains("hans")
        || l.contains("chs")
        || l.contains("cn")
        || l.contains("chi")
        || l.contains("zho")
        || l.contains("zh")
        || l.contains("简")
        || l.contains("中")
    {
        "zh-Hans"
    } else if l.contains("jpn") || l.contains("ja") || l.contains("日") {
        "ja"
    } else if l.contains("en") || l.contains("英") {
        "en"
    } else {
        "zh-Hans"
    }
}

fn is_cjk_char(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
        || ('\u{3400}'..='\u{4DBF}').contains(&c)
        || ('\u{3040}'..='\u{30FF}').contains(&c)
        || ('\u{AC00}'..='\u{D7AF}').contains(&c)
}

fn is_title_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_cjk_char(c)
}

fn is_title_letter_or_cjk(c: char) -> bool {
    c.is_alphabetic() || is_cjk_char(c)
}

/// Checks if `needle` appears in `haystack` with proper left/right title boundaries:
/// - Left boundary: start of string OR non-word delimiter (e.g. `[`, `【`, `/`, space, `.`, `-`, `_`).
/// - Right boundary: end of string OR non-letter/non-CJK char (so `尸鬼01`, `尸鬼]`, `尸鬼 ` pass,
///   while `东京食尸鬼` or `Sherlock` for `Her` are strictly rejected!).
fn has_bounded_phrase_match(haystack_lower: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() || haystack_lower.is_empty() {
        return false;
    }
    let mut search_from = 0usize;
    while let Some(rel_idx) = haystack_lower[search_from..].find(needle_lower) {
        let start = search_from + rel_idx;
        let end = start + needle_lower.len();
        let left_ok = haystack_lower[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_title_word_char(c));
        let right_ok = haystack_lower[end..]
            .chars()
            .next()
            .is_none_or(|c| !is_title_letter_or_cjk(c));
        if left_ok && right_ok {
            return true;
        }
        // Advance safely by one char
        let step = haystack_lower[start..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(1);
        search_from = start + step;
    }
    false
}

/// Evaluates how well a release/subtitle candidate title matches a query title (0..100).
/// Uses strict segment & word boundaries so short titles like `尸鬼` never falsely match `东京食尸鬼`
/// and `Her` / `Up` never match `Sherlock` / `Supergirl`.
pub fn score_title_relevance(candidate_name: &str, query_title: &str) -> i32 {
    const STOPWORDS: &[&str] = &[
        "the", "a", "an", "of", "in", "on", "to", "and", "or", "for", "is", "at", "by", "with",
        "from", "part", "season", "episode",
    ];
    let normalize = |s: &str| -> String {
        s.to_lowercase()
            .chars()
            .filter(|c| is_title_word_char(*c))
            .collect()
    };

    let cand_lower = candidate_name.to_lowercase();
    let query_trimmed = query_title.trim().to_lowercase();
    let cand_norm = normalize(candidate_name);
    let query_norm = normalize(query_title);
    if query_norm.is_empty() || cand_norm.is_empty() {
        return 0;
    }

    let query_chars = query_norm.chars().count();

    // 1. Exact delimited segment match (e.g. "[尸鬼]", "【龙猫】", "[Shiki / 尸鬼]")
    let has_exact_segment = candidate_name
        .split(|c: char| {
            matches!(
                c,
                '[' | ']' | '【' | '】' | '(' | ')' | '（' | '）' | '/' | '|' | '「' | '」' | '《' | '》'
            )
        })
        .map(|seg| normalize(seg))
        .any(|seg| !seg.is_empty() && seg == query_norm);
    if has_exact_segment {
        return 92;
    }

    // 2. Boundary-respecting phrase match (e.g. "尸鬼 01-22", "My Neighbor Totoro (1988)")
    if has_bounded_phrase_match(&cand_lower, &query_trimmed)
        || (query_norm != query_trimmed && has_bounded_phrase_match(&cand_lower, &query_norm))
    {
        return if query_chars <= 2 { 85 } else { 90 };
    }

    // 3. Space/punctuation-insensitive match for multi-word English titles (e.g. "My.Neighbor.Totoro")
    let tokens: Vec<String> = query_trimmed
        .split(|c: char| !is_title_word_char(c))
        .filter(|w| w.chars().count() >= 2 && !STOPWORDS.contains(w))
        .map(ToString::to_string)
        .collect();

    if tokens.len() >= 2 {
        let matched = tokens
            .iter()
            .filter(|t| has_bounded_phrase_match(&cand_lower, t.as_str()))
            .count();
        let ratio = (matched * 100) / tokens.len();
        if ratio >= 80 {
            return 85;
        }
    }

    // 4. Unbounded substring match ONLY for long titles (>= 5 chars) -> Gray Zone (never auto-accept short titles!)
    if query_chars >= 5 && cand_norm.contains(&query_norm) {
        return 68;
    }

    10
}

// ---------------------------------------------------------------------------
// 1. AnimeTosho.net Provider — 100% Free, Zero API Key Required!
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct AnimeToshoProvider {
    http: Client,
}

#[derive(Debug, Deserialize)]
struct ToshoSearchItem {
    id: i64,
    title: String,
    #[serde(default)]
    seeders: Option<i32>,
}

#[derive(Debug, Deserialize)]
struct ToshoTorrentDetail {
    #[serde(default)]
    attachments: Vec<ToshoAttachment>,
}

#[derive(Debug, Deserialize)]
struct ToshoAttachment {
    id: i64,
    #[serde(rename = "type")]
    att_type: Option<String>,
    url: Option<String>,
    info: Option<ToshoAttachmentInfo>,
}

#[derive(Debug, Deserialize)]
struct ToshoAttachmentInfo {
    format: Option<String>,
    language: Option<String>,
    language_code: Option<String>,
    name: Option<String>,
}

impl AnimeToshoProvider {
    pub fn new(http: Client) -> Self {
        Self { http }
    }
}

#[async_trait]
impl SubtitleProvider for AnimeToshoProvider {
    fn name(&self) -> &'static str {
        "animetosho"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        // AnimeTosho indexes English & Romaji release titles; query up to 2 distinct English/Latin
        // titles first so searching by Chinese/Japanese still finds Western/English anime releases.
        let candidate_terms: Vec<&str> = query.english_titles().into_iter().take(2).collect();
        let mut seen_ids = std::collections::HashSet::new();
        let mut top_items: Vec<ToshoSearchItem> = Vec::new();
        let mut last_err: Option<AppError> = None;

        for term in candidate_terms {
            let search_q = match query.episode {
                Some(ep) => format!("{term} {:02}", ep),
                None => term.to_string(),
            };
            let resp = match self
                .http
                .get("https://feed.animetosho.net/json")
                .header("User-Agent", "Jellint/1.0")
                .timeout(Duration::from_secs(8))
                .query(&[("q", search_q.as_str())])
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    last_err = Some(e.into());
                    continue;
                }
            };
            if !resp.status().is_success() {
                last_err = Some(AppError::Upstream(format!(
                    "AnimeTosho search returned HTTP {}",
                    resp.status()
                )));
                continue;
            }
            let entries: Vec<ToshoSearchItem> = resp.json().await.unwrap_or_default();
            for it in entries {
                if top_items.len() >= 6 {
                    break;
                }
                if seen_ids.insert(it.id) && query.best_title_relevance(&it.title) >= 45 {
                    top_items.push(it);
                }
            }
            if top_items.len() >= 4 {
                break;
            }
        }
        if top_items.is_empty() {
            if let Some(err) = last_err {
                return Err(err);
            }
        }

        // Fetch top 6 matching torrent attachment details concurrently
        let mut handles = Vec::with_capacity(top_items.len());
        for item in top_items {
            let http = self.http.clone();
            handles.push(tokio::spawn(async move {
                let detail_resp = http
                    .get("https://feed.animetosho.net/json")
                    .header("User-Agent", "Jellint/1.0")
                    .timeout(Duration::from_secs(6))
                    .query(&[("show", "torrent"), ("id", &item.id.to_string())])
                    .send()
                    .await
                    .ok()?;
                if !detail_resp.status().is_success() {
                    return None;
                }
                let detail = detail_resp.json::<ToshoTorrentDetail>().await.ok()?;
                Some((item, detail))
            }));
        }

        let mut results = Vec::new();
        for handle in handles {
            let Ok(Some((item, detail))) = handle.await else {
                continue;
            };

            if let Some(target_ep) = query.episode {
                let (_, item_ep) = parse_episode_key_from_filename(&item.title);
                if let Some(ie) = item_ep {
                    if ie != target_ep {
                        continue;
                    }
                }
            }

            for att in detail.attachments {
                if att.att_type.as_deref() != Some("subtitle") {
                    continue;
                }
                let Some(url) = att.url else {
                    continue;
                };
                // Note: .xz attachments are fully supported via `xz -dc` in `extract_all_subtitles`!
                let info = att.info.unwrap_or(ToshoAttachmentInfo {
                    format: None,
                    language: None,
                    language_code: None,
                    name: None,
                });
                let fmt = info.format.unwrap_or_else(|| "ass".into()).to_lowercase();
                if !matches!(fmt.as_str(), "ass" | "ssa" | "srt" | "subrip" | "vtt") {
                    continue;
                }
                let ext = if fmt == "subrip" { "srt" } else { fmt.as_str() };

                let lang_code = info
                    .language_code
                    .clone()
                    .or(info.language.clone())
                    .unwrap_or_else(|| "und".into());
                let track_name = info.name.unwrap_or_default();
                let combined_lower =
                    format!("{} {} {}", lang_code, track_name, item.title).to_lowercase();
                let (want_zh, want_en) = query_wants_languages(&query.languages);

                let is_zh_track = combined_lower.contains("chi")
                    || combined_lower.contains("zho")
                    || combined_lower.contains("zh")
                    || combined_lower.contains("chs")
                    || combined_lower.contains("cht")
                    || combined_lower.contains("简")
                    || combined_lower.contains("繁");
                let is_en_track = lang_code.to_lowercase().starts_with("en")
                    || track_name.to_lowercase().contains("eng");

                if track_name.to_lowercase().contains("sign")
                    || track_name.to_lowercase().contains("song")
                {
                    continue;
                }
                if want_en && !want_zh && !is_en_track {
                    continue;
                }
                if want_zh && !want_en && !is_zh_track {
                    continue;
                }

                let mut score = 40;
                if is_zh_track && want_zh {
                    if combined_lower.contains("cht") || combined_lower.contains("繁") {
                        score += 40;
                    } else {
                        score += 50;
                    }
                } else if is_en_track && want_en {
                    score += 45;
                }
                if ext == "ass" {
                    score += 10;
                }
                score += item.seeders.unwrap_or(0).min(20);

                let label = if track_name.is_empty() {
                    format!("{}.{ext}", item.title)
                } else {
                    format!("{} [{}].{ext}", item.title, track_name)
                };

                results.push(SubtitleCandidate {
                    id: att.id.to_string(),
                    provider: "animetosho".to_string(),
                    language: if is_zh_track {
                        normalize_lang_tag(&combined_lower).to_string()
                    } else {
                        info.language.unwrap_or(lang_code)
                    },
                    filename: label,
                    download_url: url,
                    score,
                    rejected: false,
                    rejection_reason: None,
                    rejection_source: None,
                });
            }
        }

        Ok(results)
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        let resp = self
            .http
            .get(&candidate.download_url)
            .header("User-Agent", "Jellint/1.0")
            .timeout(Duration::from_secs(15))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "AnimeTosho download failed with HTTP {}",
                resp.status()
            )));
        }
        Ok(resp.bytes().await?.to_vec())
    }
}

// ---------------------------------------------------------------------------
// 2. SubDL Provider — Free API Key, Strong Chinese & General Movie/TV Coverage
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct SubDlProvider {
    http: Client,
    api_key: String,
}

#[derive(Debug, Deserialize)]
struct SubDlResponse {
    #[serde(default)]
    status: bool,
    #[serde(default)]
    subtitles: Vec<SubDlItem>,
}

#[derive(Debug, Deserialize)]
struct SubDlItem {
    release_name: Option<String>,
    name: Option<String>,
    lang: Option<String>,
    url: Option<String>,
    sd_id: Option<i64>,
}

impl SubDlProvider {
    pub fn new(http: Client, api_key: String) -> Self {
        Self { http, api_key }
    }
}

#[async_trait]
impl SubtitleProvider for SubDlProvider {
    fn name(&self) -> &'static str {
        "subdl"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        if self.api_key.trim().is_empty() {
            return Ok(vec![]);
        }

        let (want_zh, want_en) = query_wants_languages(&query.languages);
        let subdl_langs = match (want_zh, want_en) {
            (true, true) => "ZH,ZH_BG,EN",
            (false, true) => "EN",
            _ => "ZH,ZH_BG",
        };
        let inferred_type = query
            .media_type
            .as_deref()
            .or_else(|| (query.season.is_some() || query.episode.is_some()).then_some("tv"));

        let build_params = |mode: u8, film_name_override: Option<&str>| -> Vec<(&'static str, String)> {
            let mut params: Vec<(&'static str, String)> = vec![
                ("api_key", self.api_key.trim().to_string()),
                ("languages", subdl_langs.to_string()),
                ("subs_per_page", "20".to_string()),
            ];
            if let Some(mt) = inferred_type {
                if matches!(mt, "tv" | "movie") {
                    params.push(("type", mt.to_string()));
                }
            }
            match mode {
                0 => {
                    if let Some(tmdb_id) = query.tmdb_id {
                        params.push(("tmdb_id", tmdb_id.to_string()));
                    }
                }
                1 => {
                    if let Some(imdb_id) = query.imdb_id.as_deref() {
                        params.push(("imdb_id", imdb_id.to_string()));
                    }
                }
                _ => {
                    let name = film_name_override.unwrap_or_else(|| query.preferred_english_title());
                    params.push(("film_name", name.to_string()));
                }
            }
            if let Some(s) = query.season {
                params.push(("season_number", s.to_string()));
            }
            if let Some(e) = query.episode {
                params.push(("episode_number", e.to_string()));
            }
            params
        };

        let first_mode = if query.tmdb_id.is_some() {
            0
        } else if query.imdb_id.is_some() {
            1
        } else {
            2
        };
        let resp = self
            .http
            .get("https://api.subdl.com/api/v1/subtitles")
            .query(&build_params(first_mode, None))
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "SubDL search returned HTTP {}",
                resp.status()
            )));
        }

        let mut body: SubDlResponse = resp.json().await?;
        // Fallback to imdb_id if tmdb_id search returned empty
        if first_mode == 0
            && (!body.status || body.subtitles.is_empty())
            && query.imdb_id.is_some()
        {
            if let Ok(fb_resp) = self
                .http
                .get("https://api.subdl.com/api/v1/subtitles")
                .query(&build_params(1, None))
                .send()
                .await
            {
                if fb_resp.status().is_success() {
                    if let Ok(fb_body) = fb_resp.json::<SubDlResponse>().await {
                        if fb_body.status && !fb_body.subtitles.is_empty() {
                            body = fb_body;
                        }
                    }
                }
            }
        }
        // Fallback to English/multilingual film_name if ID searches returned empty/false
        if (!body.status || body.subtitles.is_empty()) && !query.all_titles().is_empty() {
            let mut tried = std::collections::HashSet::new();
            if first_mode == 2 {
                tried.insert(query.preferred_english_title().to_lowercase());
            }
            for cand_name in query.english_titles().into_iter().take(2) {
                if !tried.insert(cand_name.to_lowercase()) {
                    continue;
                }
                if let Ok(fb_resp) = self
                    .http
                    .get("https://api.subdl.com/api/v1/subtitles")
                    .query(&build_params(2, Some(cand_name)))
                    .send()
                    .await
                {
                    if fb_resp.status().is_success() {
                        if let Ok(fb_body) = fb_resp.json::<SubDlResponse>().await {
                            if fb_body.status && !fb_body.subtitles.is_empty() {
                                body = fb_body;
                                break;
                            }
                        }
                    }
                }
            }
        }
        if !body.status {
            return Ok(vec![]);
        }

        Ok(body
            .subtitles
            .into_iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                let rel_url = item.url?;
                let download_url = if rel_url.starts_with("http") {
                    rel_url
                } else {
                    format!("https://dl.subdl.com{rel_url}")
                };
                let filename = item
                    .release_name
                    .or(item.name)
                    .unwrap_or_else(|| format!("subdl-{idx}.zip"));
                let lang = item.lang.unwrap_or_else(|| "ZH".to_string());
                let score = if lang.eq_ignore_ascii_case("ZH_BG") {
                    85
                } else {
                    80
                };
                Some(SubtitleCandidate {
                    id: item
                        .sd_id
                        .map(|i| i.to_string())
                        .unwrap_or_else(|| idx.to_string()),
                    provider: "subdl".to_string(),
                    language: lang,
                    filename,
                    download_url,
                    score,
                    rejected: false,
                    rejection_reason: None,
                    rejection_source: None,
                })
            })
            .collect())
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        let resp = self.http.get(&candidate.download_url).send().await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "SubDL download failed with HTTP {}",
                resp.status()
            )));
        }
        Ok(resp.bytes().await?.to_vec())
    }
}

// ---------------------------------------------------------------------------
// 3. OpenSubtitles REST v1 Provider — Exact TMDB Match + Native AI-Sub Exclusion
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct OpenSubtitlesProvider {
    http: Client,
    api_key: String,
}

impl OpenSubtitlesProvider {
    pub fn new(http: Client, api_key: String) -> Self {
        Self { http, api_key }
    }
}

#[async_trait]
impl SubtitleProvider for OpenSubtitlesProvider {
    fn name(&self) -> &'static str {
        "opensubtitles"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        if self.api_key.trim().is_empty() {
            return Ok(vec![]);
        }

        let (want_zh, want_en) = query_wants_languages(&query.languages);
        let os_langs = match (want_zh, want_en) {
            (true, true) => "zh-cn,zh-tw,en",
            (false, true) => "en",
            _ => "zh-cn,zh-tw",
        };
        let is_tv = query.media_type.as_deref() == Some("tv")
            || query.season.is_some()
            || query.episode.is_some();
        let build_os_params = |use_text_fallback: Option<&str>| {
            let mut params: Vec<(&str, String)> = vec![
                ("ai_translated", "exclude".to_string()),
                ("languages", os_langs.to_string()),
                ("order_by", "download_count".to_string()),
                ("order_direction", "desc".to_string()),
            ];
            if let Some(q_text) = use_text_fallback {
                params.push(("query", q_text.to_string()));
            } else if let Some(tmdb_id) = query.tmdb_id {
                let key = if is_tv { "parent_tmdb_id" } else { "tmdb_id" };
                params.push((key, tmdb_id.to_string()));
            } else {
                params.push(("query", query.preferred_english_title().to_string()));
            }
            if let Some(s) = query.season {
                params.push(("season_number", s.to_string()));
            }
            if let Some(e) = query.episode {
                params.push(("episode_number", e.to_string()));
            }
            // OpenSubtitles API enforces canonical alphabetical query order (avoids extra 301 redirect)
            params.sort_by(|a, b| a.0.cmp(b.0));
            params
        };

        let resp = self
            .http
            .get("https://api.opensubtitles.com/api/v1/subtitles")
            .header("Api-Key", self.api_key.trim())
            .header("User-Agent", "Jellint v0.1.0")
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(10))
            .query(&build_os_params(None))
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "OpenSubtitles search returned HTTP {}",
                resp.status()
            )));
        }

        let mut body: Value = resp.json().await?;
        let mut used_text_fallback = query.tmdb_id.is_none();
        // If TMDB ID search returned empty (common for older anime movies), fall back to English text query
        if query.tmdb_id.is_some()
            && body
                .get("data")
                .and_then(Value::as_array)
                .is_none_or(|a| a.is_empty())
        {
            let en_q = query.preferred_english_title();
            if !en_q.trim().is_empty() {
                if let Ok(fb_resp) = self
                    .http
                    .get("https://api.opensubtitles.com/api/v1/subtitles")
                    .header("Api-Key", self.api_key.trim())
                    .header("User-Agent", "Jellint v0.1.0")
                    .header("Accept", "application/json")
                    .timeout(Duration::from_secs(10))
                    .query(&build_os_params(Some(en_q)))
                    .send()
                    .await
                {
                    if fb_resp.status().is_success() {
                        if let Ok(fb_body) = fb_resp.json::<Value>().await {
                            if fb_body
                                .get("data")
                                .and_then(Value::as_array)
                                .is_some_and(|a| !a.is_empty())
                            {
                                body = fb_body;
                                used_text_fallback = true;
                            }
                        }
                    }
                }
            }
        }
        let Some(data) = body.get("data").and_then(Value::as_array) else {
            return Ok(vec![]);
        };

        Ok(data
            .iter()
            .filter_map(|item| {
                let attrs = item.get("attributes")?;
                if attrs.get("ai_translated").and_then(Value::as_bool) == Some(true)
                    || attrs.get("machine_translated").and_then(Value::as_bool) == Some(true)
                {
                    return None;
                }
                let files = attrs.get("files").and_then(Value::as_array)?;
                let first_file = files.first()?;
                let file_id = first_file.get("file_id").and_then(Value::as_i64)?;
                let filename = first_file
                    .get("file_name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| attrs.get("release").and_then(Value::as_str))
                    .unwrap_or("opensubtitles.srt")
                    .to_string();
                let lang = attrs
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or("zh-cn")
                    .to_string();
                let trusted = attrs
                    .get("from_trusted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let dl_count = attrs
                    .get("download_count")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);

                let mut score = if lang.eq_ignore_ascii_case("zh-cn") {
                    90
                } else {
                    86
                };
                if trusted {
                    score += 5;
                }
                if dl_count >= 50 {
                    score += 3;
                }
                if used_text_fallback {
                    let rel = query.best_title_relevance(&filename);
                    if rel < 50 {
                        score = rel;
                    }
                }

                Some(SubtitleCandidate {
                    id: file_id.to_string(),
                    provider: "opensubtitles".to_string(),
                    language: lang,
                    filename,
                    download_url: format!("opensubtitles://file/{file_id}"),
                    score,
                    rejected: false,
                    rejection_reason: None,
                    rejection_source: None,
                })
            })
            .collect())
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        if self.api_key.trim().is_empty() {
            return Err(AppError::BadRequest("尚未配置 OpenSubtitles API Key".into()));
        }
        let file_id: i64 = candidate
            .id
            .parse()
            .map_err(|_| AppError::BadRequest("无效的 OpenSubtitles file_id".into()))?;

        let resp = self
            .http
            .post("https://api.opensubtitles.com/api/v1/download")
            .header("Api-Key", self.api_key.trim())
            .header("User-Agent", "Jellint v0.1.0")
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(12))
            .json(&json!({ "file_id": file_id }))
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            let preview: String = err_body.chars().take(160).collect();
            return Err(AppError::Upstream(format!(
                "OpenSubtitles 下载授权失败 (HTTP {status}): {preview}"
            )));
        }

        let body: Value = resp.json().await?;
        let link = body
            .get("link")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AppError::Upstream("OpenSubtitles 未返回下载链接".into()))?;

        let dl_resp = self
            .http
            .get(link)
            .timeout(Duration::from_secs(15))
            .send()
            .await?;
        if !dl_resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "OpenSubtitles 字幕文件下载失败 (HTTP {})",
                dl_resp.status()
            )));
        }
        Ok(dl_resp.bytes().await?.to_vec())
    }
}

// ---------------------------------------------------------------------------
// 3b. OpenSubtitles Public v3 Provider — 100% Free Zero-Key IMDb-Indexed SRTs
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct OpenSubtitlesPublicProvider {
    http: Client,
}

impl OpenSubtitlesPublicProvider {
    pub fn new(http: Client) -> Self {
        Self { http }
    }
}

#[async_trait]
impl SubtitleProvider for OpenSubtitlesPublicProvider {
    fn name(&self) -> &'static str {
        "opensubtitles_v3"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        let Some(imdb_id) = query
            .imdb_id
            .as_deref()
            .map(str::trim)
            .filter(|s| s.starts_with("tt"))
        else {
            return Ok(vec![]);
        };

        let is_tv = query.media_type.as_deref() == Some("tv")
            || query.season.is_some()
            || query.episode.is_some();

        let url = if is_tv {
            let Some(ep) = query.episode else {
                // Public endpoint requires concrete season:episode for series
                return Ok(vec![]);
            };
            let season = query.season.unwrap_or(1).max(1);
            format!("https://opensubtitles-v3.strem.io/subtitles/series/{imdb_id}:{season}:{ep}.json")
        } else {
            format!("https://opensubtitles-v3.strem.io/subtitles/movie/{imdb_id}.json")
        };

        let resp = self
            .http
            .get(&url)
            .header("User-Agent", "Jellint/1.0")
            .timeout(Duration::from_secs(10))
            .send()
            .await?;

        if !resp.status().is_success() {
            return Ok(vec![]);
        }

        let body: Value = resp.json().await.unwrap_or(Value::Null);
        let Some(subs) = body.get("subtitles").and_then(Value::as_array) else {
            return Ok(vec![]);
        };

        let (want_zh, want_en) = query_wants_languages(&query.languages);
        let mut out = Vec::new();
        for (idx, item) in subs.iter().enumerate() {
            let Some(dl_url) = item
                .get("url")
                .and_then(Value::as_str)
                .filter(|s| s.starts_with("http"))
            else {
                continue;
            };
            let raw_lang = item
                .get("lang")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let is_zh = matches!(
                raw_lang.as_str(),
                "zho" | "zht" | "chi" | "zh" | "zh-cn" | "zh-tw" | "ze" | "zhe"
            );
            let is_en = matches!(raw_lang.as_str(), "eng" | "en");

            if want_zh && !want_en && !is_zh {
                continue;
            }
            if want_en && !want_zh && !is_en {
                continue;
            }
            if !is_zh && !is_en {
                continue;
            }

            let filename = item
                .get("subtitleFileName")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| item.get("movieReleaseName").and_then(Value::as_str))
                .map(|s| {
                    if s.to_lowercase().ends_with(".srt") || s.to_lowercase().ends_with(".ass") {
                        s.to_string()
                    } else {
                        format!("{s}.srt")
                    }
                })
                .unwrap_or_else(|| format!("{imdb_id}-{idx}.srt"));

            let combined = format!("{raw_lang} {filename}").to_lowercase();
            let language = if is_zh {
                if raw_lang == "zht"
                    || combined.contains("繁")
                    || combined.contains("cht")
                    || combined.contains("big5")
                {
                    "zh-Hant".to_string()
                } else {
                    "zh-Hans".to_string()
                }
            } else {
                "en".to_string()
            };

            let mut score = if language == "zh-Hans" {
                90
            } else if language == "zh-Hant" {
                88
            } else {
                86
            };
            if combined.contains("双语") || combined.contains("雙語") || combined.contains("bilingual")
            {
                score += 3;
            }

            let id = item
                .get("id")
                .and_then(|v| v.as_str().map(ToString::to_string).or_else(|| v.as_i64().map(|n| n.to_string())))
                .unwrap_or_else(|| format!("v3-{idx}"));

            out.push(SubtitleCandidate {
                id,
                provider: "opensubtitles_v3".to_string(),
                language,
                filename,
                download_url: dl_url.to_string(),
                score,
                rejected: false,
                rejection_reason: None,
                rejection_source: None,
            });
        }
        Ok(out)
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        let resp = self
            .http
            .get(&candidate.download_url)
            .header("User-Agent", "Jellint/1.0")
            .timeout(Duration::from_secs(15))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "OpenSubtitles v3 字幕下载失败 (HTTP {})",
                resp.status()
            )));
        }
        Ok(resp.bytes().await?.to_vec())
    }
}

// ---------------------------------------------------------------------------
// 4. TsukiHime Provider — 100% Free Zero-Key Anime Fansub Native ASS Tracks
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct TsukiHimeProvider {
    http: Client,
}

impl TsukiHimeProvider {
    pub fn new(http: Client) -> Self {
        Self { http }
    }

    async fn fetch_anilist_sequel_id(&self, anilist_id: i64) -> Option<i64> {
        let gql = json!({
            "query": "query ($id: Int) { Media(id: $id, type: ANIME) { relations { edges { relationType node { id format } } } } }",
            "variables": { "id": anilist_id }
        });
        let resp = self
            .http
            .post("https://graphql.anilist.co")
            .timeout(Duration::from_secs(8))
            .json(&gql)
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: Value = resp.json().await.ok()?;
        let edges = body
            .get("data")?
            .get("Media")?
            .get("relations")?
            .get("edges")?
            .as_array()?;
        edges
            .iter()
            .filter(|e| e.get("relationType").and_then(Value::as_str) == Some("SEQUEL"))
            .filter_map(|e| e.get("node"))
            .find(|node| {
                matches!(
                    node.get("format").and_then(Value::as_str),
                    Some("TV" | "TV_SHORT" | "ONA")
                )
            })
            .and_then(|node| node.get("id")?.as_i64())
    }

    async fn resolve_anilist_id(&self, title: &str, season: Option<i32>) -> Option<i64> {
        let gql = json!({
            "query": "query ($search: String) { Media(search: $search, type: ANIME) { id title { romaji english native } } }",
            "variables": { "search": title }
        });
        let resp = self
            .http
            .post("https://graphql.anilist.co")
            .timeout(Duration::from_secs(10))
            .json(&gql)
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: Value = resp.json().await.ok()?;
        let media = body.get("data")?.get("Media")?;
        let base_id = media.get("id")?.as_i64()?;
        let t = media.get("title")?;
        let titles = [
            t.get("romaji").and_then(Value::as_str).unwrap_or(""),
            t.get("english").and_then(Value::as_str).unwrap_or(""),
            t.get("native").and_then(Value::as_str).unwrap_or(""),
        ];
        // Guard against matching live-action movies to random anime titles
        let norm_compact = |s: &str| -> String {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(|c| c.to_lowercase())
                .collect()
        };
        let q_compact = norm_compact(title);
        let best_rel = titles
            .iter()
            .map(|cand| {
                let s = score_title_relevance(cand, title);
                if s >= 80 {
                    s
                } else if !q_compact.is_empty() && norm_compact(cand) == q_compact {
                    // Handles exact joined vs spaced anime titles like "ODDTAXI" vs "Odd Taxi"
                    95
                } else {
                    s
                }
            })
            .max()
            .unwrap_or(0);
        if best_rel < 80 {
            return None;
        }

        // For Season 2+, walk AniList TV SEQUEL chain so multi-season anime (e.g. Frieren S02)
        // resolve to the right season entry instead of Season 1.
        let target_season = season.unwrap_or(1);
        if target_season <= 1 {
            return Some(base_id);
        }
        let mut cur_id = base_id;
        for _ in 1..target_season.min(6) {
            match self.fetch_anilist_sequel_id(cur_id).await {
                Some(next_id) => cur_id = next_id,
                None => break,
            }
        }
        Some(cur_id)
    }
}

pub fn is_likely_batch_torrent(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("batch")
        || lower.contains("complete")
        || lower.contains("全集")
        || lower.contains("season")
        || lower.contains("01-")
        || lower.contains("01~")
        || lower.contains("01 ~")
        || lower.contains("01 - ")
        || lower.contains("01-12")
        || lower.contains("01-13")
        || lower.contains("01-24")
        || lower.contains("01-26")
        || lower.contains("s01 ")
        || lower.contains("s02 ")
        || lower.contains("[s01]")
        || lower.contains("[s02]")
}

fn is_chinese_tsukihime_lang(code: &str) -> bool {
    let l = code.trim().to_lowercase();
    l == "zh"
        || l == "zho"
        || l == "chi"
        || l.starts_with("zh-")
        || l.starts_with("zh_")
        || l.contains("chs")
        || l.contains("cht")
}

#[async_trait]
impl SubtitleProvider for TsukiHimeProvider {
    fn name(&self) -> &'static str {
        "tsukihime"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        // Try primary title first, then fall back through multilingual/English/original aliases for AniList
        let mut anilist_id = None;
        for cand_title in query.all_titles().into_iter().take(3) {
            if let Some(aid) = self.resolve_anilist_id(cand_title, query.season).await {
                anilist_id = Some(aid);
                break;
            }
        }
        let Some(anilist_id) = anilist_id else {
            return Ok(vec![]);
        };

        let anime_resp = self
            .http
            .get(format!("https://api.tsukihime.org/v1/animes/anilist/{anilist_id}"))
            .timeout(Duration::from_secs(12))
            .send()
            .await?;
        if !anime_resp.status().is_success() {
            return Ok(vec![]);
        }
        let anime: Value = anime_resp.json().await?;
        let Some(anime_id) = anime.get("id").and_then(Value::as_i64) else {
            return Ok(vec![]);
        };

        let entries_url = if let Some(ep) = query.episode {
            format!("https://api.tsukihime.org/v1/animes/{anime_id}/episodes/{ep}")
        } else {
            format!("https://api.tsukihime.org/v1/animes/{anime_id}")
        };
        let entries_resp = self
            .http
            .get(&entries_url)
            .timeout(Duration::from_secs(12))
            .send()
            .await?;
        if !entries_resp.status().is_success() {
            return Ok(vec![]);
        }
        let entries_val: Value = entries_resp.json().await?;
        let Some(results) = entries_val.get("results").and_then(Value::as_array) else {
            return Ok(vec![]);
        };

        let (want_zh, want_en) = query_wants_languages(&query.languages);
        // Prioritize batch/complete torrents when searching a whole season so single-episode
        // releases (e.g. multiple copies of Ep 12) never crowd out full-season packs.
        let mut eligible_torrents: Vec<(i64, String, bool, bool)> = results
            .iter()
            .filter(|e| e.get("state").and_then(Value::as_str) == Some("completed"))
            .filter(|e| {
                e.get("sublangs")
                    .and_then(Value::as_array)
                    .map(|langs| {
                        langs.iter().filter_map(Value::as_str).any(|l| {
                            (want_zh && is_chinese_tsukihime_lang(l))
                                || (want_en && is_english_tsukihime_lang(l))
                        })
                    })
                    .unwrap_or(false)
            })
            .filter_map(|e| {
                let id = e.get("id")?.as_i64()?;
                let name = e
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tsukihime-release")
                    .to_string();
                let is_tosho = e.get("animetosho").and_then(Value::as_bool).unwrap_or(false);
                let is_batch = is_likely_batch_torrent(&name);
                Some((id, name, is_tosho, is_batch))
            })
            .collect();

        if query.episode.is_none() {
            eligible_torrents.sort_by_key(|(_, _, _, is_batch)| if *is_batch { 0u8 } else { 1u8 });
        }

        let top_torrents: Vec<(i64, String, bool)> = eligible_torrents
            .into_iter()
            .take(6)
            .map(|(id, name, is_tosho, _)| (id, name, is_tosho))
            .collect();

        let target_ep = query.episode;
        let mut handles = Vec::with_capacity(top_torrents.len());
        for (tid, release_name, is_tosho) in top_torrents {
            let http = self.http.clone();
            handles.push(tokio::spawn(async move {
                let Ok(resp) = http
                    .get(format!("https://api.tsukihime.org/v1/torrents/{tid}"))
                    .timeout(Duration::from_secs(12))
                    .send()
                    .await
                else {
                    return vec![];
                };
                if !resp.status().is_success() {
                    return vec![];
                }
                let Ok(detail) = resp.json::<Value>().await else {
                    return vec![];
                };
                let mut found = Vec::new();
                let Some(files) = detail.get("files").and_then(Value::as_array) else {
                    return found;
                };
                for f in files {
                    let file_name = f
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&release_name);
                    if let Some(ep) = target_ep {
                        let (_, parsed_ep) = parse_episode_key_from_filename(file_name);
                        if let Some(pe) = parsed_ep {
                            if pe != ep {
                                continue;
                            }
                        }
                    }
                    let Some(atts) = f.get("attachments").and_then(Value::as_array) else {
                        continue;
                    };
                    for att in atts {
                        if att.get("type").and_then(Value::as_i64) != Some(1) {
                            continue;
                        }
                        let Some(info) = att.get("info") else {
                            continue;
                        };
                        if info.get("cached").and_then(Value::as_i64) == Some(0) {
                            continue;
                        }
                        if info.get("forced").and_then(Value::as_bool) == Some(true) {
                            continue;
                        }
                        let lang = info.get("lang").and_then(Value::as_str).unwrap_or("");
                        let lang_ok = (want_zh && is_chinese_tsukihime_lang(lang))
                            || (want_en && is_english_tsukihime_lang(lang));
                        if !lang_ok {
                            continue;
                        }
                        let track_name = info.get("name").and_then(Value::as_str).unwrap_or("");
                        if track_name.to_lowercase().contains("sign") {
                            continue;
                        }
                        let codec = info
                            .get("codec")
                            .and_then(Value::as_str)
                            .unwrap_or("ass")
                            .to_lowercase();
                        if !matches!(codec.as_str(), "ass" | "srt" | "ssa" | "vtt") {
                            continue;
                        }
                        let Some(att_id) = att.get("id").and_then(Value::as_i64) else {
                            continue;
                        };
                        let storage_path = if is_tosho { "tosho/attach" } else { "attach" };
                        let url = format!(
                            "https://storage.tsukihime.org/{storage_path}/{att_id:08X}/{att_id}.xz"
                        );
                        // Use per-episode file_name so batch torrents show distinct episode names!
                        let label = if track_name.is_empty() {
                            format!("{file_name}.{codec}")
                        } else {
                            format!("[{track_name}] {file_name}.{codec}")
                        };
                        let lang_hint = format!("{lang} {track_name}");
                        let norm_lang = normalize_lang_tag(&lang_hint);
                        let mut score = if norm_lang == "zh-Hans" { 94 } else { 90 };
                        if codec == "ass" {
                            score += 4;
                        }
                        found.push(SubtitleCandidate {
                            id: format!("{tid}:{att_id}"),
                            provider: "tsukihime".to_string(),
                            language: norm_lang.to_string(),
                            filename: label,
                            download_url: url,
                            score,
                            rejected: false,
                            rejection_reason: None,
                            rejection_source: None,
                        });
                    }
                }
                found
            }));
        }

        let mut out = Vec::new();
        for h in handles {
            if let Ok(items) = h.await {
                out.extend(items);
            }
        }
        Ok(out)
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        let resp = self
            .http
            .get(&candidate.download_url)
            .timeout(Duration::from_secs(15))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TsukiHime download failed with HTTP {}",
                resp.status()
            )));
        }
        Ok(resp.bytes().await?.to_vec())
    }
}

// ---------------------------------------------------------------------------
// 5. R3Sub Provider — 100% Free Official TW/HK Blu-ray & Streaming Human Subs
// ---------------------------------------------------------------------------

const BROWSER_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36";

fn re_r3sub_card_link() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"href=["'](?:https?://r3sub\.com/)?show\.php\?id=([A-Za-z0-9]+)[^"']*["'][^>]*class=["'][^"']*movie__title[^"']*["'][^>]*>([^<]+)<"#,
        )
        .unwrap()
    })
}

fn re_r3sub_option() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"<p\s+class=["']movie__option["']>([^<]+)</p>"#).unwrap())
}

fn re_r3sub_imdb() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"imdb\.com/title/(tt\d+)"#).unwrap())
}

fn re_r3sub_link() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"href=["'](?:https?://r3sub\.com/)?show\.php\?id=([A-Za-z0-9]+)[^"']*["'][^>]*>([^<]+)<"#)
            .unwrap()
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct R3SubEntry {
    pub id: String,
    pub title: String,
    pub original_title: Option<String>,
    pub imdb_id: Option<String>,
}

/// Parses real R3Sub search result cards (`class="movie__title ..."`), extracting the Taiwan Chinese
/// title, the original English title + year (`<p class="movie__option">`), and the IMDb ID while
/// completely ignoring unrelated sidebar "latest uploads" links.
pub fn parse_r3sub_search_cards(html: &str) -> Vec<R3SubEntry> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let card_matches: Vec<_> = re_r3sub_card_link().captures_iter(html).collect();
    if !card_matches.is_empty() {
        for (i, caps) in card_matches.iter().enumerate() {
            let full = caps.get(0).unwrap();
            let id = caps[1].trim().to_string();
            let title = caps[2].trim().to_string();
            if id.is_empty() || title.is_empty() || !seen.insert(id.clone()) {
                continue;
            }
            let slice_start = full.end();
            let next_start = card_matches
                .get(i + 1)
                .and_then(|c| c.get(0))
                .map(|m| m.start())
                .unwrap_or(html.len());
            let slice_end = (slice_start + 700).min(next_start).min(html.len());
            // Ensure valid UTF-8 char boundary
            let mut safe_end = slice_end;
            while safe_end > slice_start && !html.is_char_boundary(safe_end) {
                safe_end -= 1;
            }
            let tail = &html[slice_start..safe_end];
            let original_title = re_r3sub_option()
                .captures(tail)
                .map(|c| c[1].trim().to_string())
                .filter(|s| !s.is_empty());
            let imdb_id = re_r3sub_imdb()
                .captures(tail)
                .map(|c| c[1].trim().to_string());
            out.push(R3SubEntry {
                id,
                title,
                original_title,
                imdb_id,
            });
        }
        return out;
    }

    // Minimal fallback for simplified HTML without movie__title class
    for (id, title) in parse_r3sub_search_html(html) {
        out.push(R3SubEntry {
            id,
            title,
            original_title: None,
            imdb_id: None,
        });
    }
    out
}

fn strip_trailing_year_paren(s: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\s*\((?:19|20)\d{2}\)\s*$").unwrap());
    re.replace(s.trim(), "").trim().to_string()
}

fn re_r3sub_hidden_filename() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"name=["']filename["'][^>]*value=["']([^"']*)"#).unwrap()
    })
}

fn re_r3sub_jpdown_form() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?is)action=["'][^"']*jpdown1\.php["'].*?</form>"#).unwrap())
}

fn re_html_input_pair() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"name=["']([^"']+)["'][^>]*value=["']([^"']*)"#).unwrap()
    })
}

pub fn parse_r3sub_search_html(html: &str) -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for caps in re_r3sub_link().captures_iter(html) {
        let id = caps[1].trim().to_string();
        let title = caps[2].trim().to_string();
        if !id.is_empty() && !title.is_empty() && seen.insert(id.clone()) {
            out.push((id, title));
        }
    }
    out
}

#[derive(Clone)]
pub struct R3SubProvider {
    http: Client,
}

impl R3SubProvider {
    pub fn new(http: Client) -> Self {
        Self { http }
    }
}

#[async_trait]
impl SubtitleProvider for R3SubProvider {
    fn name(&self) -> &'static str {
        "r3sub"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        // R3Sub indexes Taiwan Traditional Chinese and English titles (rarely Japanese Kanji).
        // Query up to 2 complementary titles (e.g. Chinese + English) and deduplicate cards.
        let search_terms: Vec<&str> = query.chinese_first_titles().into_iter().take(2).collect();
        let mut cards = Vec::new();
        let mut seen_card_ids = std::collections::HashSet::new();
        let mut last_err: Option<AppError> = None;

        for term in search_terms {
            let mut params: Vec<(&str, &str)> = vec![("s", term)];
            if query.media_type.as_deref() == Some("movie") {
                params.push(("type", "movie"));
            }
            let resp = match self
                .http
                .get("https://r3sub.com/search.php")
                .header("User-Agent", BROWSER_UA)
                .timeout(Duration::from_secs(12))
                .query(&params)
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    last_err = Some(e.into());
                    continue;
                }
            };
            if !resp.status().is_success() {
                last_err = Some(AppError::Upstream(format!(
                    "R3Sub search returned HTTP {}",
                    resp.status()
                )));
                continue;
            }
            if let Ok(html) = resp.text().await {
                for c in parse_r3sub_search_cards(&html) {
                    if seen_card_ids.insert(c.id.clone()) {
                        cards.push(c);
                    }
                }
            }
            if cards.len() >= 8 {
                break;
            }
        }
        if cards.is_empty() {
            if let Some(err) = last_err {
                return Err(err);
            }
        }

        let query_variants = query.all_titles();

        Ok(cards
            .into_iter()
            .take(12)
            .map(|entry| {
                let score = match (query.imdb_id.as_deref(), entry.imdb_id.as_deref()) {
                    (Some(q_id), Some(e_id)) if q_id.eq_ignore_ascii_case(e_id) => 98,
                    (Some(_), Some(_)) => 25,
                    _ => {
                        let orig_clean = entry
                            .original_title
                            .as_deref()
                            .map(strip_trailing_year_paren)
                            .unwrap_or_default();
                        let mut best = 0i32;
                        for qv in &query_variants {
                            best = best.max(score_title_relevance(&entry.title, qv));
                            if let Some(ref orig) = entry.original_title {
                                best = best.max(score_title_relevance(orig, qv));
                            }
                            if !orig_clean.is_empty() {
                                best = best.max(score_title_relevance(&orig_clean, qv));
                            }
                        }
                        if best >= 50 {
                            (best + 8).min(96)
                        } else {
                            best
                        }
                    }
                };

                let display_name = match entry.original_title.as_deref() {
                    Some(orig) if !orig.is_empty() => format!("{} · {orig}.srt", entry.title),
                    _ => format!("{}.srt", entry.title),
                };

                SubtitleCandidate {
                    id: entry.id.clone(),
                    provider: "r3sub".to_string(),
                    language: "zh-Hant".to_string(),
                    filename: display_name,
                    download_url: format!("https://r3sub.com/show.php?id={}", entry.id),
                    score,
                    rejected: false,
                    rejection_reason: None,
                    rejection_source: None,
                }
            })
            .collect())
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        let mut cookies: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        let collect_cookies = |headers: &reqwest::header::HeaderMap,
                               jar: &mut std::collections::HashMap<String, String>| {
            for val in headers.get_all(reqwest::header::SET_COOKIE) {
                if let Ok(s) = val.to_str() {
                    if let Some(pair) = s.split(';').next() {
                        if let Some((k, v)) = pair.split_once('=') {
                            let k = k.trim();
                            let v = v.trim();
                            if !k.is_empty() {
                                jar.insert(k.to_string(), v.to_string());
                            }
                        }
                    }
                }
            }
        };
        let format_cookie_header = |jar: &std::collections::HashMap<String, String>| -> String {
            jar.iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ")
        };

        let show_url = format!("https://r3sub.com/show.php?id={}", candidate.id);
        let show_resp = self
            .http
            .get(&show_url)
            .header("User-Agent", BROWSER_UA)
            .timeout(Duration::from_secs(15))
            .send()
            .await?;
        if !show_resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "R3Sub 详情页返回 HTTP {}",
                show_resp.status()
            )));
        }
        collect_cookies(show_resp.headers(), &mut cookies);
        let show_html = show_resp.text().await?;
        let filename = re_r3sub_hidden_filename()
            .captures(&show_html)
            .map(|c| c[1].to_string())
            .unwrap_or_default();

        for lang in ["zh", "tw", "cn"] {
            let cookie_hdr = format_cookie_header(&cookies);
            let mut inter_req = self
                .http
                .post("https://r3sub.com/download.php")
                .header("User-Agent", BROWSER_UA)
                .header("Referer", &show_url)
                .timeout(Duration::from_secs(15))
                .form(&[
                    ("id", candidate.id.as_str()),
                    ("lang", lang),
                    ("filename", filename.as_str()),
                ]);
            if !cookie_hdr.is_empty() {
                inter_req = inter_req.header("Cookie", cookie_hdr);
            }
            let inter_resp = inter_req.send().await?;
            if !inter_resp.status().is_success() {
                continue;
            }
            collect_cookies(inter_resp.headers(), &mut cookies);
            let inter_html = inter_resp.text().await?;
            let Some(form_match) = re_r3sub_jpdown_form().find(&inter_html) else {
                continue;
            };
            let mut form_id = candidate.id.clone();
            let mut form_lang = lang.to_string();
            for cap in re_html_input_pair().captures_iter(form_match.as_str()) {
                match &cap[1] {
                    "id" if !cap[2].is_empty() => form_id = cap[2].to_string(),
                    "lang" if !cap[2].is_empty() => form_lang = cap[2].to_string(),
                    _ => {}
                }
            }

            let cookie_hdr2 = format_cookie_header(&cookies);
            let mut dl_req = self
                .http
                .post("https://r3sub.com/jpdown1.php")
                .header("User-Agent", BROWSER_UA)
                .header("Referer", "https://r3sub.com/download.php")
                .timeout(Duration::from_secs(25))
                .form(&[("id", form_id.as_str()), ("lang", form_lang.as_str())]);
            if !cookie_hdr2.is_empty() {
                dl_req = dl_req.header("Cookie", cookie_hdr2);
            }
            let dl_resp = dl_req.send().await?;
            if dl_resp.status().is_success() {
                let bytes = dl_resp.bytes().await?.to_vec();
                if bytes.len() >= 16 {
                    return Ok(bytes);
                }
            }
        }

        Err(AppError::Upstream(
            "R3Sub 未返回有效字幕压缩包（可能该条目需登录或链接已失效）".into(),
        ))
    }
}

// ---------------------------------------------------------------------------
// 5b. Xunlei Oracle Provider — 100% Free Zero-Key Chinese Anime/TV/Movie Fansubs
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct XunleiResponse {
    #[serde(default)]
    data: Vec<XunleiItem>,
}

#[derive(Debug, Clone, Deserialize)]
struct XunleiItem {
    #[serde(default)]
    cid: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    ext: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    simple_name: String,
    #[serde(default)]
    languages: Vec<String>,
}

fn re_trailing_ep_code() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)[sS]\d{1,2}[eE]\d{1,3}|[eE][pP]?\d{1,3}").unwrap())
}

fn is_probably_cjk_title(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn is_probably_kana_only_jp(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{3040}'..='\u{30FF}').contains(&c))
}

fn score_xunlei_candidate(
    item: &XunleiItem,
    query: &SubtitleSearchQuery,
    query_variants: &[String],
) -> Option<SubtitleCandidate> {
    if !item.url.starts_with("http") {
        return None;
    }
    let ext = item.ext.trim().to_lowercase();
    if !matches!(ext.as_str(), "ass" | "ssa" | "srt" | "vtt") {
        return None;
    }

    let (want_zh, want_en) = query_wants_languages(&query.languages);
    let lang_joined = item.languages.join(" ").to_lowercase();
    let combined_meta = format!("{} {} {}", lang_joined, item.simple_name, item.name).to_lowercase();

    let is_zh = lang_joined.contains("简")
        || lang_joined.contains("繁")
        || lang_joined.contains("中")
        || lang_joined.contains("双语")
        || lang_joined.contains("zh")
        || lang_joined.contains("chi")
        || combined_meta.contains("简体")
        || combined_meta.contains("繁体")
        || combined_meta.contains("簡體")
        || combined_meta.contains("繁體")
        || combined_meta.contains("中文字幕")
        || combined_meta.contains("双语")
        || combined_meta.contains(".chs.")
        || combined_meta.contains(".cht.")
        || combined_meta.contains(".sc.")
        || combined_meta.contains(".tc.")
        || combined_meta.contains(".gb.")
        || combined_meta.contains(".big5.")
        || combined_meta.contains("繁日")
        || combined_meta.contains("简日");

    let is_en = lang_joined.contains("英")
        || lang_joined.contains("eng")
        || combined_meta.contains(".eng.")
        || combined_meta.contains(".en.");

    // Reject obvious Russian/Korean/etc. uploads when Chinese is not present
    let is_other_foreign = combined_meta.contains("серия")
        || lang_joined.contains("俄")
        || lang_joined.contains("韩")
        || lang_joined.contains("法")
        || lang_joined.contains("西")
        || lang_joined.contains("阿");
    if is_other_foreign && !is_zh && !is_en {
        return None;
    }

    if want_zh && !want_en && !is_zh {
        return None;
    }
    if want_en && !want_zh && !is_en {
        return None;
    }
    if !is_zh && !is_en {
        return None;
    }

    // Strict episode & season guard
    let (ns, ne) = parse_episode_key_from_filename(&item.name);
    let (ss, se) = parse_episode_key_from_filename(&item.simple_name);
    let eff_ep = ne.or(se);
    let eff_season = ns.or(ss);

    if let Some(target_ep) = query.episode {
        if let Some(ep) = eff_ep {
            if ep != target_ep {
                return None;
            }
        }
        if let (Some(target_s), Some(found_s)) = (query.season, eff_season) {
            if found_s != target_s {
                return None;
            }
        }
    }

    // Strip embedded S01E01 suffix from simple_name so "繁体[ASS]街角魔族S01E01" scores 92 against "街角魔族"
    let clean_simple = re_trailing_ep_code()
        .replace_all(&item.simple_name, " ")
        .to_string();
    let mut best_rel = 0i32;
    for qv in query_variants {
        if qv.trim().is_empty() {
            continue;
        }
        best_rel = best_rel.max(score_title_relevance(&item.name, qv));
        best_rel = best_rel.max(score_title_relevance(&clean_simple, qv));
    }

    let mut score = if best_rel >= 80 {
        let mut s = 88;
        if ext == "ass" {
            s += 4;
        } else if ext == "srt" {
            s += 2;
        }
        if combined_meta.contains("双语") || combined_meta.contains("简") {
            s += 2;
        }
        s.min(95)
    } else if best_rel >= 50 {
        72 + if ext == "ass" { 4 } else { 0 }
    } else {
        best_rel.min(45)
    };

    // If searching a specific episode and candidate carries NO episode marker, demote so movies don't slip in
    if query.episode.is_some() && eff_ep.is_none() {
        score = (score - 35).max(10);
    }

    let language = if is_zh {
        if (lang_joined.contains("繁") || combined_meta.contains("繁体") || combined_meta.contains(".tc.") || combined_meta.contains(".cht."))
            && !(lang_joined.contains("简") || combined_meta.contains("简体") || combined_meta.contains(".sc.") || combined_meta.contains(".chs."))
        {
            "zh-Hant".to_string()
        } else {
            "zh-Hans".to_string()
        }
    } else {
        "en".to_string()
    };

    let filename = if item.name.trim().is_empty() {
        format!("{}.{ext}", item.simple_name.trim())
    } else {
        item.name.trim().to_string()
    };

    let id = if !item.cid.is_empty() {
        item.cid.clone()
    } else {
        item.url.clone()
    };

    Some(SubtitleCandidate {
        id,
        provider: "xunlei".to_string(),
        language,
        filename,
        download_url: item.url.clone(),
        score,
        rejected: false,
        rejection_reason: None,
        rejection_source: None,
    })
}

#[derive(Clone)]
pub struct XunleiProvider {
    http: Client,
}

impl XunleiProvider {
    pub fn new(http: Client) -> Self {
        Self { http }
    }

    async fn fetch_items(&self, q: &str) -> AppResult<Vec<XunleiItem>> {
        let resp = self
            .http
            .get("https://api-shoulei-ssl.xunlei.com/oracle/subtitle")
            .header("User-Agent", BROWSER_UA)
            .timeout(Duration::from_secs(8))
            .query(&[("name", q)])
            .send()
            .await?;
        if !resp.status().is_success() {
            return Ok(vec![]);
        }
        let parsed: XunleiResponse = resp.json().await.unwrap_or(XunleiResponse { data: vec![] });
        Ok(parsed.data)
    }
}

#[async_trait]
impl SubtitleProvider for XunleiProvider {
    fn name(&self) -> &'static str {
        "xunlei"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        // Xunlei subtitle oracle primarily indexes Chinese subtitles; skip during English-only search
        if query.is_english_only() {
            return Ok(vec![]);
        }
        let variants: Vec<String> = query
            .chinese_first_titles()
            .into_iter()
            .map(ToString::to_string)
            .collect();
        if variants.is_empty() {
            return Ok(vec![]);
        }

        let mut search_terms: Vec<String> = Vec::new();
        for v in variants.iter().take(3) {
            match (query.season, query.episode) {
                (Some(s), Some(e)) => {
                    search_terms.push(format!("{v} S{s:02}E{e:02}"));
                    if s == 1 {
                        search_terms.push(format!("{v} {e:02}"));
                    }
                }
                (None, Some(e)) => {
                    search_terms.push(format!("{v} {e:02}"));
                }
                _ => {
                    search_terms.push(v.clone());
                }
            }
        }

        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for term in search_terms.into_iter().take(3) {
            if let Ok(items) = self.fetch_items(&term).await {
                for item in items {
                    if let Some(cand) = score_xunlei_candidate(&item, query, &variants) {
                        if seen.insert(cand.id.clone()) {
                            out.push(cand);
                        }
                    }
                }
            }
            // Early exit once we already have strong qualifying hits
            if out.iter().filter(|c| c.score >= 85).count() >= 4 {
                break;
            }
        }

        out.sort_by(|a, b| b.score.cmp(&a.score));
        out.truncate(15);
        Ok(out)
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        let resp = self
            .http
            .get(&candidate.download_url)
            .header("User-Agent", BROWSER_UA)
            .timeout(Duration::from_secs(15))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "迅雷字幕下载失败 (HTTP {})",
                resp.status()
            )));
        }
        Ok(resp.bytes().await?.to_vec())
    }
}

// ---------------------------------------------------------------------------
// 6. Embedded Subtitle Extraction via ffprobe/ffmpeg + OpenAI/Ollama Translator
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    index: usize,
    codec_name: Option<String>,
    #[serde(default)]
    disposition: std::collections::HashMap<String, i64>,
    #[serde(default)]
    tags: std::collections::HashMap<String, String>,
}

// ---------------------------------------------------------------------------
// Kitsunekko.net — zero-config public Japanese anime subtitle archive
// (used as clean Japanese source track for LLM bilingual Chinese translation)
// ---------------------------------------------------------------------------

pub struct KitsunekkoProvider {
    http: Client,
}

struct KitsunekkoIndexCache {
    fetched_at: std::time::Instant,
    /// Pairs of `(folder_display_name, href_query_path)` e.g. `("Durarara!!x2 Ten", "/dirlist.php?dir=subtitles%2Fjapanese%2FDurarara%21%21x2+Ten%2F")`
    entries: Vec<(String, String)>,
}

fn kitsunekko_index_cache() -> &'static tokio::sync::RwLock<Option<KitsunekkoIndexCache>> {
    static CACHE: OnceLock<tokio::sync::RwLock<Option<KitsunekkoIndexCache>>> = OnceLock::new();
    CACHE.get_or_init(|| tokio::sync::RwLock::new(None))
}

fn normalize_kitsunekko_key(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '×' => 'x',
            '！' => '!',
            '？' => '?',
            other => other,
        })
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn score_kitsunekko_folder(folder_name: &str, queries: &[String], season: Option<i32>) -> i32 {
    let nf = normalize_kitsunekko_key(folder_name);
    if nf.is_empty() {
        return 0;
    }
    let mut best = 0i32;
    for q in queries {
        let nq = normalize_kitsunekko_key(q);
        if nq.len() < 3 {
            continue;
        }
        if nf == nq {
            // More specific sub-series match (e.g. `Durarara!!x2 Ten`) beats generic base title (`Durarara!!`)
            best = best.max(100 + (nf.len().min(25) as i32));
        } else if nf.contains(&nq) || nq.contains(&nf) {
            let shorter = nf.len().min(nq.len()) as i32;
            let longer = nf.len().max(nq.len()).max(1) as i32;
            let ratio = (shorter * 100) / longer;
            if shorter >= 4 && ratio >= 35 {
                best = best.max(60 + (ratio / 3));
            }
        }
    }
    // When searching Season 2+, gently boost folders carrying a matching season marker (e.g. `x2`, `2nd`, `s2`)
    if best >= 65 {
        if let Some(s) = season.filter(|&s| s >= 2) {
            let s_str = s.to_string();
            let has_season = nf.contains(&format!("x{s_str}"))
                || nf.contains(&format!("s{s_str}"))
                || nf.contains(&format!("season{s_str}"))
                || (s == 2 && (nf.contains("2nd") || nf.ends_with('2')));
            if has_season {
                best += 12;
            }
        }
    }
    best
}

fn percent_encode_kitsunekko_path(rel_path: &str) -> String {
    let bytes = rel_path.as_bytes();
    let mut out = String::with_capacity(bytes.len() + 32);
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        // Preserve already percent-encoded sequences like `%3F` in Kitsunekko hrefs (avoid `%253F` 404!)
        if b == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            out.push('%');
            out.push(bytes[i + 1] as char);
            out.push(bytes[i + 2] as char);
            i += 3;
            continue;
        }
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'/' => out.push(b as char),
            _ => {
                use std::fmt::Write;
                let _ = write!(&mut out, "%{b:02X}");
            }
        }
        i += 1;
    }
    out
}

fn decode_basic_html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

pub fn parse_kitsunekko_dirlist_folders(html: &str) -> Vec<(String, String)> {
    static RE_DIR: OnceLock<Regex> = OnceLock::new();
    let re = RE_DIR.get_or_init(|| {
        Regex::new(
            r#"(?i)href="(/dirlist\.php\?dir=subtitles%2Fjapanese%2F[^"]+)"[^>]*>(?:\s*<[^>]+>)*\s*([^<]+?)\s*(?:</[^>]+>\s*)*</a>"#,
        )
        .unwrap()
    });
    let mut out = Vec::new();
    for caps in re.captures_iter(html) {
        let href = caps[1].to_string();
        let name = decode_basic_html_entities(caps[2].trim());
        if !name.is_empty() && name != ".." {
            out.push((name, href));
        }
    }
    out
}

pub fn parse_kitsunekko_folder_files(html: &str) -> Vec<String> {
    static RE_FILE: OnceLock<Regex> = OnceLock::new();
    let re = RE_FILE.get_or_init(|| {
        Regex::new(r#"(?i)href="(subtitles/japanese/[^"]+\.(?:ass|ssa|srt|vtt|zip|rar|7z))""#)
            .unwrap()
    });
    let mut out = Vec::new();
    for caps in re.captures_iter(html) {
        let rel = decode_basic_html_entities(&caps[1]);
        if !out.iter().any(|x| x == &rel) {
            out.push(rel);
        }
    }
    out
}

impl KitsunekkoProvider {
    pub fn new(http: Client) -> Self {
        Self { http }
    }

    async fn load_directory_index(&self) -> AppResult<Vec<(String, String)>> {
        {
            let guard = kitsunekko_index_cache().read().await;
            if let Some(cached) = guard.as_ref() {
                if cached.fetched_at.elapsed() < std::time::Duration::from_secs(6 * 3600) {
                    return Ok(cached.entries.clone());
                }
            }
        }

        let resp = self
            .http
            .get("https://kitsunekko.net/dirlist.php?dir=subtitles%2Fjapanese%2F")
            .header("User-Agent", "Mozilla/5.0 (compatible; Jellint/1.0)")
            .timeout(Duration::from_secs(12))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Kitsunekko index returned HTTP {}",
                resp.status()
            )));
        }
        let html = resp.text().await?;
        let entries = parse_kitsunekko_dirlist_folders(&html);
        if !entries.is_empty() {
            let mut guard = kitsunekko_index_cache().write().await;
            *guard = Some(KitsunekkoIndexCache {
                fetched_at: std::time::Instant::now(),
                entries: entries.clone(),
            });
        }
        Ok(entries)
    }
}

#[async_trait]
impl SubtitleProvider for KitsunekkoProvider {
    fn name(&self) -> &'static str {
        "kitsunekko"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        let mut terms = Vec::new();
        if !query.title.trim().is_empty() {
            terms.push(query.title.trim().to_string());
        }
        for alt in &query.alt_titles {
            let t = alt.trim();
            if !t.is_empty() && !terms.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                terms.push(t.to_string());
            }
        }
        if terms.is_empty() {
            return Ok(vec![]);
        }

        let entries = self.load_directory_index().await?;
        let mut matched: Vec<(i32, String, String)> = entries
            .into_iter()
            .filter_map(|(name, href)| {
                let s = score_kitsunekko_folder(&name, &terms, query.season);
                (s >= 65).then_some((s, name, href))
            })
            .collect();
        matched.sort_by(|a, b| b.0.cmp(&a.0));
        matched.truncate(2);

        let mut results = Vec::new();
        for (folder_score, _folder_name, href) in matched {
            let folder_url = format!("https://kitsunekko.net{href}");
            let Ok(resp) = self
                .http
                .get(&folder_url)
                .header("User-Agent", "Mozilla/5.0 (compatible; Jellint/1.0)")
                .timeout(Duration::from_secs(12))
                .send()
                .await
            else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(html) = resp.text().await else {
                continue;
            };
            for rel_path in parse_kitsunekko_folder_files(&html) {
                let filename = rel_path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&rel_path)
                    .to_string();
                let lower = filename.to_lowercase();
                // Skip graphic Blu-ray SUP archives (cannot be parsed as text cues)
                if lower.contains(" sup") || lower.contains(".sup") || lower.contains("bd sup") {
                    continue;
                }
                let is_archive =
                    lower.ends_with(".zip") || lower.ends_with(".rar") || lower.ends_with(".7z");
                let (_, parsed_ep) = parse_episode_key_from_filename(&filename);

                // Filter single-episode files to match requested episode when specified
                let mut score = (folder_score.min(120) - 25).clamp(55, 90);
                if let Some(want_ep) = query.episode {
                    if let Some(ep) = parsed_ep {
                        if ep == want_ep {
                            score += 12;
                        } else if !is_archive {
                            continue;
                        }
                    } else if is_archive {
                        score += 4;
                    } else {
                        continue;
                    }
                }
                if lower.ends_with(".ass") {
                    score += 4;
                }
                if lower.contains("bd") || lower.contains("bluray") || lower.contains("ma10p") {
                    score += 3;
                }

                let download_url = format!(
                    "https://kitsunekko.net/{}",
                    percent_encode_kitsunekko_path(&rel_path)
                );
                results.push(SubtitleCandidate {
                    id: format!("kitsunekko:{rel_path}"),
                    provider: "kitsunekko".to_string(),
                    language: "ja".to_string(),
                    filename,
                    download_url,
                    score: score.min(100),
                    rejected: false,
                    rejection_reason: None,
                    rejection_source: None,
                });
            }
        }

        results.sort_by(|a, b| b.score.cmp(&a.score));
        results.truncate(12);
        Ok(results)
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        let resp = self
            .http
            .get(&candidate.download_url)
            .header("User-Agent", "Mozilla/5.0 (compatible; Jellint/1.0)")
            .timeout(Duration::from_secs(20))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Kitsunekko download returned HTTP {}",
                resp.status()
            )));
        }
        Ok(resp.bytes().await?.to_vec())
    }
}

/// Computes a deterministic cache path inside the project's data cache folder,
/// keyed by `media_id`, video byte size, and mtime so replaced video files auto-invalidate.
pub fn subtitle_cache_path(cache_dir: &Path, media_id: i64, video_path: &Path) -> PathBuf {
    let (size, mtime) = std::fs::metadata(video_path)
        .map(|m| {
            let secs = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            (m.len(), secs)
        })
        .unwrap_or((0, 0));
    cache_dir.join(format!("media_{media_id}_{size}_{mtime}.cues.json"))
}

/// Loads previously extracted (and possibly partially translated) cues from local cache.
pub fn load_cached_cues(cache_path: &Path) -> Option<Vec<DialogueCue>> {
    let raw = std::fs::read_to_string(cache_path).ok()?;
    let cues: Vec<DialogueCue> = serde_json::from_str(&raw).ok()?;
    (!cues.is_empty()).then_some(cues)
}

/// Atomically persists extracted cues and incremental translation progress to local cache.
pub fn save_cached_cues(cache_path: &Path, cues: &[DialogueCue]) -> AppResult<()> {
    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_path = cache_path.with_extension("json.tmp");
    let json = serde_json::to_string(cues)?;
    std::fs::write(&tmp_path, json)?;
    std::fs::rename(&tmp_path, cache_path)?;
    Ok(())
}

fn is_non_dialogue_subtitle_stream(s: &FfprobeStream) -> bool {
    if s.disposition.get("forced").copied().unwrap_or(0) != 0
        || s.disposition.get("comment").copied().unwrap_or(0) != 0
        || s.disposition.get("lyrics").copied().unwrap_or(0) != 0
    {
        return true;
    }
    let title = s
        .tags
        .get("title")
        .map(|v| v.to_lowercase())
        .unwrap_or_default();
    title.contains("forced")
        || title.contains("signs")
        || title.contains("songs")
        || title.contains("commentary")
        || title.contains("karaoke")
        || title.contains("特效")
        || title.contains("注释")
}

fn stream_frame_count(s: &FfprobeStream) -> i64 {
    s.tags
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("NUMBER_OF_FRAMES") || k.starts_with("NUMBER_OF_FRAMES-"))
        .and_then(|(_, v)| v.trim().parse::<i64>().ok())
        .unwrap_or(-1)
}

fn select_best_embedded_text_stream(streams: &[FfprobeStream]) -> Option<&FfprobeStream> {
    streams
        .iter()
        .filter(|s| {
            matches!(
                s.codec_name.as_deref().unwrap_or(""),
                "ass" | "ssa" | "subrip" | "srt" | "webvtt" | "mov_text"
            )
        })
        .filter(|s| !is_non_dialogue_subtitle_stream(s))
        .filter(|s| {
            let frames = stream_frame_count(s);
            frames < 0 || frames >= 40
        })
        .max_by_key(|s| {
            let lang = s
                .tags
                .get("language")
                .map(|v| v.to_lowercase())
                .unwrap_or_default();
            let lang_score = if lang == "eng" || lang == "en" {
                30i64
            } else if lang == "jpn" || lang == "ja" {
                25
            } else if lang.is_empty() || lang == "und" {
                15
            } else {
                10
            };
            let frames = stream_frame_count(s);
            let full_track_bonus = if frames >= 200 { 2i64 } else if frames >= 40 { 1 } else { 0 };
            let is_default = s.disposition.get("default").copied().unwrap_or(0);
            let title = s
                .tags
                .get("title")
                .map(|v| v.to_lowercase())
                .unwrap_or_default();
            let blu_bonus = if title.contains("blu") || title.contains("bd") {
                2i64
            } else {
                0
            };
            // Prefer language match, full dialogue track over sparse track, default, Blu-ray, earlier stream
            (
                lang_score,
                full_track_bonus,
                is_default,
                blu_bonus,
                frames.min(10_000),
                -(s.index as i64),
            )
        })
}

fn select_fallback_unknown_text_stream(streams: &[FfprobeStream]) -> Option<(usize, &FfprobeStream)> {
    streams
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            let codec = s.codec_name.as_deref().unwrap_or("");
            codec.is_empty() || codec.eq_ignore_ascii_case("unknown")
        })
        .filter(|(_, s)| !is_non_dialogue_subtitle_stream(s))
        .filter(|(_, s)| {
            let frames = stream_frame_count(s);
            frames >= 40
        })
        .max_by_key(|(_, s)| {
            let lang = s
                .tags
                .get("language")
                .map(|v| v.to_lowercase())
                .unwrap_or_default();
            let lang_score = if lang == "eng" || lang == "en" {
                30i64
            } else if lang == "jpn" || lang == "ja" {
                25
            } else if lang.is_empty() || lang == "und" {
                15
            } else {
                10
            };
            let frames = stream_frame_count(s);
            (lang_score, frames.min(10_000), -(s.index as i64))
        })
}

fn decode_ffprobe_packet_hex_dump(hex_dump: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for line in hex_dump.lines() {
        let Some((_, rest)) = line.split_once(':') else {
            continue;
        };
        // ffprobe prints 8 groups of 4 hex chars (`4461 6d6e ...`) followed by two spaces and ASCII preview
        let hex_part = rest.split("  ").next().unwrap_or(rest).trim();
        let hex_digits: String = hex_part
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .collect();
        let bytes = hex_digits.as_bytes();
        let mut i = 0;
        while i + 1 < bytes.len() {
            if let Ok(s) = std::str::from_utf8(&bytes[i..i + 2]) {
                if let Ok(b) = u8::from_str_radix(s, 16) {
                    out.push(b);
                }
            }
            i += 2;
        }
    }
    out
}

fn format_secs_to_ass_ts(secs: f64) -> String {
    let total_cs = (secs.max(0.0) * 100.0).round() as u64;
    let cs = total_cs % 100;
    let total_s = total_cs / 100;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

fn clean_raw_vtt_packet_text(raw: &str) -> String {
    static RE_TAGS: OnceLock<Regex> = OnceLock::new();
    let re = RE_TAGS.get_or_init(|| Regex::new(r"<[^>]+>").unwrap());
    let stripped = re.replace_all(raw, "");
    stripped
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Deserialize)]
struct FfprobePacket {
    pts_time: Option<String>,
    duration_time: Option<String>,
    data: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobePacketsOutput {
    #[serde(default)]
    packets: Vec<FfprobePacket>,
}

/// Extracts UTF-8 text subtitle cues from `D_WEBVTT/SUBTITLES` / `codec_name=unknown` MKV streams
/// (common on Disney+/Hulu WEB-DL releases) directly via `ffprobe -show_packets -show_data`.
fn extract_unknown_text_packets_via_ffprobe(
    video_path: &Path,
    sub_stream_pos: usize,
    pid_slot: Option<&std::sync::atomic::AtomicU32>,
) -> AppResult<Vec<DialogueCue>> {
    let sel = format!("s:{sub_stream_pos}");
    let child = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            &sel,
            "-show_entries",
            "packet=pts_time,duration_time,data",
            "-show_data",
            "-of",
            "json",
        ])
        .arg(video_path)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| AppError::Internal(format!("failed to invoke ffprobe for raw subtitle packets: {e}")))?;

    if let Some(slot) = pid_slot {
        slot.store(child.id(), std::sync::atomic::Ordering::SeqCst);
    }

    let output = child
        .wait_with_output()
        .map_err(|e| AppError::Internal(format!("failed waiting for ffprobe packet extraction: {e}")));

    if let Some(slot) = pid_slot {
        slot.store(0, std::sync::atomic::Ordering::SeqCst);
    }

    let output = output?;
    if !output.status.success() {
        return Err(AppError::Internal(
            "ffprobe failed to dump unknown embedded subtitle packets".to_string(),
        ));
    }

    let parsed: FfprobePacketsOutput = serde_json::from_slice(&output.stdout)?;
    let mut cues = Vec::new();
    let mut idx = 1usize;
    for pkt in parsed.packets {
        let Some(pts) = pkt.pts_time.as_deref().and_then(|s| s.parse::<f64>().ok()) else {
            continue;
        };
        let dur = pkt
            .duration_time
            .as_deref()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|d| *d > 0.05 && *d < 60.0)
            .unwrap_or(2.5);
        let Some(hex_data) = pkt.data.as_deref() else {
            continue;
        };
        let bytes = decode_ffprobe_packet_hex_dump(hex_data);
        if bytes.is_empty() {
            continue;
        }
        // Reject binary/graphical payloads (PGS/VobSub have high non-UTF8 or control byte ratio)
        let Ok(utf8) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let text = clean_raw_vtt_packet_text(utf8);
        if text.is_empty() {
            continue;
        }
        cues.push(DialogueCue {
            index: idx,
            start: format_secs_to_ass_ts(pts),
            end: format_secs_to_ass_ts(pts + dur),
            style: "Default".to_string(),
            original_text: text,
            translated_text: None,
            cultural_note: None,
        });
        idx += 1;
    }

    if cues.len() < 30 {
        return Err(AppError::BadRequest(format!(
            "提取出的内封未知文本字幕对白过少（仅 {} 条），已跳过",
            cues.len()
        )));
    }
    Ok(cues)
}

/// Extracts the best embedded text subtitle track (preferring English/Japanese) as ASS via ffmpeg,
/// with automatic fallback to `ffprobe` packet extraction for `D_WEBVTT/SUBTITLES` (`codec_name=unknown`)
/// tracks commonly found in Disney+/Hulu MKVs.
pub fn extract_embedded_text_cues_with_pid(
    video_path: &Path,
    pid_slot: Option<&std::sync::atomic::AtomicU32>,
) -> AppResult<Vec<DialogueCue>> {
    let probe = Command::new("ffprobe")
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
        .map_err(|e| AppError::Internal(format!("failed to invoke ffprobe: {e}")))?;

    if !probe.status.success() {
        return Err(AppError::Internal(
            "ffprobe failed to inspect embedded subtitle tracks".to_string(),
        ));
    }

    let parsed: FfprobeOutput = serde_json::from_slice(&probe.stdout)?;
    let Some(text_stream) = select_best_embedded_text_stream(&parsed.streams) else {
        if let Some((sub_pos, _)) = select_fallback_unknown_text_stream(&parsed.streams) {
            return extract_unknown_text_packets_via_ffprobe(video_path, sub_pos, pid_slot);
        }
        return Err(AppError::BadRequest(
            "未在视频中找到可提取的完整文本内封字幕轨（已自动跳过 Forced/特效轨与 PGS 图形字幕）"
                .to_string(),
        ));
    };

    let map_arg = format!("0:{}", text_stream.index);
    let child = Command::new("ffmpeg")
        .args(["-v", "quiet", "-i"])
        .arg(video_path)
        .args(["-vn", "-an", "-dn", "-map", &map_arg, "-f", "ass", "pipe:1"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| AppError::Internal(format!("failed to invoke ffmpeg: {e}")))?;

    if let Some(slot) = pid_slot {
        slot.store(child.id(), std::sync::atomic::Ordering::SeqCst);
    }

    let extract = child
        .wait_with_output()
        .map_err(|e| AppError::Internal(format!("failed waiting for ffmpeg: {e}")));

    if let Some(slot) = pid_slot {
        slot.store(0, std::sync::atomic::Ordering::SeqCst);
    }

    let extract = extract?;

    if !extract.status.success() {
        return Err(AppError::Internal(
            "ffmpeg failed to extract embedded subtitle stream".to_string(),
        ));
    }

    let ass_text = String::from_utf8_lossy(&extract.stdout);
    let cues = clean_ass_dialogues(&ass_text);
    if cues.len() < 30 {
        return Err(AppError::BadRequest(format!(
            "提取出的内封字幕有效对白过少（仅 {} 条，疑似 Forced/特效字幕轨），已跳过",
            cues.len()
        )));
    }
    Ok(cues)
}

pub fn extract_embedded_text_cues(video_path: &Path) -> AppResult<Vec<DialogueCue>> {
    extract_embedded_text_cues_with_pid(video_path, None)
}

#[derive(Clone)]
pub struct OpenAiSubtitleTranslator {
    http: Client,
    settings: SubtitleSettings,
    rr_cursor: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    db: Option<crate::db::Database>,
}

#[derive(Debug, Deserialize)]
struct ChatUsage {
    #[serde(default)]
    prompt_tokens: Option<i64>,
    #[serde(default)]
    completion_tokens: Option<i64>,
    #[serde(default)]
    total_tokens: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
    #[serde(default)]
    usage: Option<ChatUsage>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}

#[derive(Debug, Deserialize)]
struct ChatMessage {
    content: String,
}

#[derive(Debug, Deserialize)]
struct TranslatedBatchItem {
    index: usize,
    text: String,
    #[serde(default)]
    note: Option<String>,
}

impl OpenAiSubtitleTranslator {
    pub fn new(http: Client, settings: SubtitleSettings) -> Self {
        Self {
            http,
            settings,
            rr_cursor: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            db: None,
        }
    }

    pub fn with_db(mut self, db: crate::db::Database) -> Self {
        self.db = Some(db);
        self
    }

    fn ordered_endpoints_for_batch(&self) -> Vec<crate::domain::ResolvedLlmEndpoint> {
        let mut eps = self.settings.resolved_llm_endpoints();
        if eps.len() > 1 && self.settings.llm_routing_strategy == "round_robin" {
            let offset = self
                .rr_cursor
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                % eps.len();
            eps.rotate_left(offset);
        }
        eps
    }

    pub async fn test_connection(&self) -> AppResult<String> {
        let eps = self.settings.resolved_llm_endpoints();
        if eps.is_empty() {
            return Err(AppError::BadRequest(
                "请先配置至少一个 LLM Base URL 和模型名称".to_string(),
            ));
        }

        // Deduplicate connectivity checks by (base_url, api_key)
        let mut tested: std::collections::HashMap<(String, String), Result<(), String>> =
            std::collections::HashMap::new();
        let mut ok_models: Vec<String> = Vec::new();
        let mut failed_models: Vec<String> = Vec::new();

        for ep in &eps {
            let pair = (ep.base_url.clone(), ep.api_key.clone());
            let status = if let Some(cached) = tested.get(&pair) {
                cached.clone()
            } else {
                let mut req = self
                    .http
                    .get(format!("{}/models", ep.base_url))
                    .timeout(Duration::from_secs(12));
                if !ep.api_key.is_empty() {
                    req = req.bearer_auth(&ep.api_key);
                }
                let res = match req.send().await {
                    Ok(resp) if resp.status().is_success() => Ok(()),
                    Ok(resp) => Err(format!("HTTP {}", resp.status())),
                    Err(e) => Err(e.to_string()),
                };
                tested.insert(pair, res.clone());
                res
            };

            match status {
                Ok(()) => ok_models.push(ep.label.clone()),
                Err(e) => failed_models.push(format!("{} ({e})", ep.label)),
            }
        }

        if ok_models.is_empty() {
            return Err(AppError::Upstream(format!(
                "全部 LLM 端点连接失败：{}",
                failed_models.join("；")
            )));
        }

        let strategy_zh = if self.settings.llm_routing_strategy == "round_robin" {
            "轮询分摊"
        } else {
            "主备切换"
        };
        if failed_models.is_empty() {
            Ok(format!(
                "已连通 {}/{} 个模型（{}）：{}",
                ok_models.len(),
                eps.len(),
                strategy_zh,
                ok_models.join("、")
            ))
        } else {
            Ok(format!(
                "已连通 {}/{} 个模型（{}）：{}；异常：{}",
                ok_models.len(),
                eps.len(),
                strategy_zh,
                ok_models.join("、"),
                failed_models.join("；")
            ))
        }
    }

    /// Translates a batch of cleaned dialogue cues into Simplified Chinese with optional cultural notes.
    /// Supports multi-model failover / round-robin load spreading with per-model 429 cooldown isolation,
    /// retries for transient 5xx/timeouts, and recursive batch-splitting fallback.
    pub fn translate_batch<'a>(
        &'a self,
        media_title: &'a str,
        cues: &'a mut [DialogueCue],
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = AppResult<()>> + Send + 'a>> {
        Box::pin(async move {
            if cues.is_empty() {
                return Ok(());
            }

            let endpoints = self.ordered_endpoints_for_batch();
            if endpoints.is_empty() {
                return Err(AppError::BadRequest(
                    "请先在「设置 → 字幕与 LLM」中配置至少一个模型".to_string(),
                ));
            }

            let max_rounds: u32 = if endpoints.len() > 1 { 2 } else { 3 };
            let mut last_err: Option<AppError> = None;

            for round in 0..max_rounds {
                if let Err(msg) = llm_guard::check_available(&self.settings) {
                    return Err(AppError::Upstream(msg));
                }

                let mut tried_any = false;
                for ep in &endpoints {
                    if llm_guard::check_endpoint_available(&self.settings, &ep.key).is_err() {
                        continue;
                    }
                    tried_any = true;
                    match self
                        .translate_batch_once_on(ep, media_title, cues)
                        .await
                    {
                        Ok(()) => return Ok(()),
                        Err(err) => {
                            // If ALL configured models are now cooling down, abort immediately to preserve checkpoint
                            if llm_guard::is_tripped(&self.settings) {
                                return Err(err);
                            }
                            tracing::warn!(
                                round = round + 1,
                                model = %ep.label,
                                batch_len = cues.len(),
                                error = %err,
                                "LLM subtitle batch failed on model, failing over to next available model"
                            );
                            last_err = Some(err);
                        }
                    }
                }

                if !tried_any || llm_guard::is_tripped(&self.settings) {
                    if let Err(msg) = llm_guard::check_available(&self.settings) {
                        return Err(AppError::Upstream(msg));
                    }
                    break;
                }

                if round + 1 < max_rounds {
                    let delay_ms = 1500 * u64::from(round + 1);
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
            }

            // If retries failed across models and batch can still be halved, split and translate each half independently
            if cues.len() > 4 && !llm_guard::is_tripped(&self.settings) {
                let mid = cues.len() / 2;
                tracing::warn!(
                    batch_len = cues.len(),
                    left = mid,
                    right = cues.len() - mid,
                    "splitting slow/failing LLM subtitle batch in half"
                );
                let (left, right) = cues.split_at_mut(mid);
                self.translate_batch(media_title, left).await?;
                self.translate_batch(media_title, right).await?;
                return Ok(());
            }

            Err(last_err.unwrap_or_else(|| {
                AppError::Upstream("LLM translation failed after retries".to_string())
            }))
        })
    }

    async fn translate_batch_once_on(
        &self,
        ep: &crate::domain::ResolvedLlmEndpoint,
        media_title: &str,
        cues: &mut [DialogueCue],
    ) -> AppResult<()> {
        let notes_instruction = if self.settings.llm_cultural_notes {
            "If a cue contains an untranslatable pun, slang, or cultural reference, include a concise Chinese `note` (<=25 chars) for top-of-screen display; otherwise set `note` to null."
        } else {
            "Always set `note` to null."
        };

        let system_prompt = format!(
            "You are a professional fansub translator translating subtitles for '{media_title}' into natural Simplified Chinese. \
             Preserve tone and context across consecutive lines. Avoid trailing periods on single-sentence dialogue. \
             {notes_instruction} \
             Return ONLY a valid JSON array of objects: [{{\"index\": 1, \"text\": \"...\", \"note\": null}}]."
        );

        let user_items: Vec<_> = cues
            .iter()
            .map(|c| json!({ "index": c.index, "text": c.original_text }))
            .collect();

        let user_content = serde_json::to_string(&user_items)?;
        let body = json!({
            "model": ep.model,
            "temperature": 0.2,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_content }
            ]
        });

        if let Err(msg) = llm_guard::check_endpoint_available(&self.settings, &ep.key) {
            return Err(AppError::Upstream(msg));
        }
        llm_guard::pace_endpoint(&self.settings, &ep.key).await;

        let started = std::time::Instant::now();
        let mut req = self
            .http
            .post(format!("{}/chat/completions", ep.base_url))
            .timeout(Duration::from_secs(45))
            .json(&body);
        if !ep.api_key.is_empty() {
            req = req.bearer_auth(&ep.api_key);
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                let latency_ms = started.elapsed().as_millis() as i64;
                let msg: String = e.to_string().chars().take(160).collect();
                llm_guard::record_endpoint_error(&self.settings, &ep.key, None, &msg);
                if let Some(ref db) = self.db {
                    let _ = db
                        .record_llm_usage(
                            "translate",
                            &ep.model,
                            &ep.base_url,
                            Some(media_title),
                            0,
                            0,
                            0,
                            false,
                            latency_ms,
                            "error",
                            Some(&msg),
                        )
                        .await;
                }
                return Err(e.into());
            }
        };
        let latency_ms = started.elapsed().as_millis() as i64;
        if !resp.status().is_success() {
            let status = resp.status();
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
                if let Some(ref db) = self.db {
                    let short: String = msg.chars().take(160).collect();
                    let _ = db
                        .record_llm_usage(
                            "translate",
                            &ep.model,
                            &ep.base_url,
                            Some(media_title),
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
                return Err(AppError::Upstream(format!("[{}] {msg}", ep.label)));
            }
            let preview: String = raw_body.trim().chars().take(200).collect();
            let err_text = if preview.is_empty() {
                format!("[{}] LLM translation request failed with HTTP {status}", ep.label)
            } else {
                format!(
                    "[{}] LLM translation request failed with HTTP {status} ({preview})",
                    ep.label
                )
            };
            llm_guard::record_endpoint_error(
                &self.settings,
                &ep.key,
                Some(status.as_u16()),
                &err_text,
            );
            if let Some(ref db) = self.db {
                let short: String = err_text.chars().take(160).collect();
                let _ = db
                    .record_llm_usage(
                        "translate",
                        &ep.model,
                        &ep.base_url,
                        Some(media_title),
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
            return Err(AppError::Upstream(err_text));
        }

        llm_guard::record_endpoint_success(&ep.key);

        let parsed: ChatCompletionResponse = resp.json().await?;
        let raw_content = parsed
            .choices
            .first()
            .map(|c| c.message.content.trim())
            .ok_or_else(|| AppError::Upstream(format!("[{}] LLM returned empty choices", ep.label)))?;

        // Record actual OpenAI `usage` tokens when returned, or estimate from character lengths
        if let Some(ref db) = self.db {
            let (pt, ct, tt, est) = match parsed.usage {
                Some(u) if u.total_tokens.unwrap_or(0) > 0 || u.prompt_tokens.unwrap_or(0) > 0 => {
                    let p = u.prompt_tokens.unwrap_or(0);
                    let c = u.completion_tokens.unwrap_or(0);
                    let t = u.total_tokens.unwrap_or(p + c).max(p + c);
                    (p, c, t, false)
                }
                _ => {
                    let p = ((system_prompt.chars().count() + user_content.chars().count()) as f64 / 3.5).ceil() as i64;
                    let c = (raw_content.chars().count() as f64 / 2.2).ceil() as i64;
                    (p, c, p + c, true)
                }
            };
            let _ = db
                .record_llm_usage(
                    "translate",
                    &ep.model,
                    &ep.base_url,
                    Some(media_title),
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

        let json_slice = raw_content
            .find('[')
            .and_then(|start| raw_content.rfind(']').map(|end| &raw_content[start..=end]))
            .unwrap_or(raw_content);

        let items: Vec<TranslatedBatchItem> = serde_json::from_str(json_slice)?;
        let mut applied = 0usize;
        for item in items {
            if let Some(cue) = cues.iter_mut().find(|c| c.index == item.index) {
                if !item.text.trim().is_empty() {
                    cue.translated_text = Some(item.text);
                    cue.cultural_note = item.note.filter(|n| !n.trim().is_empty());
                    applied += 1;
                }
            }
        }
        if applied == 0 {
            return Err(AppError::Upstream(format!(
                "[{}] LLM 返回了空翻译结果（未匹配到任何对白编号）",
                ep.label
            )));
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_chinese_ass_and_preferred_episode_highest() {
        let ep1_en = score_subtitle_entry("Show.S01E01.eng.srt", Some(2)).unwrap().0;
        let ep2_zh = score_subtitle_entry("Show.S01E02.chs.ass", Some(2)).unwrap().0;
        let ep1_zh = score_subtitle_entry("Show.S01E01.chs.ass", Some(2)).unwrap().0;
        assert!(ep2_zh > ep1_zh);
        assert!(ep1_zh > ep1_en);
        assert_eq!(
            parse_episode_key_from_filename("[AI-Raws] 刀語 #05 (BD HEVC 1920x1080)[E0BF847F].mkv"),
            (None, Some(5))
        );
        assert_eq!(
            parse_episode_key_from_filename(
                "[AI-Raws] ベルセルク 黄金時代篇 MEMORIAL EDITION #13 (BD HEVC 2560x1088 FLAC)[E0CA6CBB].mkv"
            ),
            (None, Some(13))
        );

        // Regression test for ffprobe WebVTT-in-MKV (`codec_name=unknown`) packet hex decoding
        let dump = "\n00000000: 3c69 3e44 616d 6e20 6974 213c 2f69 3e20  <i>Damn it!</i> \n00000010: 6f6b 6179 3f                             okay?\n";
        let decoded = decode_ffprobe_packet_hex_dump(dump);
        assert_eq!(
            clean_raw_vtt_packet_text(std::str::from_utf8(&decoded).unwrap()),
            "Damn it! okay?"
        );
        assert_eq!(format_secs_to_ass_ts(9.301), "0:00:09.30");
    }

    #[test]
    fn extracts_7z_subtitle_archive_when_7z_available() {
        let dir = tempfile::tempdir().unwrap();
        let sub_path = dir.path().join("demo.chs.ass");
        std::fs::write(&sub_path, "[Script Info]\nTitle: Demo\n").unwrap();
        let archive_path = dir.path().join("sub.7z");

        let ok = Command::new("7z")
            .args(["a", "-y"])
            .arg(&archive_path)
            .arg(&sub_path)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            return;
        }

        let raw = std::fs::read(&archive_path).unwrap();
        let (ext, content) = extract_best_subtitle(&raw, "sub.7z", None).unwrap();
        assert_eq!(ext, "ass");
        assert!(String::from_utf8_lossy(&content).contains("Title: Demo"));
    }

    #[test]
    fn saves_and_loads_subtitle_cue_cache_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let fake_video = dir.path().join("movie.mkv");
        std::fs::write(&fake_video, b"fake video bytes").unwrap();

        let cache_dir = dir.path().join("cache").join("subtitles");
        let cache_path = subtitle_cache_path(&cache_dir, 42, &fake_video);
        assert!(load_cached_cues(&cache_path).is_none());

        let cues = vec![DialogueCue {
            index: 1,
            start: "0:00:01.00".to_string(),
            end: "0:00:03.00".to_string(),
            style: "Default".to_string(),
            original_text: "Hello world".to_string(),
            translated_text: Some("你好世界".to_string()),
            cultural_note: None,
        }];
        save_cached_cues(&cache_path, &cues).unwrap();

        let loaded = load_cached_cues(&cache_path).unwrap();
        assert_eq!(loaded, cues);
    }

    #[test]
    fn parses_r3sub_html_and_converts_trad_to_simp() {
        let html = r#"
            <div class="col-sm-10 col-md-10">
                <a href="show.php?id=uACe7w15648" class="movie__title link--huge">記憶拼圖</a>
                <p class="movie__option">Memento (2000)</p>
                <p class="movie__option bbb">
                    <a href="https://www.imdb.com/title/tt0209144/" target="_blank">8.4</a>
                </p>
            </div>
            <aside class="sidebar">
                <a href="show.php?id=rx2eqz23573">奧德賽 The Odyssey</a>
            </aside>
        "#;
        let cards = parse_r3sub_search_cards(html);
        assert_eq!(cards.len(), 1, "sidebar link must be ignored");
        assert_eq!(cards[0].id, "uACe7w15648");
        assert_eq!(cards[0].title, "記憶拼圖");
        assert_eq!(cards[0].original_title.as_deref(), Some("Memento (2000)"));
        assert_eq!(cards[0].imdb_id.as_deref(), Some("tt0209144"));

        assert!(is_likely_batch_torrent("[Erai-raws] Tengoku Daimakyou - 01 ~ 13 [720p]"));
        assert!(is_likely_batch_torrent("[Sav1or] Spy Kyoushitsu Season 1 [Batch]"));
        assert!(!is_likely_batch_torrent("[SubsPlease] Spy Classroom - 12 (1080p)"));

        if let Some(converted) = convert_trad_to_simp_bytes("繁體字幕測試".as_bytes()) {
            let s = String::from_utf8_lossy(&converted);
            assert!(s.contains("繁体字幕测试"), "got: {s}");
        }
    }

    #[test]
    fn title_relevance_enforces_boundaries_and_rejects_tokyo_ghoul_for_shiki() {
        // Must strictly reject Tokyo Ghoul ("东京食尸鬼") when searching for "尸鬼"
        assert!(
            score_title_relevance(
                "【动漫国字幕组】[东京喰种√A / 东京食尸鬼√A][01-12][BDRip][1080P][MP4]",
                "尸鬼"
            ) <= 20
        );
        // Must reject partial English word collisions
        assert!(score_title_relevance("Supergirl.S01E01.1080p.WEB-DL", "Up") <= 20);
        assert!(score_title_relevance("Sherlock.S01E01.1080p.BluRay", "Her") <= 20);

        // Must accept genuine delimited matches
        assert!(score_title_relevance("[ANK-Raws] Shiki / 尸鬼 (BDrip 1920x1080)", "尸鬼") >= 85);
        assert!(score_title_relevance("【龙猫】My Neighbor Totoro (1988)", "龙猫") >= 85);
        assert!(score_title_relevance("Chernobyl - S01 (2019 2160p DV HDR)", "Chernobyl") >= 85);
        assert!(score_title_relevance("My.Neighbor.Totoro.1988.1080p.BluRay", "My Neighbor Totoro") >= 85);
    }

    #[test]
    fn extracts_all_subtitles_from_multi_episode_zip_and_parses_episodes() {
        use std::io::Write;
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            for ep in 1..=5 {
                zip.start_file(format!("Chernobyl_S01E{ep:02}.chs.ass"), opts)
                    .unwrap();
                zip.write_all(format!("[Script Info]\nTitle: Ep{ep} CHS\n").as_bytes())
                    .unwrap();
                zip.start_file(format!("Chernobyl_S01E{ep:02}.eng.srt"), opts)
                    .unwrap();
                zip.write_all(format!("1\n00:00:01,000 --> 00:00:02,000\nEp{ep} EN\n").as_bytes())
                    .unwrap();
            }
            // Add macOS junk file that should be ignored
            zip.start_file("__MACOSX/._Chernobyl_S01E01.chs.ass", opts)
                .unwrap();
            zip.write_all(b"junk").unwrap();
            zip.finish().unwrap();
        }
        let raw = cursor.into_inner();

        let zh_all = extract_all_subtitles(&raw, "Chernobyl.S01.zip", false).unwrap();
        assert_eq!(zh_all.len(), 10);
        // Top 5 should be .chs.ass files
        assert!(zh_all[0].filename.ends_with(".chs.ass"));

        // Verify episode parsing across diverse conventions
        assert_eq!(
            parse_episode_key_from_filename("Chernobyl_S01E03.chs.ass"),
            (Some(1), Some(3))
        );
        assert_eq!(
            parse_episode_key_from_filename("Season 2/04.eng.srt"),
            (Some(2), Some(4))
        );
        assert_eq!(
            parse_episode_key_from_filename("Chernobyl.1x05.WEBRip.srt"),
            (Some(1), Some(5))
        );
        assert_eq!(
            parse_episode_key_from_filename("EP02.chs.srt"),
            (None, Some(2))
        );
        assert_eq!(
            parse_episode_key_from_filename("Cowboy Bebop 01.mkv"),
            (None, Some(1))
        );
        assert_eq!(
            parse_episode_key_from_filename("死亡笔记-12.mkv"),
            (None, Some(12))
        );
        assert_eq!(
            parse_episode_key_from_filename("Interlude OVA [02 of 03] [DVDRip].mkv"),
            (None, Some(2))
        );

        // When prefer_english = true, .eng.srt scores higher than .chs.ass
        let en_all = extract_all_subtitles(&raw, "Chernobyl.S01.zip", true).unwrap();
        assert!(en_all[0].filename.ends_with(".eng.srt"));
    }

    #[test]
    fn embedded_stream_selector_skips_forced_default_track_and_picks_full_dialogue() {
        let mut forced_tags = std::collections::HashMap::new();
        forced_tags.insert("language".into(), "ita".into());
        forced_tags.insert("title".into(), "Forced".into());
        forced_tags.insert("NUMBER_OF_FRAMES".into(), "23".into());
        let mut forced_disp = std::collections::HashMap::new();
        forced_disp.insert("default".into(), 1);

        let mut full_tags = std::collections::HashMap::new();
        full_tags.insert("language".into(), "ita".into());
        full_tags.insert("NUMBER_OF_FRAMES".into(), "1294".into());

        let streams = vec![
            FfprobeStream {
                index: 5,
                codec_name: Some("hdmv_pgs_subtitle".into()),
                disposition: std::collections::HashMap::new(),
                tags: std::collections::HashMap::new(),
            },
            FfprobeStream {
                index: 6,
                codec_name: Some("subrip".into()),
                disposition: std::collections::HashMap::new(),
                tags: full_tags,
            },
            FfprobeStream {
                index: 7,
                codec_name: Some("subrip".into()),
                disposition: forced_disp,
                tags: forced_tags,
            },
        ];

        let picked = select_best_embedded_text_stream(&streams).unwrap();
        assert_eq!(picked.index, 6, "must skip Forced default track #7 and pick full track #6");
    }

    #[test]
    fn xunlei_scorer_accepts_exact_chinese_anime_and_rejects_wrong_episode_or_movie() {
        let q = SubtitleSearchQuery {
            tmdb_id: Some(88806),
            imdb_id: None,
            media_type: Some("tv".into()),
            title: "まちカドまぞく".into(),
            alt_titles: vec!["街角魔族".into()],
            season: Some(1),
            episode: Some(1),
            languages: vec!["zh-Hans".into(), "zh-Hant".into()],
        };
        let variants = vec!["街角魔族".to_string(), "まちカドまぞく".to_string()];

        let good = XunleiItem {
            cid: "abc1".into(),
            url: "https://subtitle.v.geilijiasu.com/17/54/abc1.ass".into(),
            ext: "ass".into(),
            name: "Machikado Mazoku - 01.[Airota&Nekomoe kissaten].TC.ass".into(),
            simple_name: "繁体[ASS]街角魔族S01E01".into(),
            languages: vec!["繁体".into()],
        };
        let c = score_xunlei_candidate(&good, &q, &variants).unwrap();
        assert!(c.score >= 90, "expected >=90, got {}", c.score);
        assert_eq!(c.language, "zh-Hant");

        // Wrong episode must be filtered out completely
        let wrong_ep = XunleiItem {
            name: "Machikado Mazoku - 05.ass".into(),
            simple_name: "简体[ASS]街角魔族S01E05".into(),
            ..good.clone()
        };
        assert!(score_xunlei_candidate(&wrong_ep, &q, &variants).is_none());

        // Wrong unrelated movie ("Stigmata.srt") must score <= 45
        let q2 = SubtitleSearchQuery {
            tmdb_id: Some(38112),
            imdb_id: None,
            media_type: Some("tv".into()),
            title: "The Qwaser of Stigmata".into(),
            alt_titles: vec![],
            season: Some(1),
            episode: Some(1),
            languages: vec!["zh-Hans".into()],
        };
        let wrong_movie = XunleiItem {
            cid: "bad1".into(),
            url: "https://subtitle.v.geilijiasu.com/00/00/bad1.srt".into(),
            ext: "srt".into(),
            name: "Stigmata.srt".into(),
            simple_name: "简体[SRT]Stigmata".into(),
            languages: vec!["简体".into()],
        };
        let bad = score_xunlei_candidate(&wrong_movie, &q2, &[q2.title.clone()]).unwrap();
        assert!(bad.score <= 45, "unrelated movie must stay <=45, got {}", bad.score);
    }

    #[test]
    fn multilingual_query_prioritizes_english_for_english_search_and_normalizes_rejection_key() {
        let q = SubtitleSearchQuery {
            tmdb_id: Some(49734),
            imdb_id: Some("tt0140644".into()),
            media_type: Some("movie".into()),
            title: "宇宙戦艦ヤマト 完結編".into(),
            alt_titles: vec![
                "宇宙战舰大和号 完结篇".into(),
                "Final Yamato".into(),
                "Space Battleship Yamato: Final Chapter".into(),
            ],
            season: None,
            episode: None,
            languages: vec!["en".into()],
        };
        assert!(q.is_english_only());
        assert_eq!(q.preferred_english_title(), "Final Yamato");
        assert_eq!(q.english_titles()[0], "Final Yamato");
        assert_eq!(q.chinese_first_titles()[0], "宇宙战舰大和号 完结篇");
        assert!(
            q.best_title_relevance("Final.Yamato.1983.1080p.BluRay.srt") >= 80,
            "English release should match multilingual query even when primary title is Japanese"
        );
        assert_eq!(
            canonical_subtitle_rejection_key("SubDL", "12345", "https://dl.subdl.com/sub.zip?token=abc"),
            "subdl:12345"
        );
        assert_eq!(
            canonical_subtitle_rejection_key(
                "r3sub",
                "https://r3sub.com/dl?id=9",
                "https://r3sub.com/dl?id=9&sig=xyz"
            ),
            "r3sub:https://r3sub.com/dl"
        );
    }

    #[test]
    fn parses_underscore_kiva_episodes_sub_series_and_kitsunekko_html() {
        assert_eq!(
            parse_episode_key_from_filename(
                "Season 18/[Johnny-subs]_Kamen_Rider_Kiva_37_BDrip_[X264.Aac(Jpn).Sub(Fre).Chap].mkv"
            ),
            (Some(18), Some(37))
        );
        assert_eq!(
            parse_episode_key_from_filename("Season 36/[I.S.S.] Kamen Rider Zeztz 45 FHD.mp4"),
            (Some(36), Some(45))
        );
        assert_eq!(
            parse_episode_key_from_filename("[VCB-Studio] Durarara!!×2 Ten [Ma10p_1080p]/13.mkv"),
            (Some(2), Some(13))
        );

        let subs = extract_sub_series_title_from_path(Path::new(
            "/mnt/NAS/media/Show/Kamen.Rider(1971)/Season 36/[MagicStar] Kamen Rider Zeztz EP42 [WEBDL] [1080p].mkv",
        ));
        assert!(
            subs.iter().any(|s| s.eq_ignore_ascii_case("Kamen Rider Zeztz")),
            "expected Kamen Rider Zeztz in {subs:?}"
        );

        let dir_html = r#"<tr><td colspan="2"><a href="/dirlist.php?dir=subtitles%2Fjapanese%2FDurarara%21%21x2+Ten%2F" class=""><strong>Durarara!!x2 Ten</strong> </a></td></tr>
        <tr><td colspan="2"><a href="/dirlist.php?dir=subtitles%2Fjapanese%2FKore+wa+Zombie+Desu+ka%3F%2F" class=""><strong>Kore wa Zombie Desu ka?</strong> </a></td></tr>"#;
        let folders = parse_kitsunekko_dirlist_folders(dir_html);
        assert_eq!(folders.len(), 2);
        assert!(
            score_kitsunekko_folder(&folders[0].0, &["Durarara!!".into(), "Durarara!!×2 Ten".into()], Some(2))
                > score_kitsunekko_folder("Durarara!!", &["Durarara!!".into(), "Durarara!!×2 Ten".into()], Some(2))
        );

        let file_html = r#"<a href="subtitles/japanese/Durarara!!x2 Ten/[Kamigami] Durarara!! X2 - 13 [BD 1080p x265 Ma10p FLAC].jpn.ass">x</a>"#;
        let files = parse_kitsunekko_folder_files(file_html);
        assert_eq!(files.len(), 1);

        // Preserve existing `%3F` in Kitsunekko paths (do not double-encode into `%253F`)
        assert_eq!(
            percent_encode_kitsunekko_path(
                "subtitles/japanese/Kore wa Zombie Desu ka%3F/Kore wa Zombie Desu ka (01-12) (Webrip).zip"
            ),
            "subtitles/japanese/Kore%20wa%20Zombie%20Desu%20ka%3F/Kore%20wa%20Zombie%20Desu%20ka%20%2801-12%29%20%28Webrip%29.zip"
        );

        // Regression test: decompress >128KB payload through `xz -dc` without 64KB pipe deadlock
        if let Some(compressed) = run_piped_command(
            "xz",
            &["-c"],
            &"[Script Info]\nTitle: Large\n".repeat(8_000).into_bytes(),
        ) {
            let extracted = extract_all_subtitles(&compressed, "large.ass.xz", true).unwrap();
            assert_eq!(extracted.len(), 1);
            assert!(extracted[0].bytes.len() > 150_000);
        }
    }
}
