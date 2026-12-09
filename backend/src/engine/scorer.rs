use crate::domain::{ProfileRules, ReleaseCandidate};

/// Computes a weighted score for a release candidate based on a scoring profile.
/// Negative scores indicate excluded/undesired releases.
pub fn score_candidate(candidate: &ReleaseCandidate, rules: &ProfileRules) -> i32 {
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

    let mut score: i32 = 0;

    // Resolution preference (earlier in list = higher priority)
    if let Some(res) = candidate.parsed.resolution.as_deref() {
        if let Some(pos) = rules
            .preferred_resolutions
            .iter()
            .position(|r| r.eq_ignore_ascii_case(res))
        {
            score += 40 - (pos as i32 * 10).min(30);
        }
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

    #[test]
    fn prefers_matching_anime_fansub() {
        let rules = ProfileRules {
            preferred_resolutions: vec!["1080p".into()],
            preferred_groups: vec!["LoliHouse".into(), "ANi".into()],
            preferred_languages: vec!["chs".into()],
            excluded_terms: vec!["raw".into()],
            min_seeders: 1,
            prefer_hdr: false,
        };

        let good_title = "[LoliHouse] Frieren - 01 [1080p HEVC][简繁内封]";
        let good = ReleaseCandidate {
            indexer_id: 1,
            indexer_name: "Mikan".into(),
            title: good_title.into(),
            download_url: "magnet:?xt=urn:btih:abc".into(),
            info_hash: None,
            size_bytes: None,
            seeders: Some(25),
            peers: None,
            published_at: None,
            parsed: parse_release_title(good_title),
            score: 0,
        };

        let raw_title = "[SubsPlease] Frieren - 01 [1080p RAW]";
        let excluded = ReleaseCandidate {
            title: raw_title.into(),
            parsed: parse_release_title(raw_title),
            ..good.clone()
        };

        assert!(score_candidate(&good, &rules) > 100);
        assert!(score_candidate(&excluded, &rules) < 0);
    }
}
