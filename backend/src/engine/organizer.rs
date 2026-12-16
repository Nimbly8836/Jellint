use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use crate::domain::{MediaItem, OrganizerSettings};
use crate::error::AppResult;

fn re_trailing_year_parens() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[\s._-]*[(（]\s*(?:19|20)\d{2}\s*[)）]\s*$").unwrap())
}

fn re_fullwidth_year_parens() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"（\s*((?:19|20)\d{2})\s*）").unwrap())
}

const VIDEO_EXTENSIONS: &[&str] = &["mkv", "mp4", "avi", "mov", "m4v", "ts", "webm", "wmv"];

pub fn is_video_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| VIDEO_EXTENSIONS.contains(&ext.to_lowercase().as_str()))
        .unwrap_or(false)
}

fn re_extra_ep_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s._\-\[\(])(?:ncop\d*|nced\d*|op\d*|ed\d*|pv\d*|cm\d*|sp\d*|menu\d*|iv\d*|preview|teaser|creditless|trailer|sample)(?:[\s._\-\]\)]|$)")
            .unwrap()
    })
}

pub fn is_sample_or_extra(path: &Path) -> bool {
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let lower = fname.to_lowercase();
    let stem_lower = path
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();

    if lower.contains("sample")
        || lower.contains("trailer")
        || lower.contains("ncop")
        || lower.contains("nced")
        || lower.contains("creditless")
        || lower.contains("ノンクレジット")
        || lower.contains("ノンテロップ")
        || lower.contains("インタビュー")
        || lower.contains("プロモーション")
        || lower.contains("特典")
        || lower.contains("花絮")
        || lower.contains("预告")
        || lower.contains("彩蛋")
        || stem_lower == "menu"
        || re_extra_ep_tag().is_match(&stem_lower)
    {
        return true;
    }

    // Also inspect parent directory components for extras/specials/bonus folders
    if let Some(parent) = path.parent() {
        for comp in parent.components() {
            let seg = comp.as_os_str().to_string_lossy().to_lowercase();
            let trimmed = seg.trim();
            if matches!(
                trimmed,
                "sp" | "sps"
                    | "specials"
                    | "extras"
                    | "extra"
                    | "bonus"
                    | "featurettes"
                    | "trailers"
                    | "menu"
                    | "pv"
                    | "cm"
                    | "ncop"
                    | "nced"
                    | "season 0"
                    | "season 00"
                    | "season00"
                    | "season0"
            ) || trimmed.contains("特典")
                || trimmed.contains("ncop")
                || trimmed.contains("nced")
                || trimmed.contains("easter egg")
                || trimmed.contains("blu-ray menu")
                || trimmed.contains("みにアニメ")
                || trimmed.contains("behind the scenes")
                || trimmed.contains("deleted scenes")
                || trimmed.contains("花絮")
            {
                return true;
            }
        }
    }

    false
}

fn re_multi_dots() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\.{2,}").unwrap())
}

/// Terminal-friendly filename sanitizer:
/// - Strips redundant trailing `(YYYY)` / `（YYYY）`
/// - Converts fullwidth/Chinese punctuation and whitespace to ASCII `.` or `()`
/// - Strips decorative CJK quotes/exclamation/question marks
/// - Produces zero spaces and zero fullwidth punctuation
pub fn sanitize_filename(input: &str) -> String {
    let without_trailing_year = re_trailing_year_parens().replace(input.trim(), "");
    let normalized_year_parens =
        re_fullwidth_year_parens().replace_all(&without_trailing_year, "($1)");

    let mapped: String = normalized_year_parens
        .chars()
        .filter_map(|c| match c {
            // Strip decorative punctuation and illegal path symbols
            '!' | '?' | '！' | '？' | '"' | '\'' | '“' | '”' | '‘' | '’' | '《' | '》'
            | '「' | '」' | '『' | '』' | '*' | '<' | '>' => None,
            // Normalize fullwidth parentheses/brackets to ASCII
            '（' => Some('('),
            '）' => Some(')'),
            '【' | '［' => Some('['),
            '】' | '］' => Some(']'),
            // Replace whitespace, path separators, and Chinese separators with '.'
            ' ' | '\t' | '\n' | '\r' | '\u{3000}' | '/' | '\\' | ':' | '：' | ';' | '；'
            | ',' | '，' | '、' | '。' | '·' | '•' | '—' | '–' | '|' => Some('.'),
            _ => Some(c),
        })
        .collect();

    let collapsed = re_multi_dots().replace_all(&mapped, ".");
    collapsed
        .replace(".(", "(")
        .replace(").", ")")
        .replace(".[", "[")
        .replace("].", "]")
        .trim_matches('.')
        .to_string()
}

/// Maps a remote/container path (e.g. `/downloads/complete/foo.mkv` or `/media/Movie/foo.mkv`)
/// to the local host path (e.g. `/mnt/NAS/download/tr/complete/foo.mkv`) when prefixes are configured.
pub fn map_remote_path_to_local(
    path: &str,
    remote_prefix: &str,
    local_prefix: &str,
) -> String {
    let remote = remote_prefix.trim().trim_end_matches('/');
    let local = local_prefix.trim().trim_end_matches('/');
    if remote.is_empty() || local.is_empty() {
        return path.to_string();
    }
    if path == remote {
        return local.to_string();
    }
    if let Some(rest) = path.strip_prefix(&format!("{remote}/")) {
        return format!("{local}/{rest}");
    }
    path.to_string()
}

/// Maps a Jellyfin container path (e.g. `/media/Movie/foo.mkv`) to the local host path
/// (e.g. `/mnt/NAS/media/Movie/foo.mkv`) when prefixes are configured.
pub fn map_jellyfin_path_to_local(
    path: &str,
    jf_prefix: &str,
    local_prefix: &str,
) -> String {
    map_remote_path_to_local(path, jf_prefix, local_prefix)
}

fn re_empty_parens() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s*\(\s*\)").unwrap())
}

pub struct NamingContext<'a> {
    pub title: &'a str,
    pub original_title: Option<&'a str>,
    pub year: Option<i64>,
    pub tmdb_id: i64,
    pub season: Option<i64>,
    pub episode: Option<i64>,
}

/// Renders a user-configurable naming template safely into a filesystem segment.
/// Supports `{title}`, `{original_title}`, `{year}`, `{tmdb_id}`, `{season}`, `{season:02}`, `{episode}`, `{episode:02}`.
pub fn render_naming_template(template: &str, ctx: &NamingContext<'_>) -> String {
    let safe_title = sanitize_filename(ctx.title);
    let safe_orig = ctx
        .original_title
        .map(sanitize_filename)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| safe_title.clone());
    let year_str = ctx.year.map(|y| y.to_string()).unwrap_or_default();
    let s = ctx.season.unwrap_or(1).max(0);
    let e = ctx.episode.unwrap_or(1).max(0);

    let rendered = template
        .replace("{title}", &safe_title)
        .replace("{original_title}", &safe_orig)
        .replace("{year}", &year_str)
        .replace("{tmdb_id}", &ctx.tmdb_id.to_string())
        .replace("{season:02}", &format!("{s:02}"))
        .replace("{season}", &s.to_string())
        .replace("{episode:02}", &format!("{e:02}"))
        .replace("{episode}", &e.to_string());

    // Remove empty `()` when year is missing and ensure zero spaces / Chinese punctuation
    let cleaned = re_empty_parens().replace_all(&rendered, "");
    let normalized: String = cleaned
        .chars()
        .filter_map(|c| match c {
            '（' => Some('('),
            '）' => Some(')'),
            '【' | '［' => Some('['),
            '】' | '］' => Some(']'),
            ' ' | '\t' | '\n' | '\r' | '\u{3000}' | '/' | '\\' | ':' | '：' | '*' | '?' | '？'
            | '!' | '！' | '"' | '<' | '>' | '|' => Some('.'),
            _ => Some(c),
        })
        .collect();

    re_multi_dots()
        .replace_all(&normalized, ".")
        .trim_matches('.')
        .to_string()
}

fn re_season_dir_number() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:season\s*|s|第)(\d{1,2})(?:季)?").unwrap())
}

fn re_anime_season_marker() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:[×x]\s*([2-9])(?:\b|[\s._\-\[\(])|\b([2-9])(?:nd|rd|th)\s+season\b)")
            .unwrap()
    })
}

/// Infers season number from a parent directory name like `Season 02`, `Season02`, `S02`, `第2季`,
/// or anime sequel folders like `[VCB-Studio] Durarara!!×2 Ten [Ma10p_1080p]`.
pub fn infer_season_from_path(path: &Path) -> Option<i64> {
    let mut cur = path.parent();
    for _ in 0..2 {
        let Some(dir) = cur else { break };
        if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
            if let Some(caps) = re_season_dir_number().captures(name) {
                if let Ok(num) = caps[1].parse::<i64>() {
                    return Some(num);
                }
            }
            if let Some(caps) = re_anime_season_marker().captures(name) {
                if let Some(m) = caps.get(1).or_else(|| caps.get(2)) {
                    if let Ok(num) = m.as_str().parse::<i64>() {
                        return Some(num);
                    }
                }
            }
            if name.eq_ignore_ascii_case("specials") {
                return Some(0);
            }
        }
        cur = dir.parent();
    }
    None
}

/// Removes empty subdirectories recursively under `root` without touching any non-empty directory.
pub fn cleanup_empty_dirs(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            cleanup_empty_dirs(&p);
            let _ = std::fs::remove_dir(&p);
        }
    }
    let _ = std::fs::remove_dir(root);
}

/// Evaluates whether an existing Jellyfin library path already matches the configured template,
/// and computes the ideal target path (file path for Movie, folder path for Series).
#[allow(clippy::too_many_arguments)]
pub fn audit_existing_naming(
    settings: &OrganizerSettings,
    tmdb_id: i64,
    media_type: &str,
    title: &str,
    original_title: Option<&str>,
    year: Option<i64>,
    is_anime: bool,
    existing_path: Option<&str>,
) -> (bool, Option<String>) {
    let ctx = NamingContext {
        title,
        original_title,
        year,
        tmdb_id,
        season: None,
        episode: None,
    };

    let suggested = if media_type == "movie" {
        let folder_name = render_naming_template(&settings.movie_folder_template, &ctx);
        let file_stem = render_naming_template(&settings.movie_file_template, &ctx);
        let ext = existing_path
            .and_then(|p| Path::new(p).extension())
            .and_then(|e| e.to_str())
            .unwrap_or("mkv");
        PathBuf::from(&settings.movies_dir)
            .join(folder_name)
            .join(format!("{file_stem}.{ext}"))
            .to_string_lossy()
            .into_owned()
    } else {
        let root = if is_anime && !settings.anime_dir.trim().is_empty() {
            &settings.anime_dir
        } else {
            &settings.series_dir
        };
        let folder_name = render_naming_template(&settings.series_folder_template, &ctx);
        PathBuf::from(root)
            .join(folder_name)
            .to_string_lossy()
            .into_owned()
    };

    let compliant = existing_path
        .map(|p| p == suggested)
        .unwrap_or(false);

    (compliant, Some(suggested))
}

/// Computes the Jellyfin-compliant destination path for a movie or episode using configured templates.
pub fn build_destination_path(
    settings: &OrganizerSettings,
    media: &MediaItem,
    season: Option<i64>,
    episode: Option<i64>,
    extension: &str,
) -> PathBuf {
    let ctx = NamingContext {
        title: &media.title,
        original_title: media.original_title.as_deref(),
        year: media.year,
        tmdb_id: media.tmdb_id,
        season,
        episode,
    };

    if media.media_type == "movie" {
        let folder_name = render_naming_template(&settings.movie_folder_template, &ctx);
        let file_stem = render_naming_template(&settings.movie_file_template, &ctx);
        PathBuf::from(&settings.movies_dir)
            .join(folder_name)
            .join(format!("{file_stem}.{extension}"))
    } else {
        let root = if media.is_anime && !settings.anime_dir.trim().is_empty() {
            &settings.anime_dir
        } else {
            &settings.series_dir
        };
        let folder_name = render_naming_template(&settings.series_folder_template, &ctx);
        let season_dir = render_naming_template(&settings.season_folder_template, &ctx);
        let file_stem = render_naming_template(&settings.episode_file_template, &ctx);
        PathBuf::from(root)
            .join(folder_name)
            .join(season_dir)
            .join(format!("{file_stem}.{extension}"))
    }
}

/// Applies a season's `episode_offset` (critical for anime where fansubs use absolute numbering).
/// Example: fansub episode 14 with offset -12 maps to Season 2 Episode 2.
pub fn apply_episode_offset(raw_episode: i64, episode_offset: i64) -> Option<i64> {
    let mapped = raw_episode + episode_offset;
    (mapped > 0).then_some(mapped)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkMode {
    Hardlink,
    Copy,
}

/// Places a video file into the library, trying hardlink first (zero extra space + keeps PT seeding)
/// and falling back to copy when source and destination are on different filesystems.
pub fn place_media_file(source: &Path, destination: &Path, prefer_hardlink: bool) -> AppResult<LinkMode> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }

    if destination.exists() {
        std::fs::remove_file(destination)?;
    }

    if prefer_hardlink {
        match std::fs::hard_link(source, destination) {
            Ok(()) => return Ok(LinkMode::Hardlink),
            Err(err) => {
                tracing::warn!(
                    source = %source.display(),
                    destination = %destination.display(),
                    error = %err,
                    "hardlink failed, falling back to copy"
                );
            }
        }
    }

    std::fs::copy(source, destination)?;
    Ok(LinkMode::Copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_media(media_type: &str, is_anime: bool) -> MediaItem {
        MediaItem {
            id: 1,
            tmdb_id: 209867,
            media_type: media_type.to_string(),
            title: "葬送的芙莉莲".to_string(),
            original_title: Some("葬送のフリーレン".to_string()),
            year: Some(2023),
            overview: None,
            poster_path: None,
            backdrop_path: None,
            is_anime,
            monitored: true,
            status: "wanted".to_string(),
            jellyfin_item_id: None,
            search_aliases_json: "[]".to_string(),
            profile_id: None,
            library_path: None,
            subtitle_status: "unknown".to_string(),
            subtitle_summary: None,
            naming_compliant: false,
            suggested_path: None,
            collection_id: None,
            collection_name: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn builds_anime_and_movie_paths() {
        let settings = OrganizerSettings::default();
        let anime = sample_media("tv", true);
        let mapped_ep = apply_episode_offset(14, -12).unwrap();
        let dest = build_destination_path(&settings, &anime, Some(2), Some(mapped_ep), "mkv");
        assert_eq!(
            dest,
            PathBuf::from(
                "/media/Anime/葬送的芙莉莲(2023)[tmdbid-209867]/Season02/葬送的芙莉莲.S02E02.mkv"
            )
        );

        let movie = sample_media("movie", false);
        let movie_dest = build_destination_path(&settings, &movie, None, None, "mkv");
        assert_eq!(
            movie_dest,
            PathBuf::from("/media/Movies/葬送的芙莉莲(2023)[tmdbid-209867]/葬送的芙莉莲(2023).mkv")
        );
    }

    #[test]
    fn strips_chinese_and_duplicate_year_parentheses() {
        let settings = OrganizerSettings::default();
        let (_, suggested) = audit_existing_naming(
            &settings,
            316350,
            "tv",
            "我.的.王.室.死.对 头（2026）",
            None,
            Some(2026),
            false,
            Some("/mnt/NAS/media/Show/我.的.王.室.死.对 头（2026）"),
        );
        assert_eq!(
            suggested.as_deref(),
            Some("/media/TV/我.的.王.室.死.对.头(2026)[tmdbid-316350]")
        );

        let (_, matrix) = audit_existing_naming(
            &settings,
            624860,
            "movie",
            "黑客帝国4：矩阵重启",
            None,
            Some(2021),
            false,
            Some("/mnt/NAS/media/Movie/matrix.mkv"),
        );
        assert_eq!(
            matrix.as_deref(),
            Some("/media/Movies/黑客帝国4.矩阵重启(2021)[tmdbid-624860]/黑客帝国4.矩阵重启(2021).mkv")
        );
    }

    #[test]
    fn supports_custom_templates_and_missing_year() {
        let mut settings = OrganizerSettings::default();
        settings.movie_folder_template = "{title}.{year}.[tmdbid-{tmdb_id}]".into();
        settings.movie_file_template = "{original_title}({year})".into();

        let mut movie = sample_media("movie", false);
        let dest = build_destination_path(&settings, &movie, None, None, "mkv");
        assert_eq!(
            dest,
            PathBuf::from("/media/Movies/葬送的芙莉莲.2023.[tmdbid-209867]/葬送のフリーレン(2023).mkv")
        );

        movie.year = None;
        let default_settings = OrganizerSettings::default();
        let no_year_dest = build_destination_path(&default_settings, &movie, None, None, "mkv");
        assert_eq!(
            no_year_dest,
            PathBuf::from("/media/Movies/葬送的芙莉莲[tmdbid-209867]/葬送的芙莉莲.mkv")
        );
    }

    #[test]
    fn infers_season_number_from_parent_folders() {
        assert_eq!(
            infer_season_from_path(Path::new("/mnt/NAS/media/Show/Test/Season 02/ep01.mkv")),
            Some(2)
        );
        assert_eq!(
            infer_season_from_path(Path::new("/mnt/NAS/media/Show/Test/Season03/ep05.mkv")),
            Some(3)
        );
        assert_eq!(
            infer_season_from_path(Path::new("/mnt/NAS/media/Show/Test/Specials/ova.mkv")),
            Some(0)
        );
    }

    #[test]
    fn maps_jellyfin_container_path_to_local_host_path() {
        assert_eq!(
            map_jellyfin_path_to_local("/media/Anime-movie/Totoro.mkv", "/media", "/mnt/NAS/media"),
            "/mnt/NAS/media/Anime-movie/Totoro.mkv"
        );
        assert_eq!(
            map_jellyfin_path_to_local("/media/Show/Black Mirror", "/media/", "/mnt/NAS/media/"),
            "/mnt/NAS/media/Show/Black Mirror"
        );
        assert_eq!(
            map_jellyfin_path_to_local("/mnt/NAS/media/Movie/A.mkv", "/media", "/mnt/NAS/media"),
            "/mnt/NAS/media/Movie/A.mkv"
        );
    }

    #[test]
    fn hardlinks_file_within_same_fs() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("download.mkv");
        let dst = dir.path().join("library/Season 01/Show - S01E01.mkv");
        std::fs::write(&src, b"video-bytes").unwrap();

        let mode = place_media_file(&src, &dst, true).unwrap();
        assert_eq!(mode, LinkMode::Hardlink);
        assert_eq!(std::fs::read(&dst).unwrap(), b"video-bytes");
    }

    #[test]
    fn detects_anime_and_tv_extras_without_false_positives() {
        // Real extras that should be ignored in subtitle audits
        assert!(is_sample_or_extra(Path::new(
            "[ReinForce] Steins;Gate 0 - OP2 (BDRip 1920x1080 x264 FLAC).mkv"
        )));
        assert!(is_sample_or_extra(Path::new(
            "[ReinForce] Steins;Gate 0 - ED1 (BDRip 1920x1080 x264 FLAC).mkv"
        )));
        assert!(is_sample_or_extra(Path::new(
            "SP/[DBD-Raws][瑞克和莫蒂 第一季][SP][01][1080P].mkv"
        )));
        assert!(is_sample_or_extra(Path::new(
            "特典映像/[DBD-Raws][瑞克和莫蒂 第一季][特典映像].mkv"
        )));
        assert!(is_sample_or_extra(Path::new(
            "映像特典 - Blu-ray Menu/Menu.mkv"
        )));
        assert!(is_sample_or_extra(Path::new("映像特典 - みにアニメ/01.mkv")));
        assert!(is_sample_or_extra(Path::new("Easter Egg/01.mp4")));
        assert!(is_sample_or_extra(Path::new(
            "Season_2/Durarara!!_-_S02E65_-_VCB_Studio_Durarara!!×2_Ten_Menu06_Ma10p_flac.mkv"
        )));
        assert!(is_sample_or_extra(Path::new(
            "Season_2/Durarara!!_-_S02E65_-_VCB_Studio_Durarara!!_IV_Ma10p_aac.mkv"
        )));
        assert!(is_sample_or_extra(Path::new(
            "[AI-Raws] ベルセルク 黄金時代篇 MEMORIAL EDITION ノンクレジットED #08 Ver. (BD HEVC 1920x1080 FLAC)[7EA59D15].mkv"
        )));
        assert!(is_sample_or_extra(Path::new(
            "[AI-Raws] ベルセルク 黄金時代篇 MEMORIAL EDITION 『大ベルセルク展』内 三浦建太郎先生インタビュー映像 (BD HEVC 1920x1080 FLAC)[2AEBD11A].mkv"
        )));
        assert!(is_sample_or_extra(Path::new(
            "[AI-Raws] 刀語 2013再放送版ノンクレジットOP (BD HEVC 1920x1080 yuv444p10le FLAC)[044169E9].mkv"
        )));

        // Real episodes that MUST NOT be filtered
        assert!(!is_sample_or_extra(Path::new(
            "Season01/切尔诺贝利.S01E01.mkv"
        )));
        assert!(!is_sample_or_extra(Path::new(
            "[ReinForce] Steins;Gate 0 - 01 (BDRip 1920x1080 x264 FLAC).mkv"
        )));
        assert!(!is_sample_or_extra(Path::new(
            "Season 1/[FakeTaxi] ODDTAXI - S01E09 (BD 1080p HEVC Opus).mkv"
        )));
        assert!(!is_sample_or_extra(Path::new(
            "第01話 対決ふたたび！魔法少女の新たなる姿！？.mkv"
        )));
        assert!(!is_sample_or_extra(Path::new(
            "Season 1/Spy Kyoushitsu S01E01.mp4"
        )));
        assert_eq!(
            infer_season_from_path(Path::new(
                "/mnt/NAS/media/Anime/Durarara(2010)[tmdbid-42410]/[VCB-Studio] Durarara!!×2 Ten [Ma10p_1080p]/13.mkv"
            )),
            Some(2)
        );
        assert_eq!(
            infer_season_from_path(Path::new(
                "/mnt/NAS/media/Anime/Show/[VCB-Studio] Show [Ma10p_1080p][x265_flac]/01.mkv"
            )),
            None
        );
    }
}
