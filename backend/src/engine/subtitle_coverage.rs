//! Full-dialogue subtitle coverage & parser-loss pre-validation.
//!
//! Ported from `finalpi/bazarr` (`custom_libs/subliminal_patch/subtitle_coverage.py`).
//! Rejects oversized/null-byte files, substantial parser losses (`parse_ratio < 0.8`),
//! and obvious fragments (`span_ratio < 0.25 && occupied_bins < 3`) before audio timing alignment.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

pub const BIN_COUNT: usize = 10;
pub const MIN_PARSE_RATIO: f64 = 0.8;
pub const MAX_TEXT_LENGTH: usize = 2_000_000;

fn re_vtt_header() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\u{feff}?\s*WEBVTT(?:\s|$)").unwrap())
}

fn re_vtt_ignored_block() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:NOTE(?:\s|$)|STYLE(?:\s|$)|REGION(?:\s|$))").unwrap())
}

fn re_time_row() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^\s*(?:(?P<h1>-?\d{1,3}):)?(?P<m1>\d{1,2}):(?P<s1>\d{2})[,.](?P<f1>\d{1,3})\s*-->\s*(?:(?P<h2>-?\d{1,3}):)?(?P<m2>\d{1,2}):(?P<s2>\d{2})[,.](?P<f2>\d{1,3})(?:\s|$)",
        )
        .unwrap()
    })
}

fn re_ass_dialogue_line() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*Dialogue\s*:\s*[^,]*,\s*(\d+):(\d{2}):(\d{2})\.(\d{1,3})\s*,\s*(\d+):(\d{2}):(\d{2})\.(\d{1,3})\s*,[^,]*,[^,]*,[^,]*,[^,]*,[^,]*,[^,]*,(.*)$",
        )
        .unwrap()
    })
}

fn re_ass_declared_line() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?im)^\s*Dialogue\s*:").unwrap())
}

fn re_tags() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{[^}]*\}|<[^>]*>").unwrap())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageClass {
    Full,
    Limited,
    Fragment,
    Partial,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleCoverageReport {
    pub accepted: bool,
    pub reason: String,
    pub coverage_class: CoverageClass,
    pub format: Option<String>,
    pub dialogue_cues: usize,
    pub declared_cues: Option<usize>,
    pub parse_ratio: Option<f64>,
    pub span_ratio: Option<f64>,
    pub occupied_bins: Vec<usize>,
}

/// Strips WebVTT `NOTE`, `STYLE`, and `REGION` blocks so example timestamps inside comments
/// are never misinterpreted as dialogue cues.
pub fn strip_vtt_non_cue_blocks(text: &str) -> String {
    if !re_vtt_header().is_match(text) {
        return text.to_string();
    }
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    normalized
        .split("\n\n")
        .filter(|block| !re_vtt_ignored_block().is_match(block))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn parse_ts(h: Option<&str>, m: &str, s: &str, frac: &str) -> Option<f64> {
    let hv: f64 = h.unwrap_or("0").parse().ok()?;
    let mv: f64 = m.parse().ok()?;
    let sv: f64 = s.parse().ok()?;
    if hv < 0.0 || mv < 0.0 || sv < 0.0 {
        return None;
    }
    let frac_secs = match frac.len() {
        1 => frac.parse::<f64>().ok()? / 10.0,
        2 => frac.parse::<f64>().ok()? / 100.0,
        _ => frac[..3.min(frac.len())].parse::<f64>().ok()? / 1000.0,
    };
    let val = hv * 3600.0 + mv * 60.0 + sv + frac_secs;
    val.is_finite().then_some(val)
}

fn plain_has_text(raw: &str) -> bool {
    let stripped = re_tags().replace_all(raw, " ");
    let cleaned = stripped
        .replace("\\N", " ")
        .replace("\\n", " ")
        .replace("\\h", " ");
    !cleaned.trim().is_empty()
}

/// Evaluates subtitle structural integrity, parse retention, and temporal coverage across 10 equal bins.
/// Bin positions are relative to the first cue so a constant global offset never alters classification.
pub fn evaluate_subtitle_coverage(
    text: &str,
    duration_secs: Option<f64>,
    forced: bool,
    partial: bool,
) -> SubtitleCoverageReport {
    let duration = duration_secs.filter(|d| d.is_finite() && *d > 0.0);
    let mut report = SubtitleCoverageReport {
        accepted: false,
        reason: "invalid_format".to_string(),
        coverage_class: CoverageClass::Unknown,
        format: None,
        dialogue_cues: 0,
        declared_cues: None,
        parse_ratio: None,
        span_ratio: None,
        occupied_bins: Vec::new(),
    };

    if text.is_empty() || text.len() > MAX_TEXT_LENGTH || text.contains('\0') {
        return report;
    }

    let cleaned_text = strip_vtt_non_cue_blocks(text);
    let is_ass = cleaned_text.contains("[Events]") || re_ass_declared_line().is_match(&cleaned_text);
    let is_vtt = re_vtt_header().is_match(&cleaned_text);

    let mut intervals: Vec<(f64, f64)> = Vec::new();
    let mut parsed_rows = 0usize;
    let declared_cues: usize;

    if is_ass {
        report.format = Some("ass".to_string());
        declared_cues = re_ass_declared_line().find_iter(&cleaned_text).count();
        for line in cleaned_text.lines() {
            if let Some(caps) = re_ass_dialogue_line().captures(line) {
                parsed_rows += 1;
                if let (Some(st), Some(en)) = (
                    parse_ts(Some(&caps[1]), &caps[2], &caps[3], &caps[4]),
                    parse_ts(Some(&caps[5]), &caps[6], &caps[7], &caps[8]),
                ) {
                    if en > st && plain_has_text(&caps[9]) {
                        intervals.push((st, en));
                    }
                }
            }
        }
    } else {
        report.format = Some(if is_vtt { "vtt" } else { "srt" }.to_string());
        let lines: Vec<&str> = cleaned_text.lines().collect();
        let mut declared = 0usize;
        let mut i = 0usize;
        while i < lines.len() {
            let line = lines[i];
            if line.contains("-->") {
                declared += 1;
                if let Some(caps) = re_time_row().captures(line) {
                    parsed_rows += 1;
                    let st = parse_ts(
                        caps.name("h1").map(|m| m.as_str()),
                        &caps["m1"],
                        &caps["s1"],
                        &caps["f1"],
                    );
                    let en = parse_ts(
                        caps.name("h2").map(|m| m.as_str()),
                        &caps["m2"],
                        &caps["s2"],
                        &caps["f2"],
                    );
                    i += 1;
                    let mut body = String::new();
                    while i < lines.len() && !lines[i].trim().is_empty() {
                        if !body.is_empty() {
                            body.push(' ');
                        }
                        body.push_str(lines[i].trim());
                        i += 1;
                    }
                    if let (Some(s), Some(e)) = (st, en) {
                        if e > s && plain_has_text(&body) {
                            intervals.push((s, e));
                        }
                    }
                    continue;
                }
            }
            i += 1;
        }
        declared_cues = declared;
    }

    report.declared_cues = Some(declared_cues);
    if declared_cues > 0 {
        report.parse_ratio = Some((parsed_rows as f64 / declared_cues as f64).min(1.0));
    }
    report.dialogue_cues = intervals.len();

    if !intervals.is_empty() {
        let first = intervals
            .iter()
            .map(|(s, _)| *s)
            .fold(f64::INFINITY, f64::min);
        let last = intervals
            .iter()
            .map(|(_, e)| *e)
            .fold(f64::NEG_INFINITY, f64::max);
        let span = (last - first).max(0.0);
        if let Some(dur) = duration {
            let mut occupied = BTreeSet::new();
            for (s, e) in &intervals {
                let mid = (s + e) * 0.5;
                let bin = (((mid - first) / dur) * (BIN_COUNT as f64)).floor() as isize;
                let clamped = bin.clamp(0, (BIN_COUNT - 1) as isize) as usize;
                occupied.insert(clamped);
            }
            report.span_ratio = Some(span / dur);
            report.occupied_bins = occupied.into_iter().collect();
        }
    }

    if let Some(pr) = report.parse_ratio {
        if pr < MIN_PARSE_RATIO {
            report.reason = "parse_loss".to_string();
            return report;
        }
    }
    if intervals.is_empty() {
        report.reason = "no_dialogue".to_string();
        return report;
    }

    if forced || partial {
        report.accepted = true;
        report.reason = if forced {
            "forced_exception"
        } else {
            "partial_exception"
        }
        .to_string();
        report.coverage_class = CoverageClass::Partial;
        return report;
    }

    let Some(span_ratio) = report.span_ratio else {
        report.accepted = true;
        report.reason = "unknown_duration".to_string();
        report.coverage_class = CoverageClass::Unknown;
        return report;
    };

    if span_ratio < 0.25 && report.occupied_bins.len() < 3 {
        report.accepted = false;
        report.reason = "obvious_fragment".to_string();
        report.coverage_class = CoverageClass::Fragment;
    } else if span_ratio >= 0.5 && report.occupied_bins.len() >= 4 {
        report.accepted = true;
        report.reason = "full_coverage".to_string();
        report.coverage_class = CoverageClass::Full;
    } else {
        report.accepted = true;
        report.reason = "limited_coverage".to_string();
        report.coverage_class = CoverageClass::Limited;
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_obvious_fragment_even_with_many_cues() {
        let mut srt = String::new();
        for i in 1..=40 {
            let s = i * 5;
            srt.push_str(&format!(
                "{i}\n00:{:02}:{:02},000 --> 00:{:02}:{:02},000\nLine {i}\n\n",
                s / 60,
                s % 60,
                (s + 2) / 60,
                (s + 2) % 60
            ));
        }
        // Only covers 200s out of 3600s movie
        let rep = evaluate_subtitle_coverage(&srt, Some(3600.0), false, false);
        assert!(!rep.accepted);
        assert_eq!(rep.reason, "obvious_fragment");
        assert_eq!(rep.coverage_class, CoverageClass::Fragment);
    }

    #[test]
    fn supports_webvtt_short_timestamps_and_ignores_note_blocks() {
        let vtt = "WEBVTT\n\nNOTE\n00:00.000 --> 00:05.000\nFake comment cue\n\n01:00.000 --> 01:04.000\nFirst real cue\n\n10:00.000 --> 10:05.000\nMiddle cue\n\n25:00.000 --> 25:04.000\nLate cue\n\n42:00.000 --> 42:04.000\nEnding cue\n";
        let rep = evaluate_subtitle_coverage(vtt, Some(2700.0), false, false);
        assert!(rep.accepted);
        assert_eq!(rep.dialogue_cues, 4);
        assert_eq!(rep.coverage_class, CoverageClass::Full);
    }

    #[test]
    fn rejects_null_bytes_and_parse_loss() {
        let rep = evaluate_subtitle_coverage("hello\0world", Some(1800.0), false, false);
        assert!(!rep.accepted);
        assert_eq!(rep.reason, "invalid_format");

        let broken = "1\n00:00:01,000 --> 00:00:03,000\nGood\n\n2\nBAD --> BROKEN\nBad1\n\n3\nBAD --> BROKEN\nBad2\n";
        let rep2 = evaluate_subtitle_coverage(broken, Some(1800.0), false, false);
        assert!(!rep2.accepted);
        assert_eq!(rep2.reason, "parse_loss");
    }
}
