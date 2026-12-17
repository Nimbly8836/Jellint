//! Conservative text-anchor alignment and multi-segment nonlinear edit guard
//! against embedded English dialogue tracks.
//!
//! Ported from `finalpi/bazarr` (`reference_alignment.py` + `segmented_alignment.py`).
//! Performs unique dialogue anchor matching (`similarity >= 0.90`), monotonic crossing
//! rejection, even/odd holdout verification, local 2-minute region P90 checks, and
//! subtitle-free edit-boundary guards (`gap >= 2s` + uniqueness margin `>= 1s`).

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;

use crate::engine::subtitle_coverage::strip_vtt_non_cue_blocks;
use crate::engine::timing::{apply_timing_segments, TimingSegment};

const MIN_SIMILARITY: f64 = 0.90;
const MIN_WORDS: usize = 4;
const MIN_CHARS: usize = 12;
const MIN_ANCHORS_SEG: usize = 24;
const MIN_ANCHORS_GLOBAL: usize = 12;
pub const MIN_OFFSET_CORRECTION: f64 = 0.75;

fn re_strip_markup() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{[^}]*\}|<[^>]*>|\[[^\]]*\]").unwrap())
}

fn re_en_tokens() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)[a-z]+(?:'[a-z]+)*|\d+").unwrap())
}

fn re_srt_vtt_ts() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^\s*(?:(\d{1,3}):)?(\d{1,2}):(\d{2})[,.](\d{1,3})\s*-->\s*(?:(\d{1,3}):)?(\d{1,2}):(\d{2})[,.](\d{1,3})",
        )
        .unwrap()
    })
}

fn re_ass_line() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*Dialogue\s*:\s*[^,]*,\s*(\d+):(\d{2}):(\d{2})\.(\d{1,3})\s*,\s*(\d+):(\d{2}):(\d{2})\.(\d{1,3})\s*,[^,]*,[^,]*,[^,]*,[^,]*,[^,]*,[^,]*,(.*)$",
        )
        .unwrap()
    })
}

fn has_han(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{3400}'..='\u{9FFF}').contains(&c))
}

/// Extracts normalized English dialogue text from a cue, isolating English lines from
/// bilingual subtitles so Latin names inside Chinese lines never pollute matching.
pub fn extract_english_dialogue(text: &str) -> (String, usize) {
    let unescaped = text
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace('’', "'")
        .replace('‘', "'");
    let stripped = re_strip_markup().replace_all(&unescaped, " ");
    let lined = stripped
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ");
    let lines: Vec<&str> = lined.lines().collect();
    let en_lines: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| !has_han(l) && l.chars().any(|c| c.is_ascii_alphabetic()))
        .collect();
    let chosen = if en_lines.is_empty() {
        lines.join(" ")
    } else {
        en_lines.join(" ")
    };
    let no_han: String = chosen
        .chars()
        .map(|c| if ('\u{3400}'..='\u{9FFF}').contains(&c) { ' ' } else { c.to_ascii_lowercase() })
        .collect();
    let tokens: Vec<String> = re_en_tokens()
        .find_iter(&no_han)
        .map(|m| m.as_str().replace('\'', ""))
        .collect();
    let alpha_words = tokens
        .iter()
        .filter(|t| t.chars().any(|c| c.is_ascii_alphabetic()))
        .count();
    (tokens.join(" "), alpha_words)
}

#[derive(Debug, Clone)]
pub struct DialogueEntry {
    pub start: f64,
    pub end: f64,
    pub normalized: String,
    pub words: usize,
    pub ids: Vec<usize>,
    pub window: i64,
}

fn parse_hms(h: Option<&str>, m: &str, s: &str, f: &str) -> Option<f64> {
    let hv: f64 = h.unwrap_or("0").parse().ok()?;
    let mv: f64 = m.parse().ok()?;
    let sv: f64 = s.parse().ok()?;
    let fv = match f.len() {
        1 => f.parse::<f64>().ok()? / 10.0,
        2 => f.parse::<f64>().ok()? / 100.0,
        _ => f[..3.min(f.len())].parse::<f64>().ok()? / 1000.0,
    };
    let out = hv * 3600.0 + mv * 60.0 + sv + fv;
    out.is_finite().then_some(out)
}

pub fn parse_dialogue_entries(text: &str) -> Vec<DialogueEntry> {
    let cleaned = strip_vtt_non_cue_blocks(text);
    let is_ass = cleaned.contains("[Events]") || cleaned.contains("Dialogue:");
    let mut entries = Vec::new();
    let mut cue_idx = 0usize;

    if is_ass {
        for line in cleaned.lines() {
            if let Some(caps) = re_ass_line().captures(line) {
                let idx = cue_idx;
                cue_idx += 1;
                if let (Some(st), Some(en)) = (
                    parse_hms(Some(&caps[1]), &caps[2], &caps[3], &caps[4]),
                    parse_hms(Some(&caps[5]), &caps[6], &caps[7], &caps[8]),
                ) {
                    if en > st && en - st <= 20.0 {
                        let (norm, words) = extract_english_dialogue(&caps[9]);
                        if !norm.is_empty() {
                            entries.push(DialogueEntry {
                                start: st,
                                end: en,
                                normalized: norm,
                                words,
                                ids: vec![idx],
                                window: (st / 120.0).floor() as i64,
                            });
                        }
                    }
                }
            }
        }
    } else {
        let lines: Vec<&str> = cleaned.lines().collect();
        let mut i = 0usize;
        while i < lines.len() {
            if let Some(caps) = re_srt_vtt_ts().captures(lines[i]) {
                let idx = cue_idx;
                cue_idx += 1;
                let st = parse_hms(caps.get(1).map(|m| m.as_str()), &caps[2], &caps[3], &caps[4]);
                let en = parse_hms(caps.get(5).map(|m| m.as_str()), &caps[6], &caps[7], &caps[8]);
                i += 1;
                let mut body = Vec::new();
                while i < lines.len() && !lines[i].trim().is_empty() {
                    body.push(lines[i].trim());
                    i += 1;
                }
                if let (Some(s), Some(e)) = (st, en) {
                    if e > s && e - s <= 20.0 {
                        let (norm, words) = extract_english_dialogue(&body.join("\n"));
                        if !norm.is_empty() {
                            entries.push(DialogueEntry {
                                start: s,
                                end: e,
                                normalized: norm,
                                words,
                                ids: vec![idx],
                                window: (s / 120.0).floor() as i64,
                            });
                        }
                    }
                }
            } else {
                i += 1;
            }
        }
    }
    entries
}

fn build_unique_units(entries: &[DialogueEntry]) -> Vec<DialogueEntry> {
    let mut ordered: Vec<DialogueEntry> = entries
        .iter()
        .filter(|e| e.end - e.start <= 20.0)
        .cloned()
        .collect();
    ordered.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.end.total_cmp(&b.end)));

    let mut units = ordered.clone();
    for pair in ordered.windows(2) {
        let (first, second) = (&pair[0], &pair[1]);
        let gap = second.start - first.end;
        let combined_end = first.end.max(second.end);
        if first.window == second.window && (-2.0..=2.0).contains(&gap) && combined_end - first.start <= 20.0 {
            let mut ids = first.ids.clone();
            ids.extend_from_slice(&second.ids);
            units.push(DialogueEntry {
                start: first.start,
                end: combined_end,
                normalized: format!("{} {}", first.normalized, second.normalized),
                words: first.words + second.words,
                ids,
                window: first.window,
            });
        }
    }

    let mut groups: HashMap<String, Vec<DialogueEntry>> = HashMap::new();
    for u in units {
        if u.words >= MIN_WORDS && u.normalized.len() >= MIN_CHARS {
            groups.entry(u.normalized.clone()).or_default().push(u);
        }
    }

    let mut unique = Vec::new();
    for (_, grp) in groups {
        let first = &grp[0];
        let ambiguous = grp
            .iter()
            .skip(1)
            .any(|e| (e.start - first.start).abs() > 0.25 || (e.end - first.end).abs() > 0.25);
        if !ambiguous {
            unique.push(first.clone());
        }
    }
    unique
}

/// Dice-like character bigram + LCS ratio approximation matching Python's `SequenceMatcher.ratio()`.
fn sequence_similarity(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let total = ab.len() + bb.len();
    if total == 0 {
        return 1.0;
    }
    // Quick upper bound
    if (2 * ab.len().min(bb.len())) as f64 / (total as f64) < MIN_SIMILARITY {
        return 0.0;
    }
    // Exact LCS DP on ASCII normalized strings (short subtitle lines <= 200 chars)
    let m = ab.len();
    let n = bb.len();
    if m > 400 || n > 400 {
        return 0.0;
    }
    let mut prev = vec![0usize; n + 1];
    let mut curr = vec![0usize; n + 1];
    for i in 1..=m {
        for j in 1..=n {
            if ab[i - 1] == bb[j - 1] {
                curr[j] = prev[j - 1] + 1;
            } else {
                curr[j] = prev[j].max(curr[j - 1]);
            }
        }
        std::mem::swap(&mut prev, &mut curr);
        curr.fill(0);
    }
    (2.0 * prev[n] as f64) / (total as f64)
}

#[derive(Debug, Clone)]
struct Anchor {
    candidate_start: f64,
    candidate_end: f64,
    reference_start: f64,
    reference_end: f64,
    candidate_ids: Vec<usize>,
    reference_ids: Vec<usize>,
}

fn match_anchors(candidates: &[DialogueEntry], references: &[DialogueEntry]) -> Vec<Anchor> {
    let exact: HashMap<&str, usize> = candidates
        .iter()
        .enumerate()
        .map(|(i, c)| (c.normalized.as_str(), i))
        .collect();
    let mut word_index: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, c) in candidates.iter().enumerate() {
        let uniq: HashSet<&str> = c.normalized.split_whitespace().collect();
        for w in uniq {
            word_index.entry(w).or_default().push(i);
        }
    }

    let mut proposed: Vec<(f64, usize, usize)> = Vec::new();
    for (r_idx, r) in references.iter().enumerate() {
        if let Some(&c_idx) = exact.get(r.normalized.as_str()) {
            proposed.push((1.0, r_idx, c_idx));
            continue;
        }
        let target_words: HashSet<&str> = r.normalized.split_whitespace().collect();
        let mut overlaps: HashMap<usize, usize> = HashMap::new();
        for w in &target_words {
            if let Some(list) = word_index.get(w) {
                for &c_idx in list {
                    *overlaps.entry(c_idx).or_insert(0) += 1;
                }
            }
        }
        let min_overlap = ((target_words.len() as f64) * 0.5).ceil().max(2.0) as usize;
        let mut hits: Vec<(f64, usize)> = Vec::new();
        for (c_idx, ov) in overlaps {
            if ov < min_overlap {
                continue;
            }
            let sim = sequence_similarity(&candidates[c_idx].normalized, &r.normalized);
            if sim >= MIN_SIMILARITY {
                hits.push((sim, c_idx));
            }
        }
        if hits.is_empty() {
            continue;
        }
        hits.sort_by(|a, b| b.0.total_cmp(&a.0));
        let best = hits[0];
        let best_ids: HashSet<usize> = candidates[best.1].ids.iter().copied().collect();
        let ambiguous = hits
            .iter()
            .skip(1)
            .any(|&(_, other)| candidates[other].ids.iter().all(|id| !best_ids.contains(id)));
        if ambiguous {
            continue;
        }
        proposed.push((best.0, r_idx, best.1));
    }

    proposed.sort_by(|a, b| {
        b.0.total_cmp(&a.0).then_with(|| {
            let len_a = references[a.1].ids.len() + candidates[a.2].ids.len();
            let len_b = references[b.1].ids.len() + candidates[b.2].ids.len();
            len_a.cmp(&len_b)
        })
    });

    let mut used_c: HashSet<usize> = HashSet::new();
    let mut used_r: HashSet<usize> = HashSet::new();
    let mut anchors = Vec::new();
    for (_, r_idx, c_idx) in proposed {
        let c = &candidates[c_idx];
        let r = &references[r_idx];
        if c.ids.iter().any(|id| used_c.contains(id)) || r.ids.iter().any(|id| used_r.contains(id)) {
            continue;
        }
        for &id in &c.ids {
            used_c.insert(id);
        }
        for &id in &r.ids {
            used_r.insert(id);
        }
        anchors.push(Anchor {
            candidate_start: c.start,
            candidate_end: c.end,
            reference_start: r.start,
            reference_end: r.end,
            candidate_ids: c.ids.clone(),
            reference_ids: r.ids.clone(),
        });
    }
    anchors.sort_by(|a, b| a.candidate_start.total_cmp(&b.candidate_start));
    anchors
}

fn median(mut vals: Vec<f64>) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(f64::total_cmp);
    let mid = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[mid]
    } else {
        (vals[mid - 1] + vals[mid]) * 0.5
    }
}

fn percentile(mut vals: Vec<f64>, frac: f64) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(f64::total_cmp);
    let pos = ((vals.len() - 1) as f64) * frac;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    vals[lo] + (vals[hi] - vals[lo]) * (pos - (lo as f64))
}

fn fit_linear_model(anchors: &[Anchor]) -> (f64, f64) {
    let mut slopes = Vec::new();
    let stride = (anchors.len() / 24).max(1);
    let sampled: Vec<&Anchor> = anchors.iter().step_by(stride).collect();
    for (i, left) in sampled.iter().enumerate() {
        for right in sampled.iter().skip(i + 1) {
            let span = right.candidate_start - left.candidate_start;
            if span >= 30.0 {
                slopes.push((right.reference_start - left.reference_start) / span);
            }
        }
    }
    let rate = if slopes.is_empty() {
        1.0
    } else {
        median(slopes)
    };
    let offset = median(
        anchors
            .iter()
            .map(|a| a.reference_start - rate * a.candidate_start)
            .collect(),
    );
    (rate, offset)
}

fn local_regions_ok(rows: &[Anchor], rate: f64, offset: f64) -> bool {
    let mut by_region: HashMap<i64, Vec<&Anchor>> = HashMap::new();
    for a in rows {
        by_region
            .entry((a.candidate_start / 120.0).floor() as i64)
            .or_default()
            .push(a);
    }
    for (_, chunk) in by_region {
        if chunk.len() < 2 {
            return false;
        }
        let errors: Vec<f64> = chunk
            .iter()
            .map(|a| (a.reference_start - (a.candidate_start * rate + offset)).abs())
            .collect();
        let end_errors: Vec<f64> = chunk
            .iter()
            .map(|a| (a.reference_end - (a.candidate_end * rate + offset)).abs())
            .collect();
        let max_err = errors.iter().copied().fold(0.0f64, f64::max);
        if percentile(errors, 0.9) > 0.8 || max_err > 2.0 || percentile(end_errors, 0.9) > 2.5 {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone)]
pub struct ReferenceAlignOutcome {
    pub accepted: bool,
    pub authoritative_reject: bool,
    pub corrected: bool,
    pub segments: Vec<TimingSegment>,
    pub anchor_count: usize,
    pub detail: String,
    pub aligned_text: Option<String>,
}

/// Performs conservative text-anchor alignment (supporting global and multi-segment nonlinear edits)
/// between a candidate subtitle and an embedded English reference subtitle.
pub fn align_against_embedded_english(
    candidate_text: &str,
    reference_text: &str,
    duration_secs: f64,
    auto_shift: bool,
) -> ReferenceAlignOutcome {
    let mut out = ReferenceAlignOutcome {
        accepted: false,
        authoritative_reject: false,
        corrected: false,
        segments: Vec::new(),
        anchor_count: 0,
        detail: "insufficient_dialogue_coverage".to_string(),
        aligned_text: None,
    };

    let cand_entries = parse_dialogue_entries(candidate_text);
    let ref_entries = parse_dialogue_entries(reference_text);
    if cand_entries.is_empty() || ref_entries.is_empty() {
        return out;
    }

    let cand_units = build_unique_units(&cand_entries);
    let ref_units = build_unique_units(&ref_entries);
    let mut anchors = match_anchors(&cand_units, &ref_units);

    // Drop isolated crossing anchors; reject substantial dialogue reordering
    let mut crossed: HashSet<usize> = HashSet::new();
    for i in 0..anchors.len().saturating_sub(1) {
        if anchors[i + 1].reference_start <= anchors[i].reference_start {
            crossed.insert(i);
            crossed.insert(i + 1);
        }
    }
    if !crossed.is_empty() {
        let allowed = ((anchors.len() as f64) * 0.02).ceil().max(2.0) as usize;
        if crossed.len() > allowed {
            out.authoritative_reject = true;
            out.detail = "non_monotonic_dialogue".to_string();
            return out;
        }
        anchors = anchors
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !crossed.contains(i))
            .map(|(_, a)| a)
            .collect();
    }

    out.anchor_count = anchors.len();
    // If both tracks clearly carry rich English dialogue (>= 80 cues each) yet barely share anchors,
    // authoritatively flag dialogue mismatch (wrong episode / wrong movie).
    let usable_cand_cues: HashSet<usize> = cand_entries
        .iter()
        .filter(|e| e.words >= MIN_WORDS)
        .flat_map(|e| e.ids.iter().copied())
        .collect();
    let usable_ref_cues: HashSet<usize> = ref_entries
        .iter()
        .filter(|e| e.words >= MIN_WORDS)
        .flat_map(|e| e.ids.iter().copied())
        .collect();

    if anchors.len() < MIN_ANCHORS_GLOBAL {
        if usable_cand_cues.len() >= 80 && usable_ref_cues.len() >= 80 {
            out.authoritative_reject = true;
            out.detail = "dialogue_text_mismatch".to_string();
        }
        return out;
    }

    if anchors.len() < MIN_ANCHORS_SEG {
        // Not enough anchors for full segmented verification; try global-only check if well distributed
        let (rate, offset) = fit_linear_model(&anchors);
        let inliers = anchors
            .iter()
            .filter(|a| (a.reference_start - (a.candidate_start * rate + offset)).abs() <= 2.0)
            .count();
        let inlier_ratio = inliers as f64 / anchors.len() as f64;
        if inlier_ratio >= 0.85 && (0.94..=1.06).contains(&rate) && offset.abs() <= 300.0 {
            if offset.abs() < MIN_OFFSET_CORRECTION && (rate - 1.0).abs() < 1e-4 {
                out.accepted = true;
                out.detail = "global_anchors_verified".to_string();
                return out;
            }
            if auto_shift {
                let seg = TimingSegment {
                    start_secs: 0.0,
                    end_secs: duration_secs + 600.0,
                    rate,
                    offset_secs: offset,
                };
                out.accepted = true;
                out.corrected = true;
                out.segments = vec![seg.clone()];
                out.aligned_text = Some(apply_timing_segments(candidate_text, &[seg]));
                out.detail = "global_anchors_corrected".to_string();
                return out;
            }
        }
        return out;
    }

    // Coverage checks across 2-minute bins and edge distances
    let cand_bins: HashSet<i64> = cand_entries
        .iter()
        .filter(|e| e.words >= MIN_WORDS)
        .map(|e| (e.start / 120.0).floor() as i64)
        .collect();
    let matched_bins: HashSet<i64> = anchors
        .iter()
        .map(|a| (a.candidate_start / 120.0).floor() as i64)
        .collect();
    let matched_cand_ids: HashSet<usize> = anchors
        .iter()
        .flat_map(|a| a.candidate_ids.iter().copied())
        .collect();
    let matched_ref_ids: HashSet<usize> = anchors
        .iter()
        .flat_map(|a| a.reference_ids.iter().copied())
        .collect();
    let cand_cov = matched_cand_ids.intersection(&usable_cand_cues).count() as f64
        / usable_cand_cues.len().max(1) as f64;
    let ref_cov = matched_ref_ids.intersection(&usable_ref_cues).count() as f64
        / usable_ref_cues.len().max(1) as f64;

    let first_cand_start = cand_entries
        .iter()
        .map(|e| e.start)
        .fold(f64::INFINITY, f64::min);
    let last_cand_end = cand_entries
        .iter()
        .map(|e| e.end)
        .fold(f64::NEG_INFINITY, f64::max);

    if !cand_bins.is_subset(&matched_bins)
        || cand_cov < 0.65
        || ref_cov < 0.65
        || anchors[0].candidate_start - first_cand_start > 45.0
        || last_cand_end - anchors.last().unwrap().candidate_end > 45.0
    {
        return out;
    }

    if anchors
        .windows(2)
        .any(|w| w[1].reference_start <= w[0].reference_start)
    {
        out.authoritative_reject = true;
        out.detail = "non_monotonic_dialogue".to_string();
        return out;
    }

    // Already aligned byte-for-byte
    if local_regions_ok(&anchors, 1.0, 0.0) {
        out.accepted = true;
        out.detail = "all_regions_verified".to_string();
        return out;
    }

    if !auto_shift {
        out.authoritative_reject = true;
        out.detail = "timing_mismatch_shift_disabled".to_string();
        return out;
    }

    // Even/odd holdout split
    let training: Vec<Anchor> = anchors.iter().step_by(2).cloned().collect();
    let heldout: Vec<Anchor> = anchors.iter().skip(1).step_by(2).cloned().collect();

    let (global_rate, global_off) = fit_linear_model(&training);
    let mut groups: Vec<Vec<Anchor>> = vec![training.clone()];
    if !((0.94..=1.06).contains(&global_rate) && local_regions_ok(&heldout, global_rate, global_off))
    {
        // Multi-segment step-jump detection from training anchors only
        groups = vec![Vec::new()];
        for i in 0..training.len() {
            if i >= 3 && i + 2 < training.len() {
                let before = median(
                    training[i - 3..i]
                        .iter()
                        .map(|x| x.reference_start - x.candidate_start)
                        .collect(),
                );
                let after = median(
                    training[i..i + 3]
                        .iter()
                        .map(|x| x.reference_start - x.candidate_start)
                        .collect(),
                );
                let adj = (training[i].reference_start - training[i].candidate_start)
                    - (training[i - 1].reference_start - training[i - 1].candidate_start);
                if (after - before).abs() > 1.5
                    && adj.abs() > 1.5
                    && groups.last().unwrap().len() >= 6
                {
                    groups.push(Vec::new());
                }
            }
            groups.last_mut().unwrap().push(training[i].clone());
        }
    }

    // Edit-boundary silent-gap & uniqueness guards
    let mut cuts: Vec<f64> = Vec::new();
    let mut sorted_entries = cand_entries.clone();
    sorted_entries.sort_by(|a, b| a.start.total_cmp(&b.start));

    for pair in groups.windows(2) {
        let gap_start = pair[0].last().unwrap().candidate_end;
        let gap_end = pair[1].first().unwrap().candidate_start;
        if !(0.0..=30.0).contains(&(gap_end - gap_start)) {
            out.detail = "uncertain_edit_boundary".to_string();
            return out;
        }
        let mut cursor = gap_start;
        let mut gaps: Vec<(f64, f64)> = Vec::new();
        for e in &sorted_entries {
            if e.end <= gap_start || e.start >= gap_end {
                continue;
            }
            if e.start > cursor {
                gaps.push((cursor, e.start));
            }
            cursor = cursor.max(e.end);
        }
        if cursor < gap_end {
            gaps.push((cursor, gap_end));
        }
        gaps.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
        if gaps.is_empty()
            || (gaps[0].1 - gaps[0].0) < 2.0
            || (gaps.len() > 1 && (gaps[0].1 - gaps[0].0) < (gaps[1].1 - gaps[1].0) + 1.0)
        {
            out.detail = "uncertain_edit_boundary".to_string();
            return out;
        }
        cuts.push((gaps[0].0 + gaps[0].1) * 0.5);
    }

    // Fit & verify each segment against heldout anchors
    let mut segments: Vec<TimingSegment> = Vec::new();
    for (i, group) in groups.iter().enumerate() {
        let left = if i == 0 { 0.0 } else { cuts[i - 1] };
        let right = if i < cuts.len() {
            cuts[i]
        } else {
            duration_secs + 30.0
        };
        let check: Vec<Anchor> = heldout
            .iter()
            .filter(|a| a.candidate_start >= left && a.candidate_start < right)
            .cloned()
            .collect();
        if group.len() < 6 || check.len() < 4 {
            out.detail = "insufficient_segment_evidence".to_string();
            return out;
        }
        let (rate, offset) = fit_linear_model(group);
        if !(0.94..=1.06).contains(&rate)
            || offset.abs() > 300.0
            || !local_regions_ok(&check, rate, offset)
        {
            out.detail = "heldout_segment_failed".to_string();
            return out;
        }
        segments.push(TimingSegment {
            start_secs: left,
            end_secs: right,
            rate,
            offset_secs: offset,
        });
    }

    // Guard against cues crossing cut boundaries or producing invalid timestamps
    for e in &cand_entries {
        let Some(seg) = segments
            .iter()
            .find(|s| e.start >= s.start_secs && e.start < s.end_secs)
        else {
            out.detail = "cue_crosses_unverified_boundary".to_string();
            return out;
        };
        if e.end > seg.end_secs {
            out.detail = "cue_crosses_unverified_boundary".to_string();
            return out;
        }
        let ns = e.start * seg.rate + seg.offset_secs;
        let ne = e.end * seg.rate + seg.offset_secs;
        if ns < 0.0 || ne <= ns || ne > duration_secs + 30.0 {
            out.detail = "invalid_corrected_timestamp".to_string();
            return out;
        }
    }

    // Serialize and re-verify heldout anchors on actual serialized output
    let serialized = apply_timing_segments(candidate_text, &segments);
    let reparsed = parse_dialogue_entries(&serialized);
    let reparsed_by_id: HashMap<usize, (f64, f64)> = reparsed
        .iter()
        .filter_map(|e| e.ids.first().map(|&id| (id, (e.start, e.end))))
        .collect();
    for a in &heldout {
        let mut st = f64::INFINITY;
        let mut en = f64::NEG_INFINITY;
        for id in &a.candidate_ids {
            if let Some(&(s, e)) = reparsed_by_id.get(id) {
                st = st.min(s);
                en = en.max(e);
            }
        }
        if !st.is_finite()
            || !en.is_finite()
            || (st - a.reference_start).abs() > 2.0
            || (en - a.reference_end).abs() > 3.0
        {
            out.detail = "serialized_holdout_failed".to_string();
            return out;
        }
    }

    out.accepted = true;
    out.corrected = true;
    out.segments = segments;
    out.aligned_text = Some(serialized);
    out.detail = "reference_segmented_correction".to_string();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_srt(cues: &[(f64, f64, &str)]) -> String {
        let mut out = String::new();
        for (idx, (s, e, txt)) in cues.iter().enumerate() {
            let fmt = |t: f64| {
                let ms = (t * 1000.0).round() as u64;
                format!(
                    "{:02}:{:02}:{:02},{:03}",
                    ms / 3_600_000,
                    (ms % 3_600_000) / 60_000,
                    (ms % 60_000) / 1000,
                    ms % 1000
                )
            };
            out.push_str(&format!("{}\n{} --> {}\n{txt}\n\n", idx + 1, fmt(*s), fmt(*e)));
        }
        out
    }

    #[test]
    fn isolates_english_line_from_bilingual_subtitle() {
        let (norm, words) = extract_english_dialogue("查理 我们走吧\nCharlie, let's get out of here!");
        assert_eq!(norm, "charlie lets get out of here");
        assert_eq!(words, 6);
    }

    #[test]
    fn aligns_multi_segment_shift_across_clean_silent_gap() {
        let mut ref_cues: Vec<(f64, f64, String)> = Vec::new();
        let mut cand_cues: Vec<(f64, f64, String)> = Vec::new();
        // 36 unique cues: first 18 shifted by +5.0s, clean 8s silent gap, last 18 shifted by +12.0s
        for i in 0..36usize {
            let base = if i < 18 {
                10.0 + (i as f64) * 8.0
            } else {
                164.0 + ((i - 18) as f64) * 8.0
            };
            let line = format!("Unique dialogue sentence number {i} spoken clearly here");
            let offset = if i < 18 { 5.0 } else { 12.0 };
            cand_cues.push((base, base + 2.5, line.clone()));
            ref_cues.push((base + offset, base + 2.5 + offset, line));
        }
        let ref_refs: Vec<(f64, f64, &str)> = ref_cues
            .iter()
            .map(|(s, e, t)| (*s, *e, t.as_str()))
            .collect();
        let cand_refs: Vec<(f64, f64, &str)> = cand_cues
            .iter()
            .map(|(s, e, t)| (*s, *e, t.as_str()))
            .collect();
        let res = align_against_embedded_english(&make_srt(&cand_refs), &make_srt(&ref_refs), 450.0, true);
        assert!(res.accepted, "detail={}", res.detail);
        assert!(res.corrected);
        assert_eq!(res.segments.len(), 2);
        assert!((res.segments[0].offset_secs - 5.0).abs() < 0.3);
        assert!((res.segments[1].offset_secs - 12.0).abs() < 0.3);
    }
}
