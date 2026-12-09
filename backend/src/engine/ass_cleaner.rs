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
    }
}
