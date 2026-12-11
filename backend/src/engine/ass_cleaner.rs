use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

fn re_override_tags() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{[^}]*\}").unwrap())
}

fn re_vector_drawing() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\\p[1-9]\d*").unwrap())
}

fn re_positioned_sign() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\\(?:pos|move|org|clip|iclip)\(").unwrap())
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
    let s = style.trim().to_lowercase();
    [
        "op",
        "ed",
        "karaoke",
        "kfx",
        "sign",
        "signs",
        "title",
        "credits",
        "staff",
        "romaji",
        "lyrics",
        "song",
        "screen",
        "caption",
        "eyecatch",
    ]
    .iter()
    .any(|kw| s == *kw || s.starts_with(&format!("{kw}_")) || s.contains(&format!(" {kw}")))
}

/// Extracts clean dialogue cues from an embedded or external ASS/SSA subtitle stream.
/// Inspired by finalpi/bazarr's anime ASS cleaner:
/// - Skips OP/ED/Karaoke/Signs styles
/// - Drops vector drawings (`\p1+`) and animated screen signs (`\pos`/`\move`)
/// - Strips ASS override tags (`{\...}`) and normalizes line breaks
/// - Deduplicates consecutive identical dialogue lines (e.g. frame-by-frame effects)
pub fn clean_ass_dialogues(ass_content: &str) -> Vec<DialogueCue> {
    let mut cues: Vec<DialogueCue> = Vec::new();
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

        if is_non_dialogue_style(style) {
            continue;
        }
        if re_vector_drawing().is_match(raw_text) || re_positioned_sign().is_match(raw_text) {
            continue;
        }

        let stripped = re_override_tags().replace_all(raw_text, "");
        let normalized = stripped
            .replace("\\N", " ")
            .replace("\\n", " ")
            .replace("\\h", " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");

        if normalized.is_empty() {
            continue;
        }

        // Collapse consecutive identical dialogue lines produced by frame-by-frame ASS effects
        if let Some(prev) = cues.last_mut() {
            if prev.original_text == normalized && prev.style == style {
                prev.end = end.to_string();
                continue;
            }
        }

        let next_idx = cues.len() + 1;
        cues.push(DialogueCue {
            index: next_idx,
            start: start.to_string(),
            end: end.to_string(),
            style: style.to_string(),
            original_text: normalized,
            translated_text: None,
            cultural_note: None,
        });
    }

    cues
}

/// Renders a 1080p styled bilingual ASS subtitle with `Target`, `Original`, and top-center `Note` styles.
pub fn render_bilingual_ass(title: &str, cues: &[DialogueCue], include_original: bool) -> String {
    let mut out = String::with_capacity(cues.len() * 160 + 1024);

    out.push_str("[Script Info]\n");
    out.push_str(&format!("Title: {title}\n"));
    out.push_str("ScriptType: v4.00+\n");
    out.push_str("PlayResX: 1920\n");
    out.push_str("PlayResY: 1080\n");
    out.push_str("WrapStyle: 2\n");
    out.push_str("ScaledBorderAndShadow: yes\n\n");

    out.push_str("[V4+ Styles]\n");
    out.push_str("Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n");
    // Bottom-center Chinese target dialogue
    out.push_str("Style: Target,Noto Sans CJK SC,62,&H00FFFFFF,&H000000FF,&H00141414,&H80000000,-1,0,0,0,100,100,1,0,1,3,1,2,60,60,42,1\n");
    // Secondary original language line right underneath/above
    out.push_str("Style: Original,Noto Sans,40,&H00D8D8D8,&H000000FF,&H00141414,&H80000000,0,0,0,0,100,100,0,0,1,2.2,1,2,60,60,12,1\n");
    // Top-center fansub cultural/wordplay note
    out.push_str("Style: Note,Noto Sans CJK SC,42,&H00C8F0FF,&H000000FF,&H00141414,&H96000000,0,0,0,0,100,100,0.5,0,1,2.4,1,8,80,80,32,1\n\n");

    out.push_str("[Events]\n");
    out.push_str("Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n");

    for cue in cues {
        let target = cue
            .translated_text
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(&cue.original_text);

        out.push_str(&format!(
            "Dialogue: 0,{},{},Target,,0,0,0,,{}\n",
            cue.start, cue.end, target
        ));

        if include_original && cue.translated_text.is_some() {
            out.push_str(&format!(
                "Dialogue: 0,{},{},Original,,0,0,0,,{}\n",
                cue.start, cue.end, cue.original_text
            ));
        }

        if let Some(note) = cue.cultural_note.as_deref().filter(|n| !n.trim().is_empty()) {
            out.push_str(&format!(
                "Dialogue: 1,{},{},Note,,0,0,0,,注：{}\n",
                cue.start, cue.end, note
            ));
        }
    }

    out
}

/// Low-priority Jellyfin-compatible filename for LLM-generated subtitles (`.llm.<lang>.ass`)
/// so authoritative human subtitles downloaded later can still replace them cleanly.
pub fn llm_subtitle_filename(video_stem: &str, lang_code: &str) -> String {
    format!("{video_stem}.llm.{lang_code}.ass")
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

/// Decodes raw subtitle bytes cleanly (supports UTF-8 with/without BOM and UTF-16LE/BE).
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
    String::from_utf8_lossy(bytes)
        .trim_start_matches('\u{feff}')
        .to_string()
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

    let lines: Vec<&str> = body.lines().collect();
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
                if prev.original_text == collapsed && prev.end == start {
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

/// Parses an ASS/SSA/SRT/VTT subtitle file into paired bilingual preview rows.
/// Automatically merges `Target` + `Original` + `Note` tracks generated by Jellint LLM translation
/// as well as dual-line bilingual subtitles (`\N` or multi-line SRT).
pub fn parse_subtitle_preview(content: &str) -> (String, Vec<SubtitlePreviewCue>) {
    let body = content.trim_start_matches('\u{feff}');
    let is_ass = body.contains("[Events]") || body.contains("Dialogue:");

    if is_ass {
        let mut cues: Vec<SubtitlePreviewCue> = Vec::new();
        let mut by_ts: std::collections::HashMap<(String, String), usize> =
            std::collections::HashMap::new();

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
                if let Some(&idx) = by_ts.get(&key) {
                    let entry = &mut cues[idx];
                    if style_lower == "target" {
                        entry.translated = clean;
                    } else if style_lower == "original" {
                        entry.original = Some(clean);
                    } else if style_lower == "note" {
                        let stripped = clean.strip_prefix("注：").unwrap_or(&clean).to_string();
                        entry.note = Some(stripped);
                    }
                } else {
                    let idx = cues.len();
                    by_ts.insert(key, idx);
                    let (translated, original, note) = match style_lower.as_str() {
                        "original" => (String::new(), Some(clean), None),
                        "note" => (
                            String::new(),
                            None,
                            Some(clean.strip_prefix("注：").unwrap_or(&clean).to_string()),
                        ),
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
            // Merge consecutive lines sharing exact timestamp when one is Chinese and the other is foreign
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
Dialogue: 0,0:00:13.00,0:00:16.00,Default,,0,0,0,,Let's go\Ntogether!
"#;

    #[test]
    fn cleans_anime_ass_signs_karaoke_and_duplicates() {
        let cues = clean_ass_dialogues(SAMPLE_ANIME_ASS);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].original_text, "Hello there.");
        assert_eq!(cues[0].start, "0:00:10.00");
        assert_eq!(cues[0].end, "0:00:12.50");
        assert_eq!(cues[1].original_text, "Let's go together!");
    }

    #[test]
    fn renders_bilingual_ass_with_cultural_note() {
        let mut cues = clean_ass_dialogues(SAMPLE_ANIME_ASS);
        cues[0].translated_text = Some("你好呀".into());
        cues[0].cultural_note = Some("此处对应日语双关语".into());

        let ass = render_bilingual_ass("Frieren", &cues, true);
        assert!(ass.contains("Style: Target,"));
        assert!(ass.contains("Style: Original,"));
        assert!(ass.contains("Style: Note,"));
        assert!(ass.contains("Dialogue: 0,0:00:10.00,0:00:12.50,Target,,0,0,0,,你好呀"));
        assert!(ass.contains("Dialogue: 0,0:00:10.00,0:00:12.50,Original,,0,0,0,,Hello there."));
        assert!(ass.contains("Dialogue: 1,0:00:10.00,0:00:12.50,Note,,0,0,0,,注：此处对应日语双关语"));
        assert_eq!(
            llm_subtitle_filename("Frieren - S01E01", "zh-Hans"),
            "Frieren - S01E01.llm.zh-Hans.ass"
        );

        let (fmt, preview) = parse_subtitle_preview(&ass);
        assert_eq!(fmt, "ass");
        assert_eq!(preview.len(), 2);
        assert_eq!(preview[0].translated, "你好呀");
        assert_eq!(preview[0].original.as_deref(), Some("Hello there."));
        assert_eq!(preview[0].note.as_deref(), Some("此处对应日语双关语"));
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
