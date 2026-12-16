use std::sync::OnceLock;

use regex::Regex;

use crate::domain::ParsedRelease;

fn re_fansub_group() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*[\[【]([^\]】]{2,32})[\]】]").unwrap())
}

fn re_trailing_group() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"-([A-Za-z0-9]{2,20})(?:\.[A-Za-z0-9]{2,4})?$").unwrap())
}

fn re_sxe() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\bS(\d{1,2})\s*E(\d{1,4})(?:\s*[-~]\s*E?(\d{1,4}))?\b").unwrap()
    })
}

fn re_season_pack() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bS(\d{1,2})\b(?:\s*Complete)?").unwrap())
}

fn re_anime_ep_dash() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:\s-\s|EP|第)\s*(\d{1,4})(?:v\d)?(?:\s*[-~]\s*(\d{1,4}))?(?:\s|\[|【|话|話|集|$)").unwrap())
}

fn re_anime_ep_bracket() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[\[【](\d{2,3})(?:v\d)?(?:[-~](\d{2,3}))?[\]】]").unwrap())
}

fn re_resolution() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:\b|[\[\(._\-])(2160p|4k|uhd|3840x2160|1080p|1080i|1920x1080|720p|1280x720|480p|576p)(?:\b|[\]\)._\-])")
            .unwrap()
    })
}

fn re_year() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(19\d{2}|20\d{2})\b").unwrap())
}

fn re_codec() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\b(x265|h\.?265|hevc|x264|h\.?264|avc|av1)\b").unwrap())
}

/// Parses movie, TV, and anime fansub release titles into structured metadata.
pub fn parse_release_title(raw: &str) -> ParsedRelease {
    let mut parsed = ParsedRelease {
        title: raw.trim().to_string(),
        ..Default::default()
    };

    let lower = raw.to_lowercase();

    // Release / fansub group
    if let Some(caps) = re_fansub_group().captures(raw) {
        parsed.release_group = Some(caps[1].trim().to_string());
    } else if let Some(caps) = re_trailing_group().captures(raw.trim()) {
        parsed.release_group = Some(caps[1].trim().to_string());
    }

    // Resolution (normalize 4K/UHD/3840x2160 → 2160p, 1920x1080/1080i → 1080p, etc.)
    if let Some(caps) = re_resolution().captures(raw) {
        let res = crate::domain::normalize_resolution_token(&caps[1]);
        if !res.is_empty() {
            parsed.resolution = Some(res);
        }
    }

    // Video codec
    if let Some(caps) = re_codec().captures(raw) {
        let c = caps[1].to_lowercase();
        parsed.video_codec = Some(match c.as_str() {
            "x265" | "h265" | "h.265" | "hevc" => "HEVC".to_string(),
            "x264" | "h264" | "h.264" | "avc" => "H264".to_string(),
            "av1" => "AV1".to_string(),
            other => other.to_uppercase(),
        });
    }

    // HDR / Dolby Vision
    parsed.hdr = lower.contains("hdr")
        || lower.contains("dolby vision")
        || lower.contains(".dv.")
        || lower.contains(" dv ")
        || lower.contains("dovi");

    // Languages & subtitle tags (general + anime fansub conventions)
    let mut langs = Vec::new();
    if lower.contains("chs") || raw.contains("简") || raw.contains("简体") {
        langs.push("chs".to_string());
    }
    if lower.contains("cht") || raw.contains("繁") || raw.contains("繁體") {
        langs.push("cht".to_string());
    }
    if raw.contains("中字")
        || raw.contains("中文")
        || raw.contains("国语")
        || raw.contains("國語")
        || lower.contains("chinese")
    {
        langs.push("zh".to_string());
    }
    if lower.contains("jpn") || lower.contains("jap") || raw.contains("日") {
        langs.push("jpn".to_string());
    }
    if lower.contains("multi") || raw.contains("双语") || raw.contains("雙語") {
        langs.push("multi".to_string());
    }
    langs.sort();
    langs.dedup();
    parsed.languages = langs;

    // Year (ignore 2160/1080/etc.)
    if let Some(caps) = re_year().captures(raw) {
        if let Ok(y) = caps[1].parse::<i32>() {
            if (1920..=2035).contains(&y) {
                parsed.year = Some(y);
            }
        }
    }

    // Season & Episode detection:
    // 1. Standard S01E02 / S01E01-E12
    if let Some(caps) = re_sxe().captures(raw) {
        parsed.season = caps[1].parse().ok();
        parsed.episode = caps[2].parse().ok();
        parsed.episode_end = caps.get(3).and_then(|m| m.as_str().parse().ok());
        if parsed.episode_end.is_some() {
            parsed.is_season_pack = true;
        }
    } else if let Some(caps) = re_anime_ep_dash().captures(raw) {
        // 2. Anime fansub "- 01", "EP05", "第05话"
        parsed.episode = caps[1].parse().ok();
        parsed.episode_end = caps.get(2).and_then(|m| m.as_str().parse().ok());
        if parsed.episode_end.is_some() {
            parsed.is_season_pack = true;
        }
    } else if let Some(caps) = re_anime_ep_bracket().captures(raw) {
        // 3. Anime fansub "[01]" or "[01-12]"
        let ep: Option<i32> = caps[1].parse().ok();
        let ep_end: Option<i32> = caps.get(2).and_then(|m| m.as_str().parse().ok());
        // Avoid matching "1080" or "264"/"265"
        if !matches!(ep, Some(264 | 265 | 720 | 480)) {
            parsed.episode = ep;
            parsed.episode_end = ep_end;
            if parsed.episode_end.is_some() {
                parsed.is_season_pack = true;
            }
        }
    } else if let Some(caps) = re_season_pack().captures(raw) {
        // 4. Full season pack without episode number (e.g. "S02 Complete")
        parsed.season = caps[1].parse().ok();
        parsed.is_season_pack = true;
    }

    parsed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_tv_release() {
        let p = parse_release_title("Severance.S02E05.2160p.WEB-DL.DDP5.1.DV.HDR.H.265-NTb.mkv");
        assert_eq!(p.season, Some(2));
        assert_eq!(p.episode, Some(5));
        assert_eq!(p.resolution.as_deref(), Some("2160p"));
        assert_eq!(p.video_codec.as_deref(), Some("HEVC"));
        assert!(p.hdr);
        assert_eq!(p.release_group.as_deref(), Some("NTb"));
    }

    #[test]
    fn parses_anime_fansub_release() {
        let p = parse_release_title(
            "[LoliHouse] Sousou no Frieren - 14 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]",
        );
        assert_eq!(p.release_group.as_deref(), Some("LoliHouse"));
        assert_eq!(p.episode, Some(14));
        assert_eq!(p.resolution.as_deref(), Some("1080p"));
        assert_eq!(p.video_codec.as_deref(), Some("HEVC"));
        assert!(p.languages.contains(&"chs".to_string()));
        assert!(p.languages.contains(&"cht".to_string()));
    }

    #[test]
    fn parses_chinese_anime_episode_and_range() {
        let p = parse_release_title("[ANi] 迷宫饭 - 第07话 [1080P][Baha][WEB-DL][简体]");
        assert_eq!(p.release_group.as_deref(), Some("ANi"));
        assert_eq!(p.episode, Some(7));
        assert_eq!(p.resolution.as_deref(), Some("1080p"));
        assert!(p.languages.contains(&"chs".to_string()));
    }

    #[test]
    fn parses_movie_release() {
        let p = parse_release_title("Dune.Part.Two.2024.2160p.UHD.BluRay.x265-FraMeSToR");
        assert_eq!(p.year, Some(2024));
        assert_eq!(p.resolution.as_deref(), Some("2160p"));
        assert_eq!(p.episode, None);
        assert_eq!(p.release_group.as_deref(), Some("FraMeSToR"));
    }
}
