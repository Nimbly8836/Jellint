use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::domain::AssAppearanceConfig;
use crate::engine::translation_quality::{wrap_translation, OMIT_HI_CUE};

fn re_override_tags() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{[^}]*\}").unwrap())
}

fn re_vector_drawing() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\\p[1-9]\d*").unwrap())
}

fn re_vector_drawing_text() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*m\s+-?\d+(?:\.\d+)?\s+-?\d+(?:\.\d+)?(?:\s+[lbspc]\s+-?\d+(?:\.\d+)?)+")
            .unwrap()
    })
}

fn re_positioned_sign() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\\(?:pos|move|org|clip|iclip)\s*\(").unwrap())
}

fn re_non_dialogue_style() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[\s._-])(?:op|ed|opening|ending|romaji|roma|karaoke|kara|kfx|song|songs|lyrics?|signs?|titles?|credits?|staff|screen|caption|typeset\w*|notes?|eyecatch|logo|banner|board|edro|eden|opro)(?:[\s._-]|$)|(?:^|[\s._-])(?:op|ed)[-_ ]?(?:rom|en|jp|kanji)(?:[\s._-]|$)",
        )
        .unwrap()
    })
}

fn re_pure_hi_bracket() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*-?\s*(?:\[[^\[\]\n]{2,}\]|\([^()\n]{2,}\))\s*$").unwrap())
}

fn re_pure_hi_music() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*-?\s*[♪♫]+\s*$").unwrap())
}

fn re_inline_hi_brackets() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s*(?:\[[^\[\]\n]{2,40}\]|\([^()\n]{2,40}\))\s*").unwrap())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DialogueCue {
    pub index: usize,
    pub start: String,
    pub end: String,
    pub style: String,
    pub original_text: String,
    pub translated_text: Option<String>,
    pub cultural_note: Option<String>,
}

fn is_non_dialogue_style(style: &str) -> bool {
    re_non_dialogue_style().is_match(style.trim())
}

pub fn parse_ass_ts_ms(ts: &str) -> Option<i64> {
    let parts: Vec<&str> = ts.trim().split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: i64 = parts[0].trim().parse().ok()?;
    let m: i64 = parts[1].trim().parse().ok()?;
    let (s_str, frac_str) = parts[2].trim().split_once('.').unwrap_or((parts[2].trim(), "0"));
    let s: i64 = s_str.parse().ok()?;
    let frac_ms = match frac_str.len() {
        0 => 0,
        1 => frac_str.parse::<i64>().ok()? * 100,
        2 => frac_str.parse::<i64>().ok()? * 10,
        _ => frac_str[..3].parse::<i64>().ok()?,
    };
    Some((h * 3600 + m * 60 + s) * 1000 + frac_ms)
}

pub fn format_ms_to_ass_ts(ms: i64) -> String {
    let clamped = ms.max(0);
    let cs = (clamped / 10) % 100;
    let total_secs = clamped / 1000;
    let s = total_secs % 60;
    let m = (total_secs / 60) % 60;
    let h = total_secs / 3600;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

fn format_ms_to_srt_ts(ms: i64) -> String {
    let clamped = ms.max(0);
    let rem_ms = clamped % 1000;
    let total_secs = clamped / 1000;
    let s = total_secs % 60;
    let m = (total_secs / 60) % 60;
    let h = total_secs / 3600;
    format!("{h:02}:{m:02}:{s:02},{rem_ms:03}")
}

/// Extracts clean dialogue cues from an embedded or external ASS/SSA subtitle stream.
/// Ported from `finalpi/bazarr` (`embedded_translation.py`):
/// - Drops vector drawings (`\p1+`) and raw drawing path text (`m x y l ...`)
/// - Dynamically detects frame-by-frame animated styles (`>=20` cues with median duration `<=150ms` or `>=10` identical repeats)
/// - Skips OP/ED/Karaoke/Signs styles and `\pos`/`\move`/`\org`/`\clip` screen signs
/// - Falls back to unfiltered base events if filtering retains `<10` cues and `<20%` (guards unconventional style names)
/// - Sorts chronologically and collapses consecutive identical lines ONLY within a `<=250ms` gap
pub fn clean_ass_dialogues(ass_content: &str) -> Vec<DialogueCue> {
    struct RawEv {
        start_ms: i64,
        end_ms: i64,
        start: String,
        end: String,
        style: String,
        raw_text: String,
        plain: String,
    }

    let mut base_events: Vec<RawEv> = Vec::new();
    let mut in_events = false;
    let mut format_fields: Vec<String> = Vec::new();

    for raw_line in ass_content.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_events = line.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if !in_events {
            continue;
        }

        if let Some(rest) = line.strip_prefix("Format:") {
            format_fields = rest
                .split(',')
                .map(|s| s.trim().to_lowercase())
                .collect();
            continue;
        }

        let Some(rest) = line.strip_prefix("Dialogue:") else {
            continue;
        };

        let expected_cols = if format_fields.is_empty() {
            10
        } else {
            format_fields.len()
        };

        let parts: Vec<&str> = rest.splitn(expected_cols, ',').collect();
        if parts.len() < expected_cols {
            continue;
        }

        let start_idx = format_fields
            .iter()
            .position(|f| f == "start")
            .unwrap_or(1);
        let end_idx = format_fields.iter().position(|f| f == "end").unwrap_or(2);
        let style_idx = format_fields
            .iter()
            .position(|f| f == "style")
            .unwrap_or(3);
        let text_idx = format_fields
            .iter()
            .position(|f| f == "text")
            .unwrap_or(expected_cols - 1);

        let start = parts[start_idx].trim();
        let end = parts[end_idx].trim();
        let style = parts[style_idx].trim();
        let raw_text = parts[text_idx];

        if re_vector_drawing().is_match(raw_text) {
            continue;
        }

        let stripped = re_override_tags().replace_all(raw_text, "");
        let lines: Vec<String> = stripped
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace("\\N", "\n")
            .replace("\\n", "\n")
            .replace("\\h", " ")
            .split('\n')
            .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|p| !p.is_empty() && !re_vector_drawing_text().is_match(p))
            .collect();

        if lines.is_empty() {
            continue;
        }
        let plain = lines.join(" ");
        let start_ms = parse_ass_ts_ms(start).unwrap_or(0);
        let end_ms = parse_ass_ts_ms(end).unwrap_or(start_ms);

        base_events.push(RawEv {
            start_ms,
            end_ms,
            start: start.to_string(),
            end: end.to_string(),
            style: style.to_string(),
            raw_text: raw_text.to_string(),
            plain,
        });
    }

    if base_events.is_empty() {
        return Vec::new();
    }

    // Detect frame-by-frame animated styles dynamically
    let mut by_style: HashMap<&str, Vec<&RawEv>> = HashMap::new();
    for ev in &base_events {
        by_style.entry(ev.style.as_str()).or_default().push(ev);
    }
    let mut animated_styles: HashSet<&str> = HashSet::new();
    for (style, entries) in &by_style {
        if entries.len() < 20 {
            continue;
        }
        let mut durations: Vec<i64> = entries
            .iter()
            .map(|e| (e.end_ms - e.start_ms).max(0))
            .collect();
        durations.sort_unstable();
        let median_dur = durations[durations.len() / 2];

        let mut counts: HashMap<&str, usize> = HashMap::new();
        let mut top_repeat = 0usize;
        for e in entries {
            let c = counts.entry(e.plain.as_str()).or_insert(0);
            *c += 1;
            top_repeat = top_repeat.max(*c);
        }

        if median_dur <= 150 || top_repeat >= 10 {
            animated_styles.insert(*style);
        }
    }

    let mut dialogue_events: Vec<&RawEv> = Vec::new();
    for ev in &base_events {
        if animated_styles.contains(ev.style.as_str()) || is_non_dialogue_style(&ev.style) {
            continue;
        }
        if re_positioned_sign().is_match(&ev.raw_text) {
            continue;
        }
        dialogue_events.push(ev);
    }

    // Safety fallback if filtering over-eliminated dialogue on unconventional style names
    // or Japanese ARIB TV closed-caption ASS tracks where ~90%+ of dialogue cues carry `\pos(...)`.
    let retained_ratio = dialogue_events.len() as f64 / base_events.len() as f64;
    let chosen: Vec<&RawEv> = if (dialogue_events.len() >= 10 && retained_ratio >= 0.15)
        || retained_ratio >= 0.25
    {
        dialogue_events
    } else {
        base_events.iter().collect()
    };

    let mut ordered = chosen;
    ordered.sort_by_key(|e| (e.start_ms, e.end_ms));

    // Collapse consecutive identical dialogue lines ONLY when gap <= 250ms (fixes minute-spanning bug)
    let mut cues: Vec<DialogueCue> = Vec::new();
    let mut last_end_ms: Option<i64> = None;
    for ev in ordered {
        if let (Some(prev), Some(prev_end)) = (cues.last_mut(), last_end_ms) {
            if prev.original_text == ev.plain && (ev.start_ms - prev_end) <= 250 {
                if ev.end_ms > prev_end {
                    prev.end = ev.end.clone();
                    last_end_ms = Some(ev.end_ms);
                }
                continue;
            }
        }
        let next_idx = cues.len() + 1;
        last_end_ms = Some(ev.end_ms);
        cues.push(DialogueCue {
            index: next_idx,
            start: ev.start.clone(),
            end: ev.end.clone(),
            style: ev.style.clone(),
            original_text: ev.plain.clone(),
            translated_text: None,
            cultural_note: None,
        });
    }

    cues
}

/// Strips hearing-impaired sound/music markers (preserving sung lyrics) before LLM translation.
/// Ported from `finalpi/bazarr` (`hi_filter.py`).
pub fn strip_hi_from_cues(cues: Vec<DialogueCue>) -> Vec<DialogueCue> {
    let mut out = Vec::with_capacity(cues.len());
    for mut cue in cues {
        let lines: Vec<String> = cue
            .original_text
            .replace("\\N", "\n")
            .split('\n')
            .filter(|line| {
                let t = line.trim();
                !t.is_empty()
                    && !re_pure_hi_bracket().is_match(t)
                    && !re_pure_hi_music().is_match(t)
            })
            .map(|line| {
                // Keep sung lyrics while stripping bare music-note glyphs and inline [sighs]/(laughs) tags
                let no_notes = line.replace(['♪', '♫'], "");
                let no_inline = re_inline_hi_brackets().replace_all(&no_notes, " ");
                no_inline.split_whitespace().collect::<Vec<_>>().join(" ")
            })
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        cue.original_text = lines.join(" ");
        cue.index = out.len() + 1;
        out.push(cue);
    }
    out
}

/// Converts `#RRGGBB` web hex color into ASS `&H00BBGGRR` format.
fn hex_to_ass_bgr(hex: &str, fallback: &str) -> String {
    let clean = hex.trim().trim_start_matches('#');
    let chosen = if clean.len() == 6 && clean.chars().all(|c| c.is_ascii_hexdigit()) {
        clean
    } else {
        fallback.trim_start_matches('#')
    };
    let r = &chosen[0..2];
    let g = &chosen[2..4];
    let b = &chosen[4..6];
    format!("&H00{}{}{}", b.to_ascii_uppercase(), g.to_ascii_uppercase(), r.to_ascii_uppercase())
}

/// Renders a 1080p styled bilingual ASS subtitle using customizable `AssAppearanceConfig`,
/// `Collisions: Reverse` (preventing multi-line Target/Original overlaps), and non-overlapping
/// top-center `Note` cues (`Layer=5`, `>=3.5s` floor, `100ms` separation, dynamic column wrapping).
pub fn render_bilingual_ass_styled(
    title: &str,
    cues: &[DialogueCue],
    include_original: bool,
    style: &AssAppearanceConfig,
) -> String {
    let mut out = String::with_capacity(cues.len() * 180 + 1536);

    let zh_font = if style.chinese_font_name.trim().is_empty() {
        "Noto Sans CJK SC"
    } else {
        style.chinese_font_name.trim()
    };
    let orig_font = if style.original_font_name.trim().is_empty() {
        "Arial"
    } else {
        style.original_font_name.trim()
    };
    let note_font = if style.note_font_name.trim().is_empty() {
        zh_font
    } else {
        style.note_font_name.trim()
    };

    let zh_primary = hex_to_ass_bgr(&style.chinese_primary_color, "#FFFFFF");
    let zh_outline = hex_to_ass_bgr(&style.chinese_outline_color, "#000000");
    let orig_primary = hex_to_ass_bgr(&style.original_primary_color, "#CBD5E1");
    let orig_outline = hex_to_ass_bgr(&style.original_outline_color, "#000000");
    let note_primary = hex_to_ass_bgr(&style.note_primary_color, "#FFE28A");
    let note_outline = hex_to_ass_bgr(&style.note_outline_color, "#000000");

    let zh_bold = if style.chinese_bold { -1 } else { 0 };
    let orig_bold = if style.original_bold { -1 } else { 0 };
    let note_bold = if style.note_bold { -1 } else { 0 };

    out.push_str("[Script Info]\n");
    out.push_str(&format!("Title: {title}\n"));
    out.push_str("ScriptType: v4.00+\n");
    out.push_str("PlayResX: 1920\n");
    out.push_str("PlayResY: 1080\n");
    out.push_str("WrapStyle: 2\n");
    out.push_str("ScaledBorderAndShadow: yes\n");
    out.push_str("Collisions: Reverse\n\n");

    out.push_str("[V4+ Styles]\n");
    out.push_str("Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n");
    out.push_str(&format!(
        "Style: Target,{zh_font},{},{zh_primary},&H000000FF,{zh_outline},{zh_outline},{zh_bold},0,0,0,100,100,0,0,1,{},{},2,40,40,{},1\n",
        style.chinese_font_size,
        style.chinese_outline,
        style.chinese_shadow,
        style.bilingual_margin_v
    ));
    out.push_str(&format!(
        "Style: Original,{orig_font},{},{orig_primary},&H000000FF,{orig_outline},{orig_outline},{orig_bold},0,0,0,100,100,0,0,1,{},{},2,40,40,{},1\n",
        style.original_font_size,
        style.original_outline,
        style.original_shadow,
        style.bilingual_margin_v
    ));
    out.push_str(&format!(
        "Style: Note,{note_font},{},{note_primary},&H000000FF,{note_outline},{note_outline},{note_bold},0,0,0,100,100,0,0,1,{},{},8,60,60,{},1\n\n",
        style.note_font_size,
        style.note_outline,
        style.note_shadow,
        style.note_margin_v
    ));

    out.push_str("[Events]\n");
    out.push_str("Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n");

    // Collect cultural notes separately so we can enforce >=3.5s display floor and 100ms non-overlap
    let mut raw_notes: Vec<(i64, i64, String)> = Vec::new();

    for cue in cues {
        if cue.translated_text.as_deref() == Some(OMIT_HI_CUE) {
            continue;
        }
        let target_raw = cue
            .translated_text
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(&cue.original_text);
        let target_wrapped = wrap_translation(target_raw, 48);

        // Emit Original before Target so `Collisions: Reverse` stacks Target cleanly above Original
        if include_original && cue.translated_text.is_some() {
            let orig_wrapped = wrap_translation(&cue.original_text, 64);
            out.push_str(&format!(
                "Dialogue: 0,{},{},Original,,0,0,0,,{}\n",
                cue.start, cue.end, orig_wrapped
            ));
        }

        out.push_str(&format!(
            "Dialogue: 0,{},{},Target,,0,0,0,,{}\n",
            cue.start, cue.end, target_wrapped
        ));

        if let Some(note) = cue.cultural_note.as_deref().filter(|n| !n.trim().is_empty()) {
            let st_ms = parse_ass_ts_ms(&cue.start).unwrap_or(0);
            let en_ms = parse_ass_ts_ms(&cue.end).unwrap_or(st_ms + 2000);
            let prefixed = if note.starts_with("〔注〕") || note.starts_with("注：") {
                note.to_string()
            } else {
                format!("〔注〕{note}")
            };
            raw_notes.push((st_ms, en_ms, prefixed));
        }
    }

    if !raw_notes.is_empty() {
        raw_notes.sort_by_key(|n| n.0);
        let note_wrap_width = ((1380 / style.note_font_size.max(18)) * 2).clamp(36, 64) as usize;
        for i in 0..raw_notes.len() {
            let (start_ms, end_ms, ref text) = raw_notes[i];
            let mut note_end = end_ms.max(start_ms + 3500);
            if i + 1 < raw_notes.len() {
                let next_start = raw_notes[i + 1].0;
                if note_end > next_start - 100 {
                    note_end = if next_start > start_ms + 500 {
                        next_start - 100
                    } else {
                        end_ms.max(start_ms + 500)
                    };
                }
            }
            if note_end <= start_ms {
                note_end = start_ms + 500;
            }
            let wrapped = wrap_translation(text, note_wrap_width);
            out.push_str(&format!(
                "Dialogue: 5,{},{},Note,,0,0,0,,{}\n",
                format_ms_to_ass_ts(start_ms),
                format_ms_to_ass_ts(note_end),
                wrapped
            ));
        }
    }

    out
}

/// Backwards-compatible helper rendering 1080p bilingual ASS with default appearance config.
pub fn render_bilingual_ass(title: &str, cues: &[DialogueCue], include_original: bool) -> String {
    render_bilingual_ass_styled(title, cues, include_original, &AssAppearanceConfig::default())
}

/// Renders translated cues as clean UTF-8 SRT (optional output format when user prefers SRT over ASS).
pub fn render_bilingual_srt(cues: &[DialogueCue], include_original: bool) -> String {
    let mut out = String::with_capacity(cues.len() * 120);
    let mut seq = 0usize;
    for cue in cues {
        if cue.translated_text.as_deref() == Some(OMIT_HI_CUE) {
            continue;
        }
        let target_raw = cue
            .translated_text
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(&cue.original_text);
        let target = wrap_translation(target_raw, 48).replace("\\N", "\n");
        let st_ms = parse_ass_ts_ms(&cue.start).unwrap_or(0);
        let en_ms = parse_ass_ts_ms(&cue.end).unwrap_or(st_ms + 2000);
        seq += 1;
        out.push_str(&format!(
            "{seq}\n{} --> {}\n{target}",
            format_ms_to_srt_ts(st_ms),
            format_ms_to_srt_ts(en_ms)
        ));
        if include_original && cue.translated_text.is_some() {
            out.push('\n');
            out.push_str(&cue.original_text);
        }
        out.push_str("\n\n");
    }
    out
}

/// Low-priority Jellyfin-compatible filename for LLM-generated subtitles (`.llm.<lang>.<ext>`).
pub fn llm_subtitle_filename_with_ext(video_stem: &str, lang_code: &str, ext: &str) -> String {
    let clean_ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let final_ext = if clean_ext == "srt" { "srt" } else { "ass" };
    format!("{video_stem}.llm.{lang_code}.{final_ext}")
}

/// Low-priority Jellyfin-compatible filename for LLM-generated subtitles (`.llm.<lang>.ass`).
pub fn llm_subtitle_filename(video_stem: &str, lang_code: &str) -> String {
    llm_subtitle_filename_with_ext(video_stem, lang_code, "ass")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SubtitlePreviewCue {
    pub index: usize,
    pub start: String,
    pub end: String,
    pub translated: String,
    pub original: Option<String>,
    pub note: Option<String>,
    pub style: Option<String>,
}

fn contains_cjk(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c))
}

fn contains_foreign_script(s: &str) -> bool {
    s.chars().any(|c| {
        c.is_ascii_alphabetic()
            || ('\u{3040}'..='\u{30FF}').contains(&c)
            || ('\u{AC00}'..='\u{D7AF}').contains(&c)
    })
}

fn strip_html_and_ass_tags(raw: &str) -> String {
    let no_ass = re_override_tags().replace_all(raw, "");
    let mut out = String::with_capacity(no_ass.len());
    let mut in_tag = false;
    for ch in no_ass.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Splits a multi-line bilingual cue (e.g. `中文译文\NEnglish line`) into `(translated, Some(original))`.
fn split_bilingual_lines(text: &str) -> (String, Option<String>) {
    let normalized = text
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ");
    let lines: Vec<String> = normalized
        .lines()
        .map(|l| strip_html_and_ass_tags(l).trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    if lines.len() >= 2 {
        let mut cjk_lines = Vec::new();
        let mut foreign_lines = Vec::new();
        for l in &lines {
            if contains_cjk(l) {
                cjk_lines.push(l.as_str());
            } else if contains_foreign_script(l) {
                foreign_lines.push(l.as_str());
            } else {
                cjk_lines.push(l.as_str());
            }
        }
        if !cjk_lines.is_empty() && !foreign_lines.is_empty() {
            return (cjk_lines.join("\n"), Some(foreign_lines.join("\n")));
        }
    }

    (lines.join("\n"), None)
}

/// Decodes raw subtitle bytes cleanly with automatic legacy encoding detection:
/// UTF-16LE/BE BOM -> UTF-8 (strict) -> GB18030 / Big5 / Shift-JIS / EUC-KR / Windows-1252.
pub fn decode_subtitle_bytes(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.len() >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF {
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.trim_start_matches('\u{feff}').to_string();
    }

    // Score candidate legacy encodings commonly encountered in Chinese/Japanese/Korean/Western subtitles
    let candidates = [
        encoding_rs::GB18030,
        encoding_rs::BIG5,
        encoding_rs::SHIFT_JIS,
        encoding_rs::EUC_KR,
        encoding_rs::WINDOWS_1252,
    ];
    let mut best_text: Option<String> = None;
    let mut best_score = i64::MIN;

    for enc in candidates {
        let (decoded, _, had_errors) = enc.decode(bytes);
        let sample = decoded.as_ref();
        let replacements = sample.chars().filter(|&c| c == '\u{FFFD}').count() as i64;
        let cjk = sample
            .chars()
            .filter(|&c| {
                ('\u{4E00}'..='\u{9FFF}').contains(&c)
                    || ('\u{3040}'..='\u{30FF}').contains(&c)
                    || ('\u{AC00}'..='\u{D7AF}').contains(&c)
            })
            .count() as i64;
        let printable_ascii = sample
            .chars()
            .filter(|&c| c.is_ascii_graphic() || c.is_ascii_whitespace())
            .count() as i64;
        let score = cjk * 4 + printable_ascii - replacements * 50 - if had_errors { 200 } else { 0 };
        if score > best_score {
            best_score = score;
            best_text = Some(sample.trim_start_matches('\u{feff}').to_string());
        }
    }

    best_text.unwrap_or_else(|| {
        String::from_utf8_lossy(bytes)
            .trim_start_matches('\u{feff}')
            .to_string()
    })
}

fn srt_ts_to_ass(raw: &str) -> String {
    let norm = raw.trim().replace(',', ".");
    let parts: Vec<&str> = norm.split(':').collect();
    let (h, m, sec_part) = match parts.len() {
        3 => (
            parts[0].trim().parse::<u32>().unwrap_or(0),
            parts[1].trim().parse::<u32>().unwrap_or(0),
            parts[2].trim(),
        ),
        2 => (0, parts[0].trim().parse::<u32>().unwrap_or(0), parts[1].trim()),
        _ => return norm,
    };
    let (s, cs) = if let Some((sec_s, frac)) = sec_part.split_once('.') {
        let sec = sec_s.parse::<u32>().unwrap_or(0);
        let padded = format!("{frac:0<3}");
        let ms = padded[..3].parse::<u32>().unwrap_or(0);
        (sec, (ms / 10).min(99))
    } else {
        (sec_part.parse::<u32>().unwrap_or(0), 0)
    };
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

/// Parses raw subtitle bytes (`.ass`/`.ssa`/`.srt`/`.vtt`) into cleaned `DialogueCue`s
/// with ASS timestamps ready for LLM bilingual translation.
pub fn parse_subtitle_bytes_to_cues(raw: &[u8]) -> Vec<DialogueCue> {
    let body = decode_subtitle_bytes(raw);
    if body.contains("[Events]") && body.contains("Dialogue:") {
        return clean_ass_dialogues(&body);
    }

    let cleaned_body = crate::engine::subtitle_coverage::strip_vtt_non_cue_blocks(&body);
    let lines: Vec<&str> = cleaned_body.lines().collect();
    let mut cues: Vec<DialogueCue> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if let Some((left, right)) = trimmed.split_once("-->") {
            let start = srt_ts_to_ass(left);
            let end_raw = right.split_whitespace().next().unwrap_or("");
            let end = srt_ts_to_ass(end_raw);
            i += 1;
            let mut text_lines = Vec::new();
            while i < lines.len() && !lines[i].trim().is_empty() {
                text_lines.push(lines[i].trim());
                i += 1;
            }
            let joined = text_lines.join(" ");
            let cleaned = strip_html_and_ass_tags(&joined);
            let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
            if collapsed.is_empty() {
                continue;
            }
            if let Some(prev) = cues.last_mut() {
                let prev_end = parse_ass_ts_ms(&prev.end).unwrap_or(0);
                let cur_start = parse_ass_ts_ms(&start).unwrap_or(0);
                if prev.original_text == collapsed && (cur_start - prev_end) <= 250 {
                    prev.end = end;
                    continue;
                }
            }
            cues.push(DialogueCue {
                index: cues.len() + 1,
                start,
                end,
                style: "Default".to_string(),
                original_text: collapsed,
                translated_text: None,
                cultural_note: None,
            });
        } else {
            i += 1;
        }
    }
    cues
}

fn strip_note_display_prefix(clean: &str) -> String {
    clean
        .strip_prefix("〔注〕")
        .or_else(|| clean.strip_prefix("注："))
        .unwrap_or(clean)
        .trim()
        .to_string()
}

/// Parses an ASS/SSA/SRT/VTT subtitle file into paired bilingual preview rows.
/// Automatically merges `Target` + `Original` + `Note` tracks generated by Jellint LLM translation
/// as well as dual-line bilingual subtitles (`\N` or multi-line SRT).
pub fn parse_subtitle_preview(content: &str) -> (String, Vec<SubtitlePreviewCue>) {
    let body = content.trim_start_matches('\u{feff}');
    let is_ass = body.contains("[Events]") || body.contains("Dialogue:");

    if is_ass {
        let mut cues: Vec<SubtitlePreviewCue> = Vec::new();
        let mut by_ts: HashMap<(String, String), usize> = HashMap::new();
        let mut by_start: HashMap<String, usize> = HashMap::new();

        for line in body.lines() {
            let trimmed = line.trim();
            let Some(rest) = trimmed.strip_prefix("Dialogue:") else {
                continue;
            };
            let parts: Vec<&str> = rest.splitn(10, ',').collect();
            if parts.len() < 10 {
                continue;
            }
            let start = parts[1].trim().to_string();
            let end = parts[2].trim().to_string();
            let style = parts[3].trim().to_string();
            let raw_text = parts[9].trim();

            if re_vector_drawing().is_match(raw_text) {
                continue;
            }

            let style_lower = style.to_lowercase();
            let key = (start.clone(), end.clone());

            if style_lower == "target" || style_lower == "original" || style_lower == "note" {
                let clean = strip_html_and_ass_tags(raw_text)
                    .replace("\\N", "\n")
                    .replace("\\n", "\n")
                    .trim()
                    .to_string();
                if clean.is_empty() {
                    continue;
                }
                // Notes may have extended end-time (>=3.5s floor), so match by `(start, end)` or `start`
                let existing_idx = by_ts
                    .get(&key)
                    .copied()
                    .or_else(|| (style_lower == "note").then(|| by_start.get(&start).copied()).flatten());
                if let Some(idx) = existing_idx {
                    let entry = &mut cues[idx];
                    if style_lower == "target" {
                        entry.translated = clean;
                    } else if style_lower == "original" {
                        entry.original = Some(clean);
                    } else if style_lower == "note" {
                        entry.note = Some(strip_note_display_prefix(&clean));
                    }
                } else {
                    let idx = cues.len();
                    by_ts.insert(key, idx);
                    by_start.entry(start.clone()).or_insert(idx);
                    let (translated, original, note) = match style_lower.as_str() {
                        "original" => (String::new(), Some(clean), None),
                        "note" => (String::new(), None, Some(strip_note_display_prefix(&clean))),
                        _ => (clean, None, None),
                    };
                    cues.push(SubtitlePreviewCue {
                        index: idx + 1,
                        start,
                        end,
                        translated,
                        original,
                        note,
                        style: Some(style),
                    });
                }
                continue;
            }

            let (translated, original) = split_bilingual_lines(raw_text);
            if translated.is_empty() && original.is_none() {
                continue;
            }
            if let Some(&idx) = by_ts.get(&key) {
                let entry = &mut cues[idx];
                if entry.original.is_none() && original.is_none() {
                    if contains_cjk(&entry.translated) && !contains_cjk(&translated) {
                        entry.original = Some(translated);
                        continue;
                    } else if !contains_cjk(&entry.translated) && contains_cjk(&translated) {
                        let prev = std::mem::replace(&mut entry.translated, translated);
                        entry.original = Some(prev);
                        continue;
                    }
                }
            }

            let idx = cues.len();
            by_ts.entry(key).or_insert(idx);
            by_start.entry(start.clone()).or_insert(idx);
            cues.push(SubtitlePreviewCue {
                index: idx + 1,
                start,
                end,
                translated,
                original,
                note: None,
                style: (!style.is_empty()).then_some(style),
            });
        }

        return ("ass".to_string(), cues);
    }

    // SRT / WebVTT parser
    let format = if body.starts_with("WEBVTT") {
        "vtt"
    } else {
        "srt"
    };
    let lines: Vec<&str> = body.lines().collect();
    let mut cues = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if let Some((left, right)) = trimmed.split_once("-->") {
            let start = left.trim().to_string();
            let end = right
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            i += 1;
            let mut text_lines = Vec::new();
            while i < lines.len() && !lines[i].trim().is_empty() {
                text_lines.push(lines[i].trim());
                i += 1;
            }
            let joined = text_lines.join("\n");
            let (translated, original) = split_bilingual_lines(&joined);
            if !translated.is_empty() || original.is_some() {
                cues.push(SubtitlePreviewCue {
                    index: cues.len() + 1,
                    start,
                    end,
                    translated,
                    original,
                    note: None,
                    style: None,
                });
            }
        } else {
            i += 1;
        }
    }

    (format.to_string(), cues)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_ANIME_ASS: &str = r#"[Script Info]
Title: Sample Anime

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:04.00,OP,,0,0,0,,{\k40}Yuusha no uta
Dialogue: 0,0:00:05.00,0:00:07.00,Signs,,0,0,0,,{\pos(960,200)}Chapter 1
Dialogue: 0,0:00:08.00,0:00:09.00,Default,,0,0,0,,{\p1}m 0 0 l 100 0 100 100
Dialogue: 0,0:00:10.00,0:00:11.00,Default,,0,0,0,,{\i1}Hello there.
Dialogue: 0,0:00:11.00,0:00:12.50,Default,,0,0,0,,Hello there.
Dialogue: 0,0:05:00.00,0:05:02.00,Default,,0,0,0,,Hello there.
Dialogue: 0,0:00:13.00,0:00:16.00,Default,,0,0,0,,Let's go\Ntogether!
"#;

    #[test]
    fn cleans_anime_ass_and_respects_250ms_duplicate_gap() {
        let cues = clean_ass_dialogues(SAMPLE_ANIME_ASS);
        // Distant duplicate at 0:05:00 MUST NOT merge with 0:00:10!
        assert_eq!(cues.len(), 3);
        assert_eq!(cues[0].original_text, "Hello there.");
        assert_eq!(cues[0].start, "0:00:10.00");
        assert_eq!(cues[0].end, "0:00:12.50");
        assert_eq!(cues[1].original_text, "Let's go together!");
        assert_eq!(cues[2].original_text, "Hello there.");
        assert_eq!(cues[2].start, "0:05:00.00");
    }

    #[test]
    fn renders_bilingual_ass_with_collisions_reverse_and_note_duration_floor() {
        let mut cues = clean_ass_dialogues(SAMPLE_ANIME_ASS);
        cues[0].translated_text = Some("你好呀".into());
        cues[0].cultural_note = Some("〔注〕此处对应日语双关语".into());

        let ass = render_bilingual_ass("Frieren", &cues, true);
        assert!(ass.contains("Collisions: Reverse"));
        assert!(ass.contains("Style: Target,"));
        assert!(ass.contains("Style: Original,"));
        assert!(ass.contains("Style: Note,"));
        // Note floor >= 3.5s: 0:00:10.00 -> 0:00:13.50 on Layer 5
        assert!(ass.contains("Dialogue: 5,0:00:10.00,0:00:13.50,Note,,0,0,0,,〔注〕此处对应日语双关语"));
        assert_eq!(
            llm_subtitle_filename("Frieren - S01E01", "zh-Hans"),
            "Frieren - S01E01.llm.zh-Hans.ass"
        );

        let (fmt, preview) = parse_subtitle_preview(&ass);
        assert_eq!(fmt, "ass");
        assert_eq!(preview[0].translated, "你好呀");
        assert_eq!(preview[0].original.as_deref(), Some("Hello there."));
        assert_eq!(preview[0].note.as_deref(), Some("此处对应日语双关语"));
    }

    #[test]
    fn decodes_gb18030_subtitle_bytes_cleanly() {
        let (encoded, _, _) = encoding_rs::GB18030.encode("1\n00:00:01,000 --> 00:00:03,000\n你好世界\n");
        let decoded = decode_subtitle_bytes(&encoded);
        assert!(decoded.contains("你好世界"));
    }

    #[test]
    fn strips_hi_sound_tags_but_preserves_sung_lyrics() {
        let cues = vec![
            DialogueCue {
                index: 1,
                start: "0:00:01.00".into(),
                end: "0:00:03.00".into(),
                style: "Default".into(),
                original_text: "[door creaks]".into(),
                translated_text: None,
                cultural_note: None,
            },
            DialogueCue {
                index: 2,
                start: "0:00:04.00".into(),
                end: "0:00:06.00".into(),
                style: "Default".into(),
                original_text: "♪ We are the champions ♪".into(),
                translated_text: None,
                cultural_note: None,
            },
        ];
        let filtered = strip_hi_from_cues(cues);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].original_text, "We are the champions");
    }

    #[test]
    fn parses_srt_bytes_into_clean_dialogue_cues() {
        let srt = "1\n00:00:01,250 --> 00:00:03,800\n<i>Hello</i>\nworld!\n\n2\n00:01:05,000 --> 00:01:08,120\n{\\an8}Next line\n";
        let cues = parse_subtitle_bytes_to_cues(srt.as_bytes());
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start, "0:00:01.25");
        assert_eq!(cues[0].end, "0:00:03.80");
        assert_eq!(cues[0].original_text, "Hello world!");
        assert_eq!(cues[1].start, "0:01:05.00");
        assert_eq!(cues[1].original_text, "Next line");
    }
}
