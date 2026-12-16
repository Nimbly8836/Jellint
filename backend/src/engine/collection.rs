//! Smart Franchise & Series Collection Engine.
//!
//! Groups standalone movies and TV series in the library into logical franchise collections
//! ("物理独立，逻辑聚合") using a two-tier strategy:
//! 1. Exact TMDB `belongs_to_collection` grouping (for movies sharing a TMDB Collection ID).
//! 2. Cross-format IP franchise grouping (merging TV series + movies + OVA spin-offs sharing the
//!    same canonical franchise root, e.g. `攻壳机动队` 14 titles or `Steins;Gate` + `Steins;Gate 0`).

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::domain::MediaItem;
use crate::providers::tmdb::TmdbSummary;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CollectionMemberSummary {
    pub media_id: i64,
    pub tmdb_id: i64,
    pub media_type: String,
    pub title: String,
    pub year: Option<i64>,
    pub jellyfin_item_id: Option<String>,
    pub poster_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlannedCollection {
    pub key: String,
    pub name: String,
    pub source: String, // "tmdb" | "franchise" | "hybrid"
    pub tmdb_collection_id: Option<i64>,
    pub lead_media_id: i64,
    pub movie_count: usize,
    pub tv_count: usize,
    pub year_min: Option<i64>,
    pub year_max: Option<i64>,
    pub jellyfin_ready_count: usize,
    pub members: Vec<CollectionMemberSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CollectionPlanResponse {
    pub total_media_scanned: usize,
    pub tmdb_enriched: usize,
    pub collections: Vec<PlannedCollection>,
}

fn re_collection_suffix() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:\s*(?:[（(]\s*(?:系列|合集|剧场版|劇場版|Collection|Series)\s*[）)]|新剧场版|新劇場版|系列|合集|三部曲|四部曲|剧场版|劇場版|Collection|Series|Trilogy|Anthology|Saga)\s*)$")
            .unwrap()
    })
}

fn re_franchise_split_delims() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:\s*[:：\-—·/]\s*|\s+(?:the\s+new\s+movie|stand\s+alone\s+complex|arise|sac|s\.a\.c\.?|2nd\s+gig|solid\s+state\s+society|innocence|movie|ova|the\s+movie|part\s*\d+|vol\.?\s*\d+|season\s*\d+|0|ii|iii|iv|v)\b|\s*\d+(?:\.\d+)?(?:\s*$|\s+)|（[^）]*）|\([^)]*\))")
            .unwrap()
    })
}

fn re_trailing_franchise_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:SAC|S\.A\.C\.?|ARISE|THE\s+GHOST\s+IN\s+THE\s+SHELL|新剧场版|剧场版|总集篇|完结篇|复活篇|无罪|崛起\d*|笑面男|个别的十一人|SSS|\d+(?:\.\d+)?)$")
            .unwrap()
    })
}

/// Extracts a conservative canonical IP franchise stem from a title (e.g.
/// `攻壳机动队SAC：笑面男` -> `攻壳机动队`, `攻壳机动队2.0` -> `攻壳机动队`,
/// `Steins;Gate 0` -> `steins;gate`). Returns `None` for overly short/generic stems to prevent
/// false merges.
pub fn extract_franchise_stem(title: &str) -> Option<String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return None;
    }
    let head = if let Some(m) = re_franchise_split_delims().find(trimmed) {
        if m.start() > 0 {
            &trimmed[..m.start()]
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    let mut cleaned = re_collection_suffix().replace(head.trim(), "").trim().to_string();
    for _ in 0..2 {
        let next = re_trailing_franchise_tag()
            .replace(cleaned.trim(), "")
            .trim()
            .trim_end_matches(|c: char| matches!(c, ':' | '：' | '-' | '—' | '·' | '.' | '_' | ' '))
            .to_string();
        if next.len() == cleaned.len() || next.chars().count() < 2 {
            break;
        }
        cleaned = next;
    }

    let cjk_count = cleaned
        .chars()
        .filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c) || ('\u{3040}'..='\u{30FF}').contains(c))
        .count();
    let latin_words: Vec<&str> = cleaned
        .split(|c: char| !c.is_ascii_alphanumeric() && c != ';')
        .filter(|w| w.len() >= 2)
        .collect();

    // Conservative thresholds: at least 3 CJK chars (e.g. `攻壳机动队`, `新世纪福音战士`, `宇宙战舰大和号`),
    // OR at least 2 Latin words / 7+ chars with distinctive punctuation (e.g. `Steins;Gate`, `Ghost in the Shell`).
    if cjk_count >= 3 {
        Some(cleaned)
    } else if cjk_count == 0
        && (latin_words.len() >= 2
            || (cleaned.len() >= 7 && cleaned.contains(';')))
    {
        Some(cleaned)
    } else {
        None
    }
}

fn normalize_stem_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn clean_collection_display_name(raw: &str) -> String {
    let mut base = raw.trim().to_string();
    for _ in 0..3 {
        let next = re_collection_suffix()
            .replace(base.trim(), "")
            .trim()
            .trim_end_matches(|c: char| matches!(c, ':' | '：' | '-' | '—' | '·' | ' '))
            .to_string();
        if next.is_empty() || next.len() == base.len() {
            break;
        }
        base = next;
    }
    if base.is_empty() {
        raw.trim().to_string()
    } else if base.ends_with("系列") {
        base
    } else if base
        .chars()
        .last()
        .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        format!("{base} 系列")
    } else {
        format!("{base}系列")
    }
}

/// Computes deduplicated, chronologically sorted franchise collections (`>= 2` items each)
/// across all library items (both movies and TV series).
pub fn build_franchise_collections(items: &[MediaItem]) -> Vec<PlannedCollection> {
    if items.len() < 2 {
        return vec![];
    }

    // Union-Find over item indices so TMDB collection IDs and shared IP franchise stems merge cleanly
    let n = items.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    fn union(parent: &mut [usize], a: usize, b: usize) {
        let ra = find(parent, a);
        let rb = find(parent, b);
        if ra != rb {
            parent[rb] = ra;
        }
    }

    // 1. Group by exact TMDB collection_id
    let mut by_tmdb_col: HashMap<i64, Vec<usize>> = HashMap::new();
    for (idx, m) in items.iter().enumerate() {
        if let Some(cid) = m.collection_id.filter(|id| *id > 0) {
            by_tmdb_col.entry(cid).or_default().push(idx);
        }
    }
    for group in by_tmdb_col.values() {
        if group.len() >= 2 {
            for &other in &group[1..] {
                union(&mut parent, group[0], other);
            }
        }
    }

    // 2. Group by canonical IP franchise stem (also checks cleaned TMDB collection_name stem so
    //    `攻壳机动队：崛起系列` merges cleanly with `攻壳机动队 (1995)` & `攻壳机动队 STAND ALONE COMPLEX`!)
    let mut by_stem: HashMap<String, Vec<usize>> = HashMap::new();
    let mut stem_display: HashMap<String, String> = HashMap::new();

    for (idx, m) in items.iter().enumerate() {
        let mut keys_for_item: HashSet<String> = HashSet::new();
        let candidates = [
            Some(m.title.as_str()),
            m.collection_name.as_deref(),
        ];
        for cand in candidates.into_iter().flatten() {
            if let Some(stem) = extract_franchise_stem(cand) {
                let k = normalize_stem_key(&stem);
                if k.chars().count() >= 3 && keys_for_item.insert(k.clone()) {
                    by_stem.entry(k.clone()).or_default().push(idx);
                    stem_display.entry(k).or_insert(stem);
                }
            }
        }
    }

    for group in by_stem.values() {
        if group.len() >= 2 {
            for &other in &group[1..] {
                union(&mut parent, group[0], other);
            }
        }
    }

    // Collect connected components with >= 2 items
    let mut comps: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        comps.entry(r).or_default().push(i);
    }

    let mut out = Vec::new();
    for (_, mut idxs) in comps {
        if idxs.len() < 2 {
            continue;
        }
        // Sort members chronologically by year asc, then movies before tv, then title
        idxs.sort_by(|&a, &b| {
            let ma = &items[a];
            let mb = &items[b];
            ma.year
                .unwrap_or(9999)
                .cmp(&mb.year.unwrap_or(9999))
                .then_with(|| ma.media_type.cmp(&mb.media_type))
                .then_with(|| ma.title.cmp(&mb.title))
        });

        let members: Vec<&MediaItem> = idxs.iter().map(|&i| &items[i]).collect();

        // Pick best collection name:
        // - If all members share a single TMDB collection_id and collection_name -> use TMDB name
        // - Otherwise prefer the shortest common franchise stem (e.g. `攻壳机动队系列`)
        let distinct_tmdb_cols: HashSet<i64> = members
            .iter()
            .filter_map(|m| m.collection_id.filter(|id| *id > 0))
            .collect();

        let (name, source, tmdb_collection_id) = if distinct_tmdb_cols.len() == 1
            && members.iter().all(|m| m.collection_id.is_some())
        {
            let cid = *distinct_tmdb_cols.iter().next().unwrap();
            let raw_name = members
                .iter()
                .find_map(|m| m.collection_name.as_deref())
                .unwrap_or(&members[0].title);
            (clean_collection_display_name(raw_name), "tmdb".to_string(), Some(cid))
        } else {
            // Find the most frequent franchise stem among members
            let mut stem_freq: HashMap<String, (usize, String)> = HashMap::new();
            for m in &members {
                if let Some(stem) = extract_franchise_stem(&m.title)
                    .or_else(|| m.collection_name.as_deref().and_then(extract_franchise_stem))
                {
                    let k = normalize_stem_key(&stem);
                    let entry = stem_freq.entry(k).or_insert((0, stem));
                    entry.0 += 1;
                }
            }
            let best_stem = stem_freq
                .into_values()
                .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.len().cmp(&a.1.len())))
                .map(|(_, s)| s)
                .unwrap_or_else(|| members[0].title.clone());
            let src = if distinct_tmdb_cols.is_empty() {
                "franchise".to_string()
            } else {
                "hybrid".to_string()
            };
            let primary_cid = if distinct_tmdb_cols.len() == 1 {
                distinct_tmdb_cols.into_iter().next()
            } else {
                None
            };
            (clean_collection_display_name(&best_stem), src, primary_cid)
        };

        let movie_count = members.iter().filter(|m| m.media_type == "movie").count();
        let tv_count = members.iter().filter(|m| m.media_type == "tv").count();
        let year_min = members.iter().filter_map(|m| m.year).min();
        let year_max = members.iter().filter_map(|m| m.year).max();
        let jellyfin_ready_count = members
            .iter()
            .filter(|m| m.jellyfin_item_id.as_deref().is_some_and(|s| !s.trim().is_empty()))
            .count();
        let lead_media_id = members[0].id;
        let key = normalize_stem_key(&name);

        out.push(PlannedCollection {
            key,
            name,
            source,
            tmdb_collection_id,
            lead_media_id,
            movie_count,
            tv_count,
            year_min,
            year_max,
            jellyfin_ready_count,
            members: members
                .into_iter()
                .map(|m| CollectionMemberSummary {
                    media_id: m.id,
                    tmdb_id: m.tmdb_id,
                    media_type: m.media_type.clone(),
                    title: m.title.clone(),
                    year: m.year,
                    jellyfin_item_id: m.jellyfin_item_id.clone(),
                    poster_path: m.poster_path.clone(),
                })
                .collect(),
        });
    }

    // Largest collections first, then alphabetical
    out.sort_by(|a, b| {
        b.members
            .len()
            .cmp(&a.members.len())
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

fn re_theatrical_chapter_recut() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:剧场上映版|劇場上映版|第[一二三四五六七八九十\d]+章|Chapter\s*\d+|総集編|总集篇)")
            .unwrap()
    })
}

/// Returns true if a TMDB movie candidate looks like an episodic theatrical chapter cut
/// (e.g. Yamato 2199/2202 "第一章", "第二章 剧场上映版") that duplicates a full TV series.
pub fn is_theatrical_chapter_recut(item: &TmdbSummary) -> bool {
    if item.media_type != "movie" {
        return false;
    }
    re_theatrical_chapter_recut().is_match(&item.title)
        || item
            .original_title
            .as_deref()
            .is_some_and(|ot| re_theatrical_chapter_recut().is_match(ot))
}

/// Filters and deduplicates TMDB `search_multi` candidates belonging to the same IP franchise
/// (for cross-format TV/movie/reboot series completion), excluding items already present in the
/// official TMDB collection and noisy theatrical chapter re-cuts.
pub fn filter_franchise_candidates(
    candidates: Vec<TmdbSummary>,
    stem_keys: &[String],
    exclude_keys: &HashSet<(String, i64)>,
) -> Vec<TmdbSummary> {
    if stem_keys.is_empty() {
        return Vec::new();
    }

    let mut seen_ids: HashSet<(String, i64)> = exclude_keys.clone();
    let mut filtered: Vec<TmdbSummary> = Vec::new();

    for cand in candidates {
        if !seen_ids.insert((cand.media_type.clone(), cand.tmdb_id)) {
            continue;
        }
        if is_theatrical_chapter_recut(&cand) {
            continue;
        }

        let title_norm = normalize_stem_key(&cand.title);
        let orig_norm = cand
            .original_title
            .as_deref()
            .map(normalize_stem_key)
            .unwrap_or_default();
        let extracted_norm = extract_franchise_stem(&cand.title).map(|s| normalize_stem_key(&s));
        let extracted_orig = cand
            .original_title
            .as_deref()
            .and_then(extract_franchise_stem)
            .map(|s| normalize_stem_key(&s));

        let matches = stem_keys.iter().any(|sk| {
            sk.chars().count() >= 3
                && (title_norm.starts_with(sk)
                    || orig_norm.starts_with(sk)
                    || extracted_norm.as_deref() == Some(sk.as_str())
                    || extracted_orig.as_deref() == Some(sk.as_str()))
        });
        if !matches {
            continue;
        }

        filtered.push(cand);
    }

    // Deduplicate entries where TMDB has both a TV and Movie duplicate with identical normalized
    // title and release year (e.g. `宇宙战舰大和号2205 前章 -TAKE OFF-` listed as both TV & Movie).
    // Prefer the entry with richer metadata (overview / vote_average / movie for specials).
    let mut best_by_title_year: HashMap<(String, String), usize> = HashMap::new();
    let mut keep = vec![true; filtered.len()];
    for (idx, item) in filtered.iter().enumerate() {
        let tkey = normalize_stem_key(&item.title);
        let ykey = item
            .release_date
            .as_deref()
            .and_then(|d| d.get(..4))
            .unwrap_or("")
            .to_string();
        if tkey.is_empty() || ykey.is_empty() {
            continue;
        }
        let key = (tkey, ykey);
        if let Some(&prev_idx) = best_by_title_year.get(&key) {
            let prev = &filtered[prev_idx];
            // Only collapse cross-type duplicates (tv vs movie with exact same title + year)
            if prev.media_type != item.media_type {
                let item_score = (if !item.overview.is_empty() { 2 } else { 0 })
                    + (if item.vote_average > 0.0 { 1 } else { 0 })
                    + (if item.media_type == "movie" { 1 } else { 0 });
                let prev_score = (if !prev.overview.is_empty() { 2 } else { 0 })
                    + (if prev.vote_average > 0.0 { 1 } else { 0 })
                    + (if prev.media_type == "movie" { 1 } else { 0 });
                if item_score > prev_score {
                    keep[prev_idx] = false;
                    best_by_title_year.insert(key, idx);
                } else {
                    keep[idx] = false;
                }
            }
        } else {
            best_by_title_year.insert(key, idx);
        }
    }

    let mut out: Vec<TmdbSummary> = filtered
        .into_iter()
        .enumerate()
        .filter_map(|(i, item)| keep[i].then_some(item))
        .collect();

    out.sort_by(|a, b| {
        let da = a
            .release_date
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("9999-99-99");
        let db = b
            .release_date
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("9999-99-99");
        da.cmp(db)
            .then_with(|| a.media_type.cmp(&b.media_type))
            .then_with(|| a.title.cmp(&b.title))
    });
    out
}

pub fn canonical_franchise_stem_key(s: &str) -> Option<String> {
    extract_franchise_stem(s)
        .map(|st| normalize_stem_key(&st))
        .filter(|k| k.chars().count() >= 3)
}

pub fn format_collection_display_name(raw: &str) -> String {
    clean_collection_display_name(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_media(
        id: i64,
        tmdb_id: i64,
        media_type: &str,
        title: &str,
        year: i64,
        col_id: Option<i64>,
        col_name: Option<&str>,
    ) -> MediaItem {
        MediaItem {
            id,
            tmdb_id,
            media_type: media_type.into(),
            title: title.into(),
            original_title: None,
            year: Some(year),
            overview: None,
            poster_path: None,
            backdrop_path: None,
            is_anime: true,
            monitored: true,
            status: "available".into(),
            jellyfin_item_id: Some(format!("jf-{id}")),
            search_aliases_json: "[]".into(),
            profile_id: None,
            library_path: Some(format!("/mnt/NAS/media/{title}")),
            subtitle_status: "external".into(),
            subtitle_summary: None,
            naming_compliant: true,
            suggested_path: None,
            collection_id: col_id,
            collection_name: col_name.map(ToString::to_string),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn groups_ghost_in_the_shell_movies_and_tv_without_merging_unrelated_titles() {
        let items = vec![
            mk_media(1, 9323, "movie", "攻壳机动队", 1995, Some(230), Some("攻壳机动队（系列）")),
            mk_media(2, 12140, "movie", "攻壳机动队2：无罪", 2004, Some(230), Some("攻壳机动队（系列）")),
            mk_media(3, 196750, "movie", "攻壳机动队：崛起1", 2013, Some(285564), Some("攻壳机动队：崛起（系列）")),
            mk_media(4, 18839, "movie", "攻壳机动队SAC：笑面男", 2005, None, None),
            mk_media(5, 1095, "tv", "攻壳机动队 STAND ALONE COMPLEX", 2002, None, None),
            mk_media(6, 62070, "tv", "攻壳机动队 ARISE", 2015, None, None),
            mk_media(7, 42509, "tv", "Steins;Gate", 2011, None, None),
            mk_media(8, 76121, "tv", "Steins;Gate 0", 2018, None, None),
            mk_media(9, 8392, "movie", "龙猫", 1988, None, None),
            mk_media(10, 129, "movie", "千与千寻", 2001, None, None),
        ];

        let cols = build_franchise_collections(&items);
        assert_eq!(cols.len(), 2, "got: {cols:#?}");
        assert_eq!(cols[0].name, "攻壳机动队系列");
        assert_eq!(cols[0].members.len(), 6);
        assert_eq!(cols[0].movie_count, 4);
        assert_eq!(cols[0].tv_count, 2);
        assert_eq!(cols[1].members.len(), 2);
        assert_eq!(cols[1].name, "Steins;Gate 系列");

        // Regression checks for parenthesized TMDB collection suffixes & Rebuild suffixes
        assert_eq!(clean_collection_display_name("空之境界（系列）"), "空之境界系列");
        assert_eq!(clean_collection_display_name("疾速追杀（系列）"), "疾速追杀系列");
        assert_eq!(
            extract_franchise_stem("福音战士新剧场版：序").as_deref(),
            Some("福音战士")
        );
    }

    #[test]
    fn filters_yamato_franchise_candidates_cleanly() {
        let mk = |mt: &str, id: i64, title: &str, date: &str| TmdbSummary {
            tmdb_id: id,
            media_type: mt.into(),
            title: title.into(),
            original_title: None,
            overview: "desc".into(),
            poster_path: None,
            backdrop_path: None,
            release_date: Some(date.into()),
            vote_average: 7.5,
            is_anime: true,
            in_library: false,
            library_status: None,
        };

        let candidates = vec![
            mk("tv", 13339, "宇宙战舰大和号", "1974-10-06"),
            mk("movie", 49734, "宇宙战舰大和号 完结篇", "1983-03-19"), // already in collection
            mk("tv", 45844, "宇宙战舰大和号2199", "2013-04-07"),
            mk("movie", 1274258, "宇宙战舰大和号2199 第二章 “死战太阳系” 剧场上映版", "2012-06-30"), // chapter recut
            mk("movie", 267963, "宇宙战舰大和号2199 星巡的方舟", "2014-12-06"),
            mk("tv", 304669, "宇宙战舰大和号2202 爱的战士们", "2018-10-05"),
            mk("movie", 1372264, "宇宙战舰大和号2202 爱的战士们 第一章「嚆矢篇」", "2017-02-06"), // chapter recut
            mk("tv", 240319, "宇宙战舰大和号2205 新的旅程 前章 -TAKE OFF-", "2021-10-08"), // duplicate of movie
            mk("movie", 860104, "宇宙战舰大和号2205 新的旅程 前章 -TAKE OFF-", "2021-10-08"),
            mk("movie", 99999, "银河铁道999", "1979-08-04"), // unrelated IP
        ];

        let stems = vec![canonical_franchise_stem_key("宇宙战舰大和号 完结篇").unwrap()];
        let mut exclude = HashSet::new();
        exclude.insert(("movie".to_string(), 49734));

        let out = filter_franchise_candidates(candidates, &stems, &exclude);
        let ids: Vec<(String, i64)> = out.into_iter().map(|x| (x.media_type, x.tmdb_id)).collect();
        assert_eq!(
            ids,
            vec![
                ("tv".into(), 13339),
                ("tv".into(), 45844),
                ("movie".into(), 267963),
                ("tv".into(), 304669),
                ("movie".into(), 860104),
            ]
        );
    }
}
