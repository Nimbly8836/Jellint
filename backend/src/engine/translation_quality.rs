//! LLM subtitle translation quality assurance, streaming typography,
//! echoed-English detection, offline `bazarr-cue-guard` ONNX sidecar client,
//! dedicated post-translation cultural-notes pass, OpenCC S->T conversion, and
//! redacted completion/failure notifications.
//!
//! Ported from `finalpi/bazarr` (`openai_translator.py`, `cue_guard.py`, `hi_filter.py`).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::domain::{NotificationSettings, SubtitleSettings};
use crate::engine::ass_cleaner::DialogueCue;
use crate::error::{AppError, AppResult};

pub const OMIT_HI_CUE: &str = "__OMIT_HI_CUE__";
pub const CULTURAL_NOTE_WINDOW_SIZE: usize = 80;
pub const CULTURAL_NOTE_MAX_PER_WINDOW: usize = 5;

const CULTURAL_NOTE_STOP_EN: &[&str] = &[
    "the", "and", "for", "with", "this", "that", "from", "your", "you", "are", "was", "not",
    "all", "but", "have", "has", "one", "out", "his", "her", "its", "they", "them", "who",
    "what", "when", "where", "why", "how", "can", "will", "just", "dont", "really", "give",
    "into", "about", "like", "very", "more", "some", "there", "here", "film", "festival",
    "movie", "park", "south", "little", "big",
];

// ---------------------------------------------------------------------------
// 1. Markup Stripping, Streaming Typography Normalization & 48-col Wrapping
// ---------------------------------------------------------------------------

fn re_think_block() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?is)<(?:thought|think|reasoning|analysis)\b[^>]*>.*?</(?:thought|think|reasoning|analysis)\s*>")
            .unwrap()
    })
}

fn re_cdata() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<!\[CDATA\[|\]\]>").unwrap())
}

fn re_closing_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"</[a-zA-Z][a-zA-Z0-9_:-]*\s*>").unwrap())
}

fn re_spurious_open_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)<(?:i|b|u|s|em|strong|code|pre|blockquote|p|div|span|font|small|big|sub|sup|mark|del|ins|a|h[1-6]|li|ul|ol|hr|thought|think|reasoning|analysis|output|response|answer|result|translation|subtitle|cue|line|text|ch_punc)(?:\s+[^<>]*)?/?>",
        )
        .unwrap()
    })
}

fn re_br_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\s*<br\s*/?>\s*").unwrap())
}

fn re_speaker_dash() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(^|\s)[—–-]\s*(\S)").unwrap())
}

fn re_ellipsis_dots() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\.{3,}").unwrap())
}

fn re_cjk_comma_period() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[，。]").unwrap())
}

fn re_space_before_cjk_punc() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+([？！!?：:；;、”’》）】])").unwrap())
}

fn re_space_after_cjk_open() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"([“‘《（【])\s+").unwrap())
}

fn re_note_prefix() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[〔【\[（(]?\s*注\s*[〕】\]）):：]?\s*").unwrap())
}

fn re_en_word() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[A-Za-z]+(?:'[A-Za-z]+)?").unwrap())
}

fn re_numbered_line() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:\[(\d+)\]|(\d+)[.)、])\s*(.+?)\s*$").unwrap())
}

fn re_bare_numbered_line() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(\d+)\s+(.+?)\s*$").unwrap())
}

/// Strip leaked `<think>` / `<thought>` / HTML / XML / CDATA tags while preserving `<br>`.
pub fn strip_spurious_markup(text: &str) -> String {
    let s = re_think_block().replace_all(text, "");
    let s = re_cdata().replace_all(&s, "");
    let s = re_closing_tag().replace_all(&s, "");
    let s = re_spurious_open_tag().replace_all(&s, "");
    s.into_owned()
}

pub fn plain_text(text: &str) -> String {
    text.replace("\\N", " ")
        .replace('\n', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn is_chinese_target(to_lang: &str) -> bool {
    let l = to_lang.trim().to_ascii_lowercase();
    l.starts_with("zh") || l == "zho" || l == "zht" || l == "chi" || l == "chs" || l == "cht"
}

pub fn is_english_source(from_lang: &str) -> bool {
    let l = from_lang.trim().to_ascii_lowercase();
    l.is_empty() || l == "en" || l == "eng" || l.starts_with("en-") || l == "english"
}

/// Replaces ASCII commas not surrounded by digits and ASCII periods not adjacent to alphanumerics.
fn replace_non_numeric_commas_and_periods(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (i, &ch) in chars.iter().enumerate() {
        let prev = i.checked_sub(1).and_then(|j| chars.get(j)).copied();
        let next = chars.get(i + 1).copied();
        if ch == ',' {
            let between_digits =
                prev.is_some_and(|c| c.is_ascii_digit()) && next.is_some_and(|c| c.is_ascii_digit());
            if between_digits {
                out.push(',');
            } else {
                out.push(' ');
            }
        } else if ch == '.' {
            let adjacent_alnum = prev.is_some_and(|c| c.is_ascii_alphanumeric())
                || next.is_some_and(|c| c.is_ascii_alphanumeric());
            if adjacent_alnum {
                out.push('.');
            } else {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Removes trailing `?`/`!`/`？`/`！` before `<br>`, speaker split ` -`, or end of string.
fn strip_utterance_end_exclam_question(s: &str) -> String {
    let parts: Vec<&str> = s.split("<br>").collect();
    let mut cleaned_parts = Vec::with_capacity(parts.len());
    for part in parts {
        // Also handle dual-speaker boundary ` -` inside a line
        let mut out = String::new();
        let segments: Vec<&str> = part.split(" -").collect();
        for (idx, seg) in segments.iter().enumerate() {
            if idx > 0 {
                out.push_str(" -");
            }
            let trimmed = seg.trim_end();
            let stripped = trimmed.trim_end_matches(['?', '!', '？', '！']);
            out.push_str(stripped);
        }
        cleaned_parts.push(out);
    }
    cleaned_parts.join("<br>")
}

/// Normalize speaker markers and apply streaming Chinese subtitle punctuation policy.
pub fn normalize_translation(text: &str, to_lang: &str) -> String {
    let mut s = strip_spurious_markup(text);
    s = re_br_tag().replace_all(&s, "<br>").into_owned();

    if is_chinese_target(to_lang) {
        s = re_ellipsis_dots().replace_all(&s, "…").into_owned();
        s = re_cjk_comma_period().replace_all(&s, " ").into_owned();
        s = replace_non_numeric_commas_and_periods(&s);
    }

    // Normalize em-dash / en-dash / spaced hyphen speaker prefixes (including after ?/!) to ASCII `-`
    let re_after_end_punc = OnceLock::new();
    let re_punc_dash = re_after_end_punc.get_or_init(|| Regex::new(r"([？！!?])[—–-]\s*(\S)").unwrap());
    s = re_punc_dash.replace_all(&s, "$1 -$2").into_owned();
    s = re_speaker_dash().replace_all(&s, "$1-$2").into_owned();

    if is_chinese_target(to_lang) {
        s = strip_utterance_end_exclam_question(&s);
    }

    // Collapse horizontal whitespace
    let mut collapsed = String::with_capacity(s.len());
    let mut prev_space = false;
    for ch in s.chars() {
        if ch == ' ' || ch == '\t' {
            if !prev_space {
                collapsed.push(' ');
                prev_space = true;
            }
        } else {
            collapsed.push(ch);
            prev_space = false;
        }
    }
    s = collapsed.trim().to_string();

    if is_chinese_target(to_lang) {
        s = re_space_before_cjk_punc()
            .replace_all(&s, "$1")
            .into_owned();
        s = re_space_after_cjk_open()
            .replace_all(&s, "$1")
            .into_owned();
    }
    s
}

pub fn speaker_marker_count(text: &str) -> usize {
    let p = plain_text(text);
    let chars: Vec<char> = p.chars().collect();
    let mut count = 0usize;
    for i in 0..chars.len() {
        if chars[i] == '-' {
            let at_start_or_space = i == 0 || chars[i - 1].is_whitespace();
            let followed_by_non_space = chars.get(i + 1).is_some_and(|c| !c.is_whitespace());
            if at_start_or_space && followed_by_non_space {
                count += 1;
            }
        }
    }
    count
}

pub fn is_dual_speaker(text: &str) -> bool {
    speaker_marker_count(text) >= 2
}

fn is_wide_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3040..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    )
}

pub fn display_width(text: &str) -> usize {
    text.chars().map(|c| if is_wide_char(c) { 2 } else { 1 }).sum()
}

fn is_narrow_word_char(ch: char) -> bool {
    ch.is_alphanumeric() && !is_wide_char(ch)
}

/// Wraps subtitle text cleanly at `width` display columns (wide CJK = 2),
/// honoring a single model `<br>` when balanced, avoiding mid-word breaks and
/// orphan punctuation. Outputs ASS `\N` line breaks.
pub fn wrap_translation(text: &str, width: usize) -> String {
    let width = width.max(16);
    let marked_parts: Vec<&str> = re_br_tag().split(text).collect();

    let mut joined = marked_parts.first().copied().unwrap_or("").to_string();
    for part in marked_parts.iter().skip(1) {
        let need_space = joined
            .chars()
            .last()
            .is_some_and(|c| is_narrow_word_char(c) || ",.;:!?".contains(c))
            && part
                .chars()
                .next()
                .is_some_and(|c| is_narrow_word_char(c) || "¿¡“‘\"".contains(c));
        if need_space {
            joined.push(' ');
        }
        joined.push_str(part);
    }

    let plain = plain_text(&joined);
    if display_width(&plain) <= width {
        return plain;
    }

    if marked_parts.len() == 2 {
        let m1 = plain_text(marked_parts[0]);
        let m2 = plain_text(marked_parts[1]);
        if !m1.is_empty()
            && !m2.is_empty()
            && display_width(&m1) <= width + 12
            && display_width(&m2) <= width + 12
        {
            return format!("{m1}\\N{m2}");
        }
    }

    const NO_START: &str = "，。！？；：、”’》）】,.;:!?";
    const NO_END: &str = "“‘《（【";

    let chars: Vec<char> = plain.chars().collect();
    let mut lines: Vec<String> = Vec::new();
    let mut start = 0usize;

    while start < chars.len() {
        let rem_width: usize = chars[start..]
            .iter()
            .map(|&c| if is_wide_char(c) { 2 } else { 1 })
            .sum();
        if rem_width <= width {
            let tail: String = chars[start..].iter().collect();
            let trimmed = tail.trim();
            if !trimmed.is_empty() {
                lines.push(trimmed.to_string());
            }
            break;
        }

        let mut limit = start;
        let mut acc = 0usize;
        while limit < chars.len() {
            let cw = if is_wide_char(chars[limit]) { 2 } else { 1 };
            if acc + cw > width && limit > start {
                break;
            }
            acc += cw;
            limit += 1;
        }
        if limit == start {
            limit = (start + 1).min(chars.len());
        }

        // Prefer breaking after whitespace or punctuation where next char isn't forbidden at line start
        let mut end = limit;
        let mut best_cand = None;
        for idx in (start + 1)..=limit {
            if idx < chars.len()
                && (chars[idx - 1].is_whitespace() || "，。！？；：、,.;:!?".contains(chars[idx - 1]))
                && !NO_START.contains(chars[idx])
            {
                best_cand = Some(idx);
            }
        }
        if let Some(c) = best_cand {
            end = c;
        }

        // Avoid splitting an English/Latin word in half
        if end < chars.len() && is_narrow_word_char(chars[end - 1]) && is_narrow_word_char(chars[end]) {
            let mut ws = end;
            while ws > start && is_narrow_word_char(chars[ws - 1]) {
                ws -= 1;
            }
            if ws > start {
                end = ws;
            } else {
                while end < chars.len() && is_narrow_word_char(chars[end]) {
                    end += 1;
                }
            }
        }

        while end > start + 1 && NO_END.contains(chars[end - 1]) {
            end -= 1;
        }

        let seg: String = chars[start..end].iter().collect();
        let trimmed = seg.trim();
        if !trimmed.is_empty() {
            lines.push(trimmed.to_string());
        }
        start = end;
        while start < chars.len() && chars[start].is_whitespace() {
            start += 1;
        }
    }

    lines.join("\\N")
}

// ---------------------------------------------------------------------------
// 2. Echoed English Detection (Untranslated Cue Guard)
// ---------------------------------------------------------------------------

fn contains_han(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c))
}

/// Returns true when a supposed Chinese translation actually echoed an English sentence unchanged,
/// while avoiding false positives on short repeated character names or chants (`>=4` words, `>=3` distinct).
pub fn is_echoed_english_cue(source_text: &str, target_text: &str) -> bool {
    if contains_han(target_text) {
        return false;
    }
    let src_norm = source_text.replace('’', "'").to_ascii_lowercase();
    let tgt_norm = target_text.replace('’', "'").to_ascii_lowercase();
    let src_words: Vec<&str> = re_en_word().find_iter(&src_norm).map(|m| m.as_str()).collect();
    let tgt_words: Vec<&str> = re_en_word().find_iter(&tgt_norm).map(|m| m.as_str()).collect();
    if src_words.len() < 4 || tgt_words.len() < 4 {
        return false;
    }
    let src_set: HashSet<&str> = src_words.into_iter().collect();
    if src_set.len() < 3 {
        return false;
    }
    let tgt_set: HashSet<&str> = tgt_words.into_iter().collect();
    let overlap = src_set.intersection(&tgt_set).count();
    (overlap as f64) / (src_set.len() as f64) >= 0.75
}

// ---------------------------------------------------------------------------
// 3. Numbered & JSON Batch Response Extraction with Duplicate/Context Tolerance
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct JsonBatchItem {
    index: usize,
    text: String,
}

/// Parses either `[index] translation` numbered lines (primary Bazarr protocol) or a JSON array
/// fallback into a map of `requested_index -> raw_translation`.
/// Tolerates:
/// - Known `context_ids` echoed by the model (silently discarded)
/// - Partial duplicate indices when `allow_partial` is true (drops duplicated IDs, retains unique valid ones)
/// - 0-based / 1-based / shifted relative numbering when the full batch count matches cleanly.
pub fn extract_numbered_or_json_batch(
    raw_content: &str,
    target_ids: &[usize],
    context_ids: &[usize],
    allow_partial: bool,
) -> Result<HashMap<usize, String>, String> {
    let mut content = raw_content.trim().to_string();
    // Strip outer <think> blocks before parsing protocol
    content = re_think_block().replace_all(&content, "").trim().to_string();
    if content.starts_with("```") {
        if let Some(nl) = content.find('\n') {
            content = content[nl + 1..].to_string();
        }
        if let Some(end) = content.rfind("```") {
            content.truncate(end);
        }
        content = content.trim().to_string();
    }

    let requested: HashSet<usize> = target_ids.iter().copied().collect();
    let allowed_extras: HashSet<usize> = context_ids
        .iter()
        .copied()
        .filter(|id| !requested.contains(id))
        .collect();

    // First attempt numbered-line parsing (preferred)
    let mut items: Vec<(usize, String)> = Vec::new();
    let mut seen: HashSet<usize> = HashSet::new();
    let mut duplicates: HashSet<usize> = HashSet::new();

    for line in content.lines() {
        if let Some(caps) = re_numbered_line().captures(line) {
            let idx_str = caps
                .get(1)
                .or_else(|| caps.get(2))
                .map(|m| m.as_str())
                .unwrap_or("");
            let Ok(idx) = idx_str.parse::<usize>() else {
                continue;
            };
            let text = caps.get(3).map(|m| m.as_str().trim()).unwrap_or("");
            if text.is_empty() {
                continue;
            }
            if !seen.insert(idx) {
                duplicates.insert(idx);
                continue;
            }
            items.push((idx, text.to_string()));
        }
    }

    // Fallback: bare `<number> <text>` matching requested IDs
    if items.is_empty() {
        for line in content.lines() {
            if let Some(caps) = re_bare_numbered_line().captures(line) {
                let Ok(idx) = caps[1].parse::<usize>() else {
                    continue;
                };
                let text = caps[2].trim();
                if !requested.contains(&idx) || text.is_empty() {
                    continue;
                }
                if !seen.insert(idx) {
                    duplicates.insert(idx);
                    continue;
                }
                items.push((idx, text.to_string()));
            }
        }
    }

    // Fallback: JSON array `[{"index": 1, "text": "..."}]`
    if items.is_empty() {
        if let (Some(start), Some(end)) = (content.find('['), content.rfind(']')) {
            if end > start {
                if let Ok(parsed) = serde_json::from_str::<Vec<JsonBatchItem>>(&content[start..=end])
                {
                    for it in parsed {
                        let text = it.text.trim();
                        if text.is_empty() {
                            continue;
                        }
                        if !seen.insert(it.index) {
                            duplicates.insert(it.index);
                            continue;
                        }
                        items.push((it.index, text.to_string()));
                    }
                }
            }
        }
    }

    // Special recovery for single-cue request where model split the single cue across lines
    if items.is_empty() && target_ids.len() == 1 {
        let only_id = target_ids[0];
        let cleaned = plain_text(&strip_spurious_markup(&content));
        if !cleaned.is_empty() {
            let mut single = HashMap::new();
            single.insert(only_id, cleaned);
            return Ok(single);
        }
    }

    if !duplicates.is_empty() {
        let extras_ok = seen
            .iter()
            .filter(|id| !requested.contains(id))
            .all(|id| allowed_extras.contains(id));
        let valid_unique: HashMap<usize, String> = items
            .into_iter()
            .filter(|(idx, _)| requested.contains(idx) && !duplicates.contains(idx))
            .collect();
        if allow_partial && !valid_unique.is_empty() && extras_ok {
            return Ok(valid_unique);
        }
        return Err(format!(
            "Model returned duplicate subtitle indices: {:?}",
            duplicates
        ));
    }

    let indices: Vec<usize> = items.iter().map(|(i, _)| *i).collect();
    if seen == requested && items.len() == target_ids.len() {
        return Ok(items.into_iter().collect());
    }

    // Model echoed context IDs despite instruction: retain exact requested IDs
    let extras: HashSet<usize> = seen.difference(&requested).copied().collect();
    if !extras.is_empty() && extras.is_subset(&allowed_extras) && seen.intersection(&requested).next().is_some() {
        let selected: HashMap<usize, String> = items
            .iter()
            .filter(|(idx, _)| requested.contains(idx))
            .map(|(idx, text)| (*idx, text.clone()))
            .collect();
        if allow_partial || selected.len() == target_ids.len() {
            return Ok(selected);
        }
    }

    // Relative numbering fallback when exact count matches
    if items.len() == target_ids.len() {
        let relative_zero: Vec<usize> = (0..target_ids.len()).collect();
        let relative_one: Vec<usize> = (1..=target_ids.len()).collect();
        let shifted_plus_one: Vec<usize> = target_ids.iter().map(|i| i + 1).collect();
        if indices == relative_zero || indices == relative_one || indices == shifted_plus_one {
            return Ok(target_ids
                .iter()
                .copied()
                .zip(items.into_iter().map(|(_, t)| t))
                .collect());
        }
    }

    if allow_partial && seen.is_subset(&requested) && !items.is_empty() {
        return Ok(items.into_iter().collect());
    }

    let mut missing: Vec<usize> = requested.difference(&seen).copied().collect();
    missing.sort_unstable();
    let mut unexpected: Vec<usize> = seen.difference(&requested).copied().collect();
    unexpected.sort_unstable();
    Err(format!(
        "Model did not return every requested subtitle index (missing={missing:?}, unexpected={unexpected:?})"
    ))
}

// ---------------------------------------------------------------------------
// 4. Prompt Builder (12 Rules + Optional Rule 13 HI Omission + Context Window)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct TranslationMediaContext {
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub source_lang: String,
    pub target_lang: String,
}

impl TranslationMediaContext {
    pub fn description_block(&self) -> String {
        let mut parts = Vec::new();
        if let Some(y) = self.year {
            parts.push(format!("Title: {} ({y})", self.title));
        } else {
            parts.push(format!("Title: {}", self.title));
        }
        if let Some(ov) = self.overview.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let short: String = ov.chars().take(420).collect();
            parts.push(format!("Overview: {short}"));
        }
        parts.join("\n")
    }
}

fn human_lang_name(code: &str) -> &'static str {
    match code.trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-hans" | "zh-cn" | "chs" | "zho" | "chi" => "Simplified Chinese",
        "zh-hant" | "zh-tw" | "zh-hk" | "cht" | "zht" => "Traditional Chinese",
        "en" | "eng" | "en-us" | "en-gb" => "English",
        "ja" | "jpn" => "Japanese",
        "ko" | "kor" => "Korean",
        "fr" | "fra" | "fre" => "French",
        "de" | "deu" | "ger" => "German",
        "es" | "spa" => "Spanish",
        "ru" | "rus" => "Russian",
        _ => "Simplified Chinese",
    }
}

pub fn build_translation_prompt(
    ctx: &TranslationMediaContext,
    targets: &[DialogueCue],
    surrounding_context: &[DialogueCue],
    remove_hi: bool,
) -> String {
    let source_language = human_lang_name(&ctx.source_lang);
    let target_language = human_lang_name(&ctx.target_lang);

    let name_instruction = if is_english_source(&ctx.source_lang) {
        "3. Translate well-known historical figures, real-world public figures \
         (such as politicians, celebrities, scientists, artists, and athletes), \
         and characters from history, mythology, religion, or classical literature/epics \
         (including major and supporting figures like Zeus, Athena, Odysseus, Agamemnon, \
         Telemachus, or Achilles) into their standard established target-language names, \
         even when they appear as characters in this show or movie. \
         Also translate all place names, cities, kingdoms, and landmarks into the target language. \
         Keep only ordinary fictional or original character names specific to a modern or original \
         show/movie in their recognizable original Latin spelling; do not translate or transliterate them. \
         Keep each character name consistent throughout without mixing translated and original forms. \
         Translate descriptive role labels and occupations into the target language. \
         Translate all surrounding dialogue; preserving a character name does not mean \
         copying the whole sentence unchanged."
    } else {
        "3. Keep character names and speaker labels consistent without mixing forms; \
         translate well-known historical figures, real-world public figures, and characters from \
         history, mythology, religion, or classical literature/epics into their standard established \
         target-language names, and translate place names into the target language. \
         Keep ordinary original in-story character names in their established \
         target-language form or recognizable source spelling."
    };

    let punctuation_instruction = if is_chinese_target(&ctx.target_lang) {
        "10. For Chinese subtitles, replace commas and periods with one space \
         (but preserve decimal points and abbreviations); omit question marks and \
         exclamation marks at the end of each utterance. Keep meaningful internal \
         punctuation, quotes and ellipses. Prefer display lines of at most 48 columns \
         (wide characters count as two). Use one literal <br> only at a natural \
         clause or word boundary when a break is necessary."
    } else {
        "10. Keep punctuation appropriate for the target language. Prefer display \
         lines of at most 48 columns (wide characters count as two). Use one literal \
         <br> only at a natural clause or word boundary when a break is necessary."
    };

    let hi_instruction = if remove_hi {
        format!(
            "13. Remove hearing-impaired descriptions (sound effects, music-playing labels, \
             laughter, speaker or action labels), including when mixed with speech or lyrics. \
             Keep and translate sung lyrics as content, even when they have music-note markers; \
             preserve all spoken dialogue and sung words. If a requested cue contains neither \
             speech nor lyrics, return exactly {OMIT_HI_CUE} after its [number]; never omit or renumber an index.\n"
        )
    } else {
        String::new()
    };

    let surrounding_lines = if surrounding_context.is_empty() {
        "(none)".to_string()
    } else {
        surrounding_context
            .iter()
            .map(|c| match c.translated_text.as_deref() {
                Some(tr) if !tr.trim().is_empty() && tr != OMIT_HI_CUE => {
                    format!("Source: {} => {}", plain_text(&c.original_text), plain_text(tr))
                }
                _ => format!("Source: {}", plain_text(&c.original_text)),
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let target_ids_csv = targets
        .iter()
        .map(|c| c.index.to_string())
        .collect::<Vec<_>>()
        .join(", ");

    let target_lines = targets
        .iter()
        .map(|c| format!("[{}] {}", c.index, plain_text(&c.original_text)))
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        "Translate the following audiovisual subtitles from {source_language} into natural {target_language}.\n\n\
         Translate each numbered cue independently. Use adjacent cues only to understand \
         pronouns, fragments, tone, jokes and terminology.\n\n\
         Requirements:\n\
         1. Write concise, idiomatic dialogue suitable for streaming subtitles.\n\
         2. Preserve meaning, emotional intensity, speaker changes and technical terms.\n\
         {name_instruction}\n\
         4. Correct malformed wording only when adjacent dialogue strongly supports it; otherwise preserve ambiguity.\n\
         5. Never add unstated specifications, directions, relationships, actions or plot facts.\n\
         6. Keep each phrase under its own number, even if it is only half a sentence. \
         Never split one cue across numbers or move its meaning to a neighboring cue.\n\
         7. Preserve interruptions, hesitation and unfinished sentences.\n\
         8. Keep both speakers when two share a cue; prefix each utterance with an ASCII hyphen.\n\
         9. Preserve wordplay, catchphrases and cultural references in the target language.\n\
         {punctuation_instruction}\n\
         11. Return every requested [number] exactly once on one physical line; \
         <br> is the only allowed line-break marker.\n\
         12. Output plain numbered translations only, without Markdown, HTML/XML tags \
         (other than <br>), explanations or source text.\n\
         {hi_instruction}\n\
         Media context:\n{}\n\n\
         Surrounding context (understand only; never output these cues):\n{surrounding_lines}\n\n\
         Return ONLY these requested indices: {target_ids_csv}\n\
         Subtitles to translate:\n{target_lines}",
        ctx.description_block()
    )
}

// ---------------------------------------------------------------------------
// 5. Offline Semantic Cue-Guard Client (`bazarr-cue-guard` ONNX sidecar)
// ---------------------------------------------------------------------------

fn cue_guard_dialogue(text: &str) -> String {
    let re_strip = OnceLock::new();
    let re = re_strip.get_or_init(|| {
        Regex::new(r"(?i)\{\\[^{}]*\}|</?(?:i|b|u|s|font)(?:\s+[^<>]*)?>").unwrap()
    });
    let no_markup = re.replace_all(text, "");
    let replaced = re_br_tag()
        .replace_all(&no_markup, " ")
        .replace("\\N", " ")
        .replace("\\n", " ")
        .replace("\\h", " ");
    let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(800).collect()
}

/// Calls optional local `bazarr-cue-guard` sidecar (`POST /check`) to detect semantically displaced
/// EN->ZH cues without extra LLM tokens. Always degrades gracefully to empty set on error.
pub async fn check_cue_guard_displaced(
    cue_guard_url: &str,
    source_lang: &str,
    target_lang: &str,
    targets: &[DialogueCue],
    context: &[DialogueCue],
    translations: &HashMap<usize, String>,
) -> HashSet<usize> {
    let url = cue_guard_url.trim().trim_end_matches('/');
    if url.is_empty() || !is_english_source(source_lang) || !is_chinese_target(target_lang) {
        return HashSet::new();
    }

    let mut translated: HashMap<usize, String> = HashMap::new();
    for (&idx, text) in translations {
        if text == OMIT_HI_CUE {
            continue;
        }
        let d = cue_guard_dialogue(text);
        if !d.is_empty() {
            translated.insert(idx, d);
        }
    }
    if translated.is_empty() {
        return HashSet::new();
    }

    let mut nearby: HashSet<usize> = HashSet::new();
    for &idx in translated.keys() {
        for delta in -4isize..=4isize {
            if let Ok(n) = usize::try_from((idx as isize) + delta) {
                nearby.insert(n);
            }
        }
    }

    let mut originals: HashMap<usize, String> = HashMap::new();
    for cue in context.iter().chain(targets.iter()) {
        if nearby.contains(&cue.index) {
            let d = cue_guard_dialogue(&cue.original_text);
            if !d.is_empty() {
                originals.insert(cue.index, d);
            }
        }
    }
    translated.retain(|idx, _| originals.contains_key(idx));
    if originals.len() < 2 || translated.is_empty() {
        return HashSet::new();
    }

    let sources_vec: Vec<(usize, String)> = originals.into_iter().collect();
    let trans_vec: Vec<(usize, String)> = translated.iter().map(|(&k, v)| (k, v.clone())).collect();

    let client = match Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(8))
        .build()
    {
        Ok(c) => c,
        Err(_) => return HashSet::new(),
    };

    let resp = match client
        .post(format!("{url}/check"))
        .json(&json!({
            "sources": sources_vec,
            "translations": trans_vec,
        }))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            tracing::warn!(status = %r.status(), "cue-guard returned non-200 status; degrading gracefully");
            return HashSet::new();
        }
        Err(e) => {
            tracing::warn!(error = %e, "cue-guard sidecar unavailable; degrading gracefully");
            return HashSet::new();
        }
    };

    let Ok(val) = resp.json::<Value>().await else {
        return HashSet::new();
    };
    let Some(arr) = val.get("suspects").and_then(Value::as_array) else {
        return HashSet::new();
    };
    let mut suspects = HashSet::new();
    for item in arr {
        if let Some(id) = item.as_u64().and_then(|v| usize::try_from(v).ok()) {
            if translated.contains_key(&id) {
                suspects.insert(id);
            }
        }
    }
    suspects
}

// ---------------------------------------------------------------------------
// 6. Dedicated Post-Translation Cultural & Wordplay Notes Pass (80-cue window)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawCulturalNoteItem {
    pub index: usize,
    #[serde(default)]
    pub term: String,
    #[serde(default)]
    pub note: String,
}

pub fn note_english_stems(text: &str) -> HashSet<String> {
    let lower = text.to_ascii_lowercase();
    let mut stems = HashSet::new();
    for m in re_en_word().find_iter(&lower) {
        let mut w = m.as_str().trim_matches('\'').to_string();
        if w.ends_with("'s") {
            w.truncate(w.len() - 2);
        }
        if w.len() > 4 && w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") {
            w.pop();
        }
        if w.len() >= 3 && !CULTURAL_NOTE_STOP_EN.contains(&w.as_str()) {
            stems.insert(w);
        }
    }
    stems
}

pub fn clean_cultural_note(raw: &str) -> Option<String> {
    let stripped = plain_text(&strip_spurious_markup(raw));
    let no_prefix = re_note_prefix().replace(&stripped, "");
    let trimmed = no_prefix.trim().trim_end_matches(['。', '.']).trim();
    if trimmed.is_empty() || trimmed.chars().count() > 120 {
        return None;
    }
    Some(format!("〔注〕{trimmed}"))
}

pub fn parse_cultural_notes_json(raw: &str) -> Vec<RawCulturalNoteItem> {
    let mut text = re_think_block().replace_all(raw.trim(), "").trim().to_string();
    if text.starts_with("```") {
        if let Some(nl) = text.find('\n') {
            text = text[nl + 1..].to_string();
        }
        if let Some(end) = text.rfind("```") {
            text.truncate(end);
        }
        text = text.trim().to_string();
    }
    let Some(start) = text.find('[') else {
        return Vec::new();
    };
    let Some(end) = text.rfind(']') else {
        return Vec::new();
    };
    if end <= start {
        return Vec::new();
    }
    serde_json::from_str::<Vec<RawCulturalNoteItem>>(&text[start..=end]).unwrap_or_default()
}

pub fn build_cultural_notes_prompts(
    window_cues: &[DialogueCue],
    ctx: &TranslationMediaContext,
    already_terms: &[String],
) -> (String, String) {
    let variant = if ctx.target_lang.to_ascii_lowercase().contains("hant")
        || ctx.target_lang.to_ascii_lowercase().contains("tw")
    {
        "繁體中文"
    } else {
        "简体中文"
    };

    let system_prompt = format!(
        "你是一位资深影视字幕组校对兼注释编辑。你拿到一段已经翻译好的双语字幕，任务是\
         只挑出真正值得在屏幕顶部加小字注释的语言梗与文化典故，帮助观众秒懂原意。\n\n\
         【注释优先级（包含对白与 ♪ 歌词）】\n\
         1. 最高优先 — 语言双关与俚语梗：\n\
            - 双关语 / 成人一语双关（看似正经的食物/物件名实则暗指身体部位或荤段子，直接点明兼指 A 与 B）\n\
            - 谐音梗 / 押韵听岔梗 / 委婉粗口谐音（用无害词谐音脏话，或对话中因读音相近导致的听错梗）\n\
            - 直译会丢失原意的地道俚语、习语、缩写梗\n\
         2. 次优先 — 剧情关键的文化恶搞与典故：\n\
            - 明显致敬/恶搞的经典影视台词、现实品牌/机构/事件/地名讽刺（仅当理解该背景能直接看懂笑点时才注）\n\n\
         【绝对不要加注释的情况】\n\
         - 普通日常对话、直白粗口、角色普通口头禅/打招呼、单靠中文字幕就能看懂的笑话\n\
         - 单纯提到名人/演员名字时，不要写“著名演员，代表作《XXX》”这类百科简介（除非台词在调侃特定梗）\n\
         - 过于大众常识的词（如好莱坞、圣诞节、ICU）\n\
         - 同一个梗/同一个词根在本段或前文已注过：连续多句使用同一谐音词根时，只在首次出现那句写一条总注，后续变体与后文呼应绝不重复注\n\n\
         【防幻觉与质量铁律】\n\
         - 严禁脑补与年代穿越：只解释客观确凿的词义或典故；禁止引用晚于本片首播/上映年份的电影、剧集或流行梗；不确定宁可不注。\n\
         - 直白精炼：每条注释 12~30 个汉字，使用{variant}，一针见血点破双关两层意思或典故出处，不要带“注：”前缀。\n\
         - 克制密度：每 80 句通常只需 0~3 条高价值注释；没有硬梗直接返回空数组 []。\n\
         - 严格 JSON 输出：只输出 JSON 数组，每项含 index（整数）、term（取自原文的核心词组）、note（简明中文注释）。"
    );

    let lines = window_cues
        .iter()
        .map(|c| {
            let zh = c.translated_text.as_deref().unwrap_or("");
            format!(
                "[{}] SRC: {} | ZH: {}",
                c.index,
                plain_text(&c.original_text),
                plain_text(zh)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let already_str = if already_terms.is_empty() {
        "(无)".to_string()
    } else {
        let start = already_terms.len().saturating_sub(30);
        already_terms[start..].join(", ")
    };

    let user_prompt = format!(
        "影视信息：\n{}\n前文已注释过的词条（本段如再出现请勿重复注释）：{already_str}\n\n\
         请审阅以下 {} 条双语字幕，输出顶部注释 JSON 数组：\n\n{lines}",
        ctx.description_block(),
        window_cues.len()
    );

    (system_prompt, user_prompt)
}

/// Validates model-proposed cultural notes against source stems (±1 neighbor cue) and deduplicates
/// across the whole episode, returning `(cue_index, cleaned_note_with_prefix)`.
pub fn filter_cultural_notes(
    raw_items: &[RawCulturalNoteItem],
    window_cues: &[DialogueCue],
    seen_stems: &mut HashSet<String>,
    already_terms: &mut Vec<String>,
) -> Vec<(usize, String)> {
    let by_index: HashMap<usize, usize> = window_cues
        .iter()
        .enumerate()
        .map(|(pos, c)| (c.index, pos))
        .collect();
    let mut kept: Vec<(usize, String)> = Vec::new();
    let mut used_indices: HashSet<usize> = HashSet::new();

    for item in raw_items {
        let Some(&pos) = by_index.get(&item.index) else {
            continue;
        };
        if used_indices.contains(&item.index) {
            continue;
        }
        let Some(cleaned_note) = clean_cultural_note(&item.note) else {
            continue;
        };
        let term = plain_text(&item.term);
        let term_stems = note_english_stems(&term);
        if !term_stems.is_empty() {
            let lo = pos.saturating_sub(1);
            let hi = (pos + 2).min(window_cues.len());
            let ctx_text = window_cues[lo..hi]
                .iter()
                .map(|c| c.original_text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let ctx_stems = note_english_stems(&ctx_text);
            if term_stems.is_disjoint(&ctx_stems) {
                continue;
            }
            if term_stems
                .iter()
                .any(|stem| stem.len() >= 4 && seen_stems.contains(stem))
            {
                continue;
            }
            for s in term_stems {
                seen_stems.insert(s);
            }
        } else if !term.is_empty() {
            let key = term.to_ascii_lowercase();
            if seen_stems.contains(&key) {
                continue;
            }
            seen_stems.insert(key);
        }

        if !term.is_empty() {
            already_terms.push(term);
        }
        used_indices.insert(item.index);
        kept.push((item.index, cleaned_note));
        if kept.len() >= CULTURAL_NOTE_MAX_PER_WINDOW {
            break;
        }
    }
    kept
}

// ---------------------------------------------------------------------------
// 7. Atomic File Write, Local OpenCC S->T Conversion & Redacted Notifications
// ---------------------------------------------------------------------------

/// Writes `bytes` atomically via sibling `.tmp` + rename so partial subtitles are never exposed to Jellyfin.
pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.tmp.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("sub"),
        uuid::Uuid::new_v4().simple()
    );
    let tmp_path = path.with_file_name(tmp_name);
    if let Err(e) = std::fs::write(&tmp_path, bytes) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e.into());
    }
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e.into());
    }
    Ok(())
}

/// Converts Simplified Chinese subtitle text to Taiwan Traditional Chinese locally via `opencc -c s2twp.json`,
/// avoiding a second LLM translation pass.
pub fn convert_simp_to_trad_text(text: &str) -> AppResult<String> {
    use std::io::Write;
    use std::process::Stdio;

    let mut child = Command::new("opencc")
        .args(["-c", "s2twp.json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::Upstream(format!("opencc (s2twp) 不可用：{e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err(AppError::Upstream(format!(
            "opencc 简转繁失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn redact_secrets(text: &str) -> String {
    let re_key = OnceLock::new();
    let re = re_key.get_or_init(|| {
        Regex::new(r"(?i)(?:sk-[A-Za-z0-9_-]{8,}|Bearer\s+[A-Za-z0-9._-]{8,}|api[_-]?key=[A-Za-z0-9._-]+)")
            .unwrap()
    });
    re.replace_all(text, "[REDACTED]").into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelegramEventKind {
    SubtitleDownload,
    LlmTranslate,
    SubhdVerify,
}

static CACHED_NOTIFICATIONS: OnceLock<std::sync::Mutex<NotificationSettings>> = OnceLock::new();

pub fn sync_notification_settings(settings: &NotificationSettings) {
    let lock =
        CACHED_NOTIFICATIONS.get_or_init(|| std::sync::Mutex::new(NotificationSettings::default()));
    if let Ok(mut guard) = lock.lock() {
        *guard = settings.clone();
    }
}

pub fn cached_notification_settings() -> NotificationSettings {
    CACHED_NOTIFICATIONS
        .get_or_init(|| std::sync::Mutex::new(NotificationSettings::default()))
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub fn redact_telegram_token(input: &str, token: &str) -> String {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return redact_secrets(input);
    }
    redact_secrets(&input.replace(trimmed, "[REDACTED_BOT_TOKEN]"))
}

/// Sends a message via native Telegram Bot API (`sendMessage`), supporting custom Bot API reverse
/// proxies (`telegram_api_base`) and dedicated HTTP/SOCKS proxies (`telegram_proxy_url`).
pub async fn send_telegram_message(
    cfg: &NotificationSettings,
    text: &str,
) -> crate::error::AppResult<String> {
    let token = cfg.telegram_bot_token.trim();
    let chat_id = cfg.telegram_chat_id.trim();
    if token.is_empty() || chat_id.is_empty() {
        return Err(crate::error::AppError::BadRequest(
            "请先填写 Telegram Bot Token 和 Chat ID".into(),
        ));
    }

    let api_base = if cfg.telegram_api_base.trim().is_empty() {
        "https://api.telegram.org".to_string()
    } else {
        cfg.telegram_api_base.trim().trim_end_matches('/').to_string()
    };
    let url = format!("{api_base}/bot{token}/sendMessage");

    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15));
    let proxy_url = cfg.telegram_proxy_url.trim();
    if !proxy_url.is_empty() {
        let proxy = reqwest::Proxy::all(proxy_url).map_err(|e| {
            crate::error::AppError::BadRequest(format!("Telegram 代理地址无效：{e}"))
        })?;
        builder = builder.proxy(proxy);
    }
    let client = builder.build()?;

    let safe_text: String = redact_telegram_token(text, token)
        .chars()
        .take(3800)
        .collect();
    let resp = client
        .post(&url)
        .json(&json!({
            "chat_id": chat_id,
            "text": safe_text,
            "disable_web_page_preview": true,
        }))
        .send()
        .await
        .map_err(|e| {
            crate::error::AppError::Upstream(format!(
                "Telegram 请求失败：{}",
                redact_telegram_token(&e.to_string(), token)
            ))
        })?;

    let status = resp.status();
    let body_text = resp.text().await.unwrap_or_default();
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&body_text) {
        if val.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            let msg_id = val
                .pointer("/result/message_id")
                .and_then(|v| v.as_i64())
                .map(|id| format!("（message_id={id}）"))
                .unwrap_or_default();
            return Ok(format!("Telegram 消息发送成功{msg_id}"));
        }
        let desc = val
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown error");
        return Err(crate::error::AppError::Upstream(format!(
            "Telegram 返回错误（HTTP {}）：{}",
            status.as_u16(),
            redact_telegram_token(desc, token)
        )));
    }

    if !status.is_success() {
        return Err(crate::error::AppError::Upstream(format!(
            "Telegram 接口异常：HTTP {}",
            status.as_u16()
        )));
    }
    Ok("Telegram 消息发送成功".to_string())
}

pub async fn notify_telegram_event(
    cfg: &NotificationSettings,
    kind: TelegramEventKind,
    title: &str,
    detail: &str,
) {
    if !cfg.telegram_enabled
        || cfg.telegram_bot_token.trim().is_empty()
        || cfg.telegram_chat_id.trim().is_empty()
    {
        return;
    }
    let allowed = match kind {
        TelegramEventKind::SubtitleDownload => cfg.notify_on_subtitle_download,
        TelegramEventKind::LlmTranslate => cfg.notify_on_llm_translate,
        TelegramEventKind::SubhdVerify => cfg.notify_on_subhd_verify,
    };
    if !allowed {
        return;
    }
    let prefix = match kind {
        TelegramEventKind::SubtitleDownload => "📥 Jellint 字幕已下载",
        TelegramEventKind::LlmTranslate => "✨ Jellint LLM 字幕翻译",
        TelegramEventKind::SubhdVerify => "🔐 Jellint SubHD 微信验证提醒",
    };
    let text = format!("{prefix}\n影片：{title}\n{detail}");
    if let Err(err) = send_telegram_message(cfg, &text).await {
        tracing::warn!(error = %err, "Telegram notification delivery failed");
    }
}

pub async fn notify_cached_telegram_event(kind: TelegramEventKind, title: &str, detail: &str) {
    let cfg = cached_notification_settings();
    notify_telegram_event(&cfg, kind, title, detail).await;
}

/// Sends a best-effort completion/failure notification to native Telegram Bot (if enabled)
/// and an optional Webhook / Apprise URL. Never fails the parent translation job and redacts credentials.
pub async fn send_llm_translation_notification(
    http: &Client,
    settings: &SubtitleSettings,
    title: &str,
    succeeded: bool,
    detail: &str,
) {
    let status = if succeeded { "完成" } else { "失败" };
    let safe_detail: String = redact_secrets(detail).chars().take(280).collect();

    notify_cached_telegram_event(
        TelegramEventKind::LlmTranslate,
        title,
        &format!("状态：{status}\n{safe_detail}"),
    )
    .await;

    let url = settings.llm_notify_webhook_url.trim();
    if url.is_empty() {
        return;
    }
    let message = format!("Jellint LLM 字幕翻译{status}：《{title}》\n{safe_detail}");

    let payload = json!({
        "title": format!("Jellint 字幕翻译{status}"),
        "body": message,
        "text": message,
        "content": message,
        "media": title,
        "succeeded": succeeded,
    });

    if let Err(e) = http
        .post(url)
        .timeout(Duration::from_secs(10))
        .json(&payload)
        .send()
        .await
    {
        tracing::warn!(error = %e, "LLM translation webhook notification failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_think_html_and_cdata_preserving_br() {
        let raw = "<think>let me reason</think><![CDATA[<i>你好</i><br/><b>世界</b>]]><ch_punc>!";
        assert_eq!(strip_spurious_markup(raw), "你好<br/>世界!");
    }

    #[test]
    fn normalizes_chinese_streaming_punctuation_and_decimals() {
        let s = normalize_translation("价格是 3.14 元，共 1,000 份。—真的吗？—太棒了！", "zh-Hans");
        assert_eq!(s, "价格是 3.14 元 共 1,000 份 -真的吗 -太棒了");
    }

    #[test]
    fn wraps_long_chinese_line_at_48_columns_without_orphan_punct() {
        let long = "这是一段非常非常长的测试中文字幕台词用于验证在四十八个显示列宽度下能够自然换行不会产生行首孤立标点";
        let wrapped = wrap_translation(long, 48);
        assert!(wrapped.contains("\\N"));
        for part in wrapped.split("\\N") {
            assert!(display_width(part) <= 48);
        }
    }

    #[test]
    fn detects_echoed_english_without_flagging_repeated_names() {
        assert!(is_echoed_english_cue(
            "We need to get out of this building right now",
            "We need to get out of this building right now"
        ));
        // Repeated name chant (< 3 distinct words) must NOT trigger false echo
        assert!(!is_echoed_english_cue("Kenny! Kenny! Kenny! Kenny!", "Kenny Kenny Kenny Kenny"));
        // Translated Chinese sentence must NOT trigger echo
        assert!(!is_echoed_english_cue(
            "We need to get out of this building right now",
            "我们得立刻离开这栋楼"
        ));
    }

    #[test]
    fn extracts_numbered_batch_with_context_echo_and_partial_duplicates() {
        let raw = "[9] 前文误输出\n[10] 第一句\n[11] 第二句\n[11] 第二句重复\n[12] 第三句";
        let res = extract_numbered_or_json_batch(raw, &[10, 11, 12], &[9, 13], true).unwrap();
        assert_eq!(res.get(&10).map(String::as_str), Some("第一句"));
        assert!(!res.contains_key(&11)); // duplicate dropped for clean retry
        assert_eq!(res.get(&12).map(String::as_str), Some("第三句"));
        assert!(!res.contains_key(&9)); // context stripped
    }

    #[test]
    fn filters_cultural_notes_against_source_stems_and_deduplicates() {
        let cues = vec![
            DialogueCue {
                index: 1,
                start: "0:00:01.00".into(),
                end: "0:00:03.00".into(),
                style: "Default".into(),
                original_text: "That's a classic Catch-22 situation.".into(),
                translated_text: Some("这真是典型的第22条军规困境".into()),
                cultural_note: None,
            },
            DialogueCue {
                index: 2,
                start: "0:00:04.00".into(),
                end: "0:00:06.00".into(),
                style: "Default".into(),
                original_text: "Another Catch-22 for us.".into(),
                translated_text: Some("又是自相矛盾的死循环".into()),
                cultural_note: None,
            },
        ];
        let raw = vec![
            RawCulturalNoteItem {
                index: 1,
                term: "Catch-22".into(),
                note: "注：源自同名小说，指互相矛盾的死循环。".into(),
            },
            RawCulturalNoteItem {
                index: 2,
                term: "Catch-22".into(),
                note: "重复注释应被去重".into(),
            },
            RawCulturalNoteItem {
                index: 2,
                term: "Starbucks".into(), // Hallucinated term not in source
                note: "幻觉注释应被拦截".into(),
            },
        ];
        let mut seen = HashSet::new();
        let mut terms = Vec::new();
        let kept = filter_cultural_notes(&raw, &cues, &mut seen, &mut terms);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].0, 1);
        assert_eq!(kept[0].1, "〔注〕源自同名小说，指互相矛盾的死循环");
    }

    #[test]
    fn prompt_preserves_in_story_names_but_translates_public_figures() {
        let ctx_en = TranslationMediaContext {
            title: "South Park".into(),
            year: Some(1997),
            overview: None,
            source_lang: "en".into(),
            target_lang: "zh-Hans".into(),
        };
        let target = vec![DialogueCue {
            index: 1,
            start: "0:00:01.00".into(),
            end: "0:00:03.00".into(),
            style: "Default".into(),
            original_text: "Stan says Einstein was right.".into(),
            translated_text: None,
            cultural_note: None,
        }];
        let prompt_en = build_translation_prompt(&ctx_en, &[], &target, false);
        assert!(prompt_en.contains("fictional or original character names"));
        assert!(prompt_en.contains("do not translate or transliterate them"));
        assert!(prompt_en.contains("historical figures, real-world public figures"));
        assert!(prompt_en.contains("mythology, religion, or classical literature/epics"));
        assert!(prompt_en.contains("place names"));

        let ctx_ja = TranslationMediaContext {
            source_lang: "ja".into(),
            ..ctx_en
        };
        let prompt_ja = build_translation_prompt(&ctx_ja, &[], &target, false);
        assert!(prompt_ja.contains("historical figures, real-world public figures"));
        assert!(prompt_ja.contains("mythology, religion, or classical literature/epics"));
    }
}
