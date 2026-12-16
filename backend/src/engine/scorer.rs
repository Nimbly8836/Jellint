use std::cmp::Ordering;

use crate::domain::{normalize_resolution_token, ProfileRules, QualitySettings, ReleaseCandidate};

/// Extracts a normalized lowercase 40-char hex info_hash from a candidate's `info_hash` field
/// or from a `magnet:?xt=urn:btih:...` download URL (converting 32-char base32 hashes to hex).
pub fn extract_candidate_info_hash(candidate: &ReleaseCandidate) -> Option<String> {
    if let Some(h) = candidate
        .info_hash
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(h.to_lowercase());
    }
    let url = candidate.download_url.as_str();
    let lower = url.to_lowercase();
    let marker = "urn:btih:";
    let pos = lower.find(marker)?;
    let rest = &url[pos + marker.len()..];
    let raw: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect();
    if raw.len() == 40 && raw.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(raw.to_lowercase());
    }
    if raw.len() == 32 {
        return decode_base32_btih_to_hex(&raw);
    }
    None
}

fn decode_base32_btih_to_hex(input: &str) -> Option<String> {
    let mut bits = 0u64;
    let mut bit_count = 0u32;
    let mut bytes = Vec::with_capacity(20);
    for ch in input.bytes() {
        let val = match ch {
            b'A'..=b'Z' => (ch - b'A') as u64,
            b'a'..=b'z' => (ch - b'a') as u64,
            b'2'..=b'7' => (ch - b'2' + 26) as u64,
            _ => return None,
        };
        bits = (bits << 5) | val;
        bit_count += 5;
        if bit_count >= 8 {
            bit_count -= 8;
            bytes.push(((bits >> bit_count) & 0xFF) as u8);
        }
    }
    if bytes.len() != 20 {
        return None;
    }
    let mut hex = String::with_capacity(40);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Some(hex)
}

/// Merges user-configured `QualitySettings` (resolution priority & fallback chain, HDR, min seeders)
/// into a `ProfileRules` instance while preserving profile-specific preferred groups/languages/exclusions.
pub fn apply_quality_settings_to_rules(
    rules: &mut ProfileRules,
    quality: &QualitySettings,
    is_anime: bool,
) {
    rules.preferred_resolutions = quality.effective_resolutions(is_anime);
    rules.strict_resolution = quality.strict_resolution;
    rules.allow_unknown_resolution = quality.allow_unknown_resolution;
    rules.prefer_hdr = quality.prefer_hdr;
    rules.min_seeders = quality.min_seeders;
}

/// Returns the resolution priority rank of a candidate (0 = top preferred, 1 = first fallback, ...),
/// or `None` when the release violates `strict_resolution` and must be rejected.
pub fn resolution_priority_rank(
    candidate: &ReleaseCandidate,
    rules: &ProfileRules,
) -> Option<usize> {
    if rules.preferred_resolutions.is_empty() {
        return Some(0);
    }

    if let Some(res) = candidate.parsed.resolution.as_deref() {
        let norm = normalize_resolution_token(res);
        if let Some(pos) = rules.preferred_resolutions.iter().position(|r| {
            let rn = normalize_resolution_token(r);
            !rn.is_empty() && rn == norm
        }) {
            return Some(pos);
        }
        // Explicit resolution is NOT in the preferred chain
        if rules.strict_resolution {
            None
        } else {
            Some(rules.preferred_resolutions.len() + 1)
        }
    } else if rules.allow_unknown_resolution {
        // Unknown resolution in title: place after all explicitly listed resolutions
        Some(rules.preferred_resolutions.len())
    } else if rules.strict_resolution {
        None
    } else {
        Some(rules.preferred_resolutions.len())
    }
}

/// Ranks two accepted candidates so resolution priority (e.g. 4K → 1080p) wins cleanly among
/// equally confident title matches, rather than getting drowned out by high-seeder 1080p rips.
pub fn compare_candidates_by_quality_and_score(
    a: &ReleaseCandidate,
    b: &ReleaseCandidate,
    rules: &ProfileRules,
) -> Ordering {
    // 1. Confidence band (15-point buckets so exact matches 90..100 compete on resolution tier first,
    //    while a 100-score exact match still beats a weak 80-score match).
    let band_a = a.score / 15;
    let band_b = b.score / 15;
    band_b
        .cmp(&band_a)
        // 2. Resolution priority rank (lower rank = higher priority, e.g. 2160p=0 < 1080p=1)
        .then_with(|| {
            let ra = resolution_priority_rank(a, rules).unwrap_or(usize::MAX);
            let rb = resolution_priority_rank(b, rules).unwrap_or(usize::MAX);
            ra.cmp(&rb)
        })
        // 3. HDR preference within the same resolution tier
        .then_with(|| {
            if rules.prefer_hdr {
                b.parsed.hdr.cmp(&a.parsed.hdr)
            } else {
                Ordering::Equal
            }
        })
        // 4. Exact combined score
        .then_with(|| b.score.cmp(&a.score))
        // 5. Seeder count tie-breaker
        .then_with(|| b.seeders.cmp(&a.seeders))
}

/// Detects non-video audio/OST/soundtrack/book releases (e.g. anime Original Soundtrack MP3/CD rips
/// like `[150527]劇場版『...』オリジナル・サウンドトラック(320K)`) so auto-search never grabs music albums.
pub fn is_non_video_music_or_print_release(candidate: &ReleaseCandidate) -> bool {
    let lower = candidate.title.to_lowercase();
    let has_video_signal = candidate.parsed.resolution.is_some()
        || [
            "bdrip", "webrip", "web-dl", "webdl", "bluray", "blu-ray", "remux", "hdtv", "dvdrip",
            ".mkv", ".mp4", "[mkv]", "[mp4]", "bd-mkv", "hevc", "avc", "x264", "x265", "h264",
            "h265", "ma10p",
        ]
        .iter()
        .any(|k| lower.contains(k));

    // Explicit soundtrack / music / drama CD / artbook keywords are always rejected unless clearly a video rip
    let explicit_ost_or_print = [
        "オリジナル・サウンドトラック",
        "オリジナルサウンドトラック",
        "サウンドトラック",
        "soundtrack",
        "原声带",
        "原声集",
        "原声大碟",
        "drama cd",
        "ドラマcd",
        "character song",
        "キャラクターソング",
        "artbook",
        "画集",
        "设定集",
        "raw manga",
        "flac+cue",
        "ape+cue",
        "wav+cue",
        "320kbps",
        "(320k)",
        "[320k]",
        "mp3 320",
        "hi-res",
        "24bit/96khz",
        "24bit/48khz",
    ]
    .iter()
    .any(|k| lower.contains(k));

    if explicit_ost_or_print && !has_video_signal {
        return true;
    }

    // Standalone "OST" token or pure MP3/CD album without any video signal
    if !has_video_signal {
        let has_ost_word = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| matches!(tok, "ost" | "mp3" | "epub" | "pdf" | "cbz" | "cbr"));
        if has_ost_word {
            return true;
        }
    }

    false
}

/// Computes a weighted score for a release candidate based on a scoring profile.
/// Negative scores indicate excluded/undesired releases.
pub fn score_candidate(candidate: &ReleaseCandidate, rules: &ProfileRules) -> i32 {
    if is_non_video_music_or_print_release(candidate) {
        return -1000;
    }

    let lower_title = candidate.title.to_lowercase();

    // Hard penalty for excluded terms
    for term in &rules.excluded_terms {
        let t = term.trim().to_lowercase();
        if !t.is_empty() && lower_title.contains(&t) {
            return -1000;
        }
    }

    if let Some(seeders) = candidate.seeders {
        if seeders < rules.min_seeders {
            return -500;
        }
    }

    // Hard penalty when resolution is disallowed by strict resolution chain
    let Some(res_rank) = resolution_priority_rank(candidate, rules) else {
        return -800;
    };

    let mut score: i32 = 0;

    // Resolution preference (earlier in list = higher priority)
    if !rules.preferred_resolutions.is_empty() && res_rank < rules.preferred_resolutions.len() {
        score += 60 - (res_rank as i32 * 15).min(45);
    }

    // Preferred fansub / release groups
    if let Some(group) = candidate.parsed.release_group.as_deref() {
        if let Some(pos) = rules
            .preferred_groups
            .iter()
            .position(|g| g.eq_ignore_ascii_case(group))
        {
            score += 60 - (pos as i32 * 5).min(30);
        }
    }

    // Language / subtitle match
    for lang in &rules.preferred_languages {
        if candidate
            .parsed
            .languages
            .iter()
            .any(|l| l.eq_ignore_ascii_case(lang))
        {
            score += 15;
        }
    }

    // HDR bonus
    if rules.prefer_hdr && candidate.parsed.hdr {
        score += 10;
    }

    // Seeder health bonus (capped)
    if let Some(seeders) = candidate.seeders {
        score += (seeders.min(50) as i32) / 5;
    }

    score
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::parser::parse_release_title;

    fn make_candidate(title: &str, seeders: u32, score: i32) -> ReleaseCandidate {
        ReleaseCandidate {
            indexer_id: 1,
            indexer_name: "Prowlarr".into(),
            title: title.into(),
            download_url: "magnet:?xt=urn:btih:abc".into(),
            info_hash: None,
            size_bytes: None,
            seeders: Some(seeders),
            peers: None,
            published_at: None,
            parsed: parse_release_title(title),
            score,
        }
    }

    #[test]
    fn prefers_matching_anime_fansub() {
        let rules = ProfileRules {
            preferred_resolutions: vec!["1080p".into()],
            preferred_groups: vec!["LoliHouse".into(), "ANi".into()],
            preferred_languages: vec!["chs".into()],
            excluded_terms: vec!["raw".into()],
            min_seeders: 1,
            prefer_hdr: false,
            strict_resolution: false,
            allow_unknown_resolution: true,
        };

        let good = make_candidate("[LoliHouse] Frieren - 01 [1080p HEVC][简繁内封]", 25, 0);
        let excluded = make_candidate("[SubsPlease] Frieren - 01 [1080p RAW]", 25, 0);

        assert!(score_candidate(&good, &rules) > 100);
        assert!(score_candidate(&excluded, &rules) < 0);
    }

    #[test]
    fn prefers_4k_over_high_seeder_1080p_and_falls_back_cleanly() {
        let quality = QualitySettings {
            resolution_priority: vec!["2160p".into(), "1080p".into()],
            anime_resolution_priority: vec![],
            strict_resolution: true,
            allow_unknown_resolution: true,
            prefer_hdr: true,
            min_seeders: 1,
        };
        let mut rules = ProfileRules::default();
        apply_quality_settings_to_rules(&mut rules, &quality, false);

        let uhd_ok = make_candidate("The Pianist 2002 2160p UHD BluRay HDR x265-GROUP", 12, 100);
        let uhd_dead = make_candidate("The Pianist 2002 4K UHD BluRay x265-DEAD", 0, 100);
        let fhd_popular = make_candidate("The Pianist (2002) 1080p BrRip x264 -YIFY", 250, 100);
        let hd_720 = make_candidate("The Pianist (2002) 720p BluRay x264-OLD", 80, 100);

        // Dead 4K & 720p rejected
        assert!(score_candidate(&uhd_dead, &rules) < 0);
        assert!(score_candidate(&hd_720, &rules) < 0);
        assert!(score_candidate(&uhd_ok, &rules) > score_candidate(&fhd_popular, &rules));

        // Healthy 4K beats popular 1080p despite fewer seeders
        let mut list = vec![fhd_popular.clone(), uhd_ok.clone()];
        list.sort_by(|a, b| compare_candidates_by_quality_and_score(a, b, &rules));
        assert_eq!(list[0].parsed.resolution.as_deref(), Some("2160p"));

        // When no healthy 4K exists, 1080p is accepted as fallback
        assert!(score_candidate(&fhd_popular, &rules) > 0);
        assert_eq!(resolution_priority_rank(&fhd_popular, &rules), Some(1));
    }

    #[test]
    fn strict_4k_only_rejects_1080p_and_anime_override_works() {
        let quality = QualitySettings {
            resolution_priority: vec!["2160p".into()],
            anime_resolution_priority: vec!["1080p".into(), "2160p".into()],
            strict_resolution: true,
            allow_unknown_resolution: false,
            prefer_hdr: false,
            min_seeders: 1,
        };

        let mut movie_rules = ProfileRules::default();
        apply_quality_settings_to_rules(&mut movie_rules, &quality, false);
        let movie_1080 = make_candidate("Inception 2010 1080p BluRay x264", 100, 0);
        assert!(score_candidate(&movie_1080, &movie_rules) < 0);

        let mut anime_rules = ProfileRules::default();
        apply_quality_settings_to_rules(&mut anime_rules, &quality, true);
        let anime_1080 = make_candidate("[LoliHouse] Frieren 1080p HEVC", 30, 100);
        let anime_4k = make_candidate("[LoliHouse] Frieren 2160p HEVC", 30, 100);
        assert_eq!(resolution_priority_rank(&anime_1080, &anime_rules), Some(0));
        assert_eq!(resolution_priority_rank(&anime_4k, &anime_rules), Some(1));
    }

    #[test]
    fn extracts_info_hash_from_explicit_field_and_magnet_btih() {
        let mut c = make_candidate("Movie 2024 2160p", 10, 100);
        c.info_hash = Some("ABCDEF0123456789ABCDEF0123456789ABCDEF01".into());
        assert_eq!(
            extract_candidate_info_hash(&c).as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef01")
        );

        c.info_hash = None;
        c.download_url =
            "magnet:?xt=urn:btih:0123456789ABCDEF0123456789ABCDEF01234567&dn=Movie".into();
        assert_eq!(
            extract_candidate_info_hash(&c).as_deref(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );

        // 32-char base32 of 20 zero bytes -> 40 hex zeros
        c.download_url = "magnet:?xt=urn:btih:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&dn=Zero".into();
        assert_eq!(
            extract_candidate_info_hash(&c).as_deref(),
            Some("0000000000000000000000000000000000000000")
        );
    }

    #[test]
    fn rejects_ost_soundtrack_music_albums_but_keeps_flac_video_rips() {
        let rules = ProfileRules::default();
        let ost = make_candidate(
            "[150527]劇場版『宇宙戦艦ヤマト2199 星巡る方舟』オリジナル・サウンドトラック-宮川彬良(320K)",
            50,
            100,
        );
        assert_eq!(score_candidate(&ost, &rules), -1000);

        let ost_en = make_candidate("Space Battleship Yamato 2199 Original Soundtrack OST MP3", 30, 100);
        assert_eq!(score_candidate(&ost_en, &rules), -1000);

        let video_flac = make_candidate(
            "【诸神字幕组】[宇宙战舰大和号2199][01-26合集][1080P][FLAC][简繁英日文字幕][BD-MKV]",
            20,
            100,
        );
        assert!(score_candidate(&video_flac, &rules) > 0);
    }
}
