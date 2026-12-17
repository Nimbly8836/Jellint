//! Pure-Rust offline subtitle timeline validation & auto-alignment engine.
//!
//! Inspired by `finalpi/bazarr` (`audio_validation.py` / `segmented_alignment.py`), upgraded with:
//! - Concurrent multi-window extraction (`tokio::sync::Semaphore` capped at 4 for NAS safety)
//! - Embedded PGS/VobSub packet timestamp reference (zero OCR) + 5.1 center-channel (`FC`) speech VAD
//! - Iterative Radix-2 FFT normalized cross-correlation (O(N log N), <15 ms for 7 windows × 7 FPS rates)
//! - Two-stage fast pass (0-offset early exit) -> FPS/offset search -> piecewise step-jump detection
//!   with binary-search cut-point refinement snapped to the longest silent gap!

use std::collections::HashMap;
use std::f64::consts::PI;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use regex::Regex;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use utoipa::ToSchema;

use crate::engine::reference_align::{align_against_embedded_english, MIN_OFFSET_CORRECTION};
use crate::engine::subtitle_coverage::evaluate_subtitle_coverage;
use crate::error::{AppError, AppResult};

const CACHE_VERSION: u32 = 3;
const MAX_CACHE_ENTRIES: usize = 512;
const FAILURE_BACKOFF_SECS: u64 = 300;
const FFPROBE_TIMEOUT_SECS: u64 = 20;
const FFMPEG_TIMEOUT_SECS: u64 = 40;
const HZ: usize = 10; // 100 ms bins
const MAX_OFFSET_SECS: f64 = 120.0;
const FRACTIONS_LONG: &[f64] = &[0.10, 0.23, 0.36, 0.50, 0.64, 0.77, 0.90];
const FRACTIONS_REMUX: &[f64] = &[0.10, 0.26, 0.42, 0.58, 0.74, 0.90];
const FRACTIONS_SHORT: &[f64] = &[0.12, 0.31, 0.50, 0.69, 0.88];
const RATES: &[f64] = &[
    1.0,
    1000.0 / 1001.0,
    1001.0 / 1000.0,
    24.0 / 25.0,
    25.0 / 24.0,
    24000.0 / 25025.0,
    25025.0 / 24000.0,
];
const CENTER_AUDIO_FILTER: &str = "pan=mono|c0=FC,highpass=f=200,lowpass=f=3400";
const MONO_SPEECH_FILTER: &str = "highpass=f=200,lowpass=f=3400";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimingReference {
    pub version: u32,
    pub source: String, // "embedded_text_sub" | "embedded_pgs" | "audio_vad_5_1_fc" | "audio_vad_mono"
    pub duration_secs: f64,
    pub window_secs: f64,
    pub hz: usize,
    pub audio_stream_index: usize,
    pub use_center_channel: bool,
    pub bitmap_stream_index: Option<usize>,
    pub bitmap_codec: Option<String>,
    /// Optional embedded English/text subtitle stream index for secondary text-anchor verification.
    #[serde(default)]
    pub embedded_text_stream_index: Option<usize>,
    /// Optional embedded bitmap (PGS/VobSub) stream retained for cascade fallback when audio VAD is inconclusive.
    #[serde(default)]
    pub fallback_bitmap_stream_index: Option<usize>,
    #[serde(default)]
    pub fallback_bitmap_codec: Option<String>,
    pub format_start_time: f64,
    pub starts: Vec<f64>,
    pub windows: Vec<Vec<f32>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TimingSegment {
    pub start_secs: f64,
    pub end_secs: f64,
    pub rate: f64,
    pub offset_secs: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TimingVerdict {
    pub accepted: bool,
    /// True when verification could not reach a definitive mismatch (e.g., <3 informative windows).
    /// Inconclusive verdicts MUST NOT be permanently blacklisted in `subtitle_rejections`.
    #[serde(default)]
    pub inconclusive: bool,
    pub method: String,
    pub score: f64,
    pub peak_z: f64,
    pub offset_secs: f64,
    pub rate: f64,
    pub segmented: bool,
    pub cut_point_secs: Option<f64>,
    pub corrected: bool,
    pub segments: Vec<TimingSegment>,
    pub window_offsets: Vec<f64>,
    pub window_scores: Vec<f64>,
    pub summary: String,
}

// ---------------------------------------------------------------------------
// 1. Subtitle Interval Parsing & Style-Preserving Timestamp Shifting (SRT/ASS)
// ---------------------------------------------------------------------------

fn re_srt_timing() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^(\d{1,2}):(\d{2}):(\d{2})[,.](\d{1,3})\s*-->\s*(\d{1,2}):(\d{2}):(\d{2})[,.](\d{1,3})(.*)$",
        )
        .unwrap()
    })
}

fn re_ass_dialogue() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^(Dialogue:\s*[^,]+,)(\d+):(\d{2}):(\d{2})\.(\d{2}),(\d+):(\d{2}):(\d{2})\.(\d{2})(,.*)$",
        )
        .unwrap()
    })
}

fn re_ass_tags() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{[^}]*\}").unwrap())
}

fn parse_hms_ms(h: &str, m: &str, s: &str, frac: &str) -> f64 {
    let hh: f64 = h.parse().unwrap_or(0.0);
    let mm: f64 = m.parse().unwrap_or(0.0);
    let ss: f64 = s.parse().unwrap_or(0.0);
    let ms: f64 = match frac.len() {
        1 => frac.parse::<f64>().unwrap_or(0.0) * 100.0,
        2 => frac.parse::<f64>().unwrap_or(0.0) * 10.0,
        _ => frac[..3].parse::<f64>().unwrap_or(0.0),
    };
    hh * 3600.0 + mm * 60.0 + ss + ms / 1000.0
}

fn format_srt_ts(secs: f64) -> String {
    let total_ms = (secs.max(0.0) * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

fn format_ass_ts(secs: f64) -> String {
    let total_cs = (secs.max(0.0) * 100.0).round() as u64;
    let cs = total_cs % 100;
    let total_s = total_cs / 100;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

fn is_sdh_only_line(text: &str) -> bool {
    let mut cleaned = String::with_capacity(text.len());
    let mut in_brace = false;
    let mut in_angle = false;
    for ch in text.chars() {
        match ch {
            '{' => in_brace = true,
            '}' => in_brace = false,
            '<' => in_angle = true,
            '>' => in_angle = false,
            _ if !in_brace && !in_angle => cleaned.push(ch),
            _ => {}
        }
    }
    let s = cleaned.trim();
    if s.is_empty() {
        return true;
    }
    if s.contains('♪') || s.contains('♫') {
        return true;
    }
    (s.starts_with('[') && s.ends_with(']')) || (s.starts_with('(') && s.ends_with(')'))
}

/// Parses `.srt` or `.ass`/`.ssa` dialogue time intervals `(start_secs, end_secs)`.
/// Filters out comments, empty lines, pure SDH sound-effect annotations, and cues > 20 seconds.
pub fn parse_subtitle_intervals(text: &str) -> Vec<(f64, f64)> {
    let cleaned = text.trim_start_matches('\u{feff}');
    let mut intervals = Vec::new();
    let is_ass = cleaned.contains("[Events]") || cleaned.contains("Dialogue:");

    if is_ass {
        for line in cleaned.lines() {
            let trimmed = line.trim();
            let Some(caps) = re_ass_dialogue().captures(trimmed) else {
                continue;
            };
            let start = parse_hms_ms(&caps[2], &caps[3], &caps[4], &caps[5]);
            let end = parse_hms_ms(&caps[6], &caps[7], &caps[8], &caps[9]);
            let rest = &caps[10];
            // caps[10] starts with ",Style,Name,MarginL,MarginR,MarginV,Effect,Text" -> Text is field #7
            let text_part = rest.splitn(8, ',').nth(7).unwrap_or("");
            let plain = re_ass_tags().replace_all(text_part, "");
            if !is_sdh_only_line(&plain) && end > start && (end - start) <= 20.0 && start >= 0.0 {
                intervals.push((start, end));
            }
        }
    } else {
        let lines: Vec<&str> = cleaned.lines().collect();
        let mut i = 0;
        while i < lines.len() {
            let trimmed = lines[i].trim();
            if let Some(caps) = re_srt_timing().captures(trimmed) {
                let start = parse_hms_ms(&caps[1], &caps[2], &caps[3], &caps[4]);
                let end = parse_hms_ms(&caps[5], &caps[6], &caps[7], &caps[8]);
                let mut has_speech = false;
                i += 1;
                while i < lines.len() && !lines[i].trim().is_empty() {
                    if !is_sdh_only_line(lines[i]) {
                        has_speech = true;
                    }
                    i += 1;
                }
                if has_speech && end > start && (end - start) <= 20.0 && start >= 0.0 {
                    intervals.push((start, end));
                }
            } else {
                i += 1;
            }
        }
    }

    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    intervals
}

fn transform_timestamp_raw(t: f64, segments: &[TimingSegment]) -> f64 {
    for seg in segments {
        if t >= seg.start_secs && t < seg.end_secs {
            return t * seg.rate + seg.offset_secs;
        }
    }
    if let Some(last) = segments.last() {
        t * last.rate + last.offset_secs
    } else {
        t
    }
}

/// Applies global or piecewise `(rate, offset_secs)` timestamp transforms while preserving
/// 100% of ASS headers/styles/bilingual tags or SRT cue formatting.
/// Cues shifted completely before `0.0s` (`raw_end <= 0.0`) are dropped cleanly instead of
/// piling up at `00:00:00.00 -> 00:00:00.05`.
pub fn apply_timing_segments(text: &str, segments: &[TimingSegment]) -> String {
    if segments.is_empty() {
        return text.to_string();
    }
    let has_bom = text.starts_with('\u{feff}');
    let body = text.trim_start_matches('\u{feff}');
    let line_ending = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let is_ass = body.contains("[Events]") || body.contains("Dialogue:");

    let mut out = Vec::new();
    if is_ass {
        for line in body.lines() {
            if let Some(caps) = re_ass_dialogue().captures(line) {
                let start = parse_hms_ms(&caps[2], &caps[3], &caps[4], &caps[5]);
                let end = parse_hms_ms(&caps[6], &caps[7], &caps[8], &caps[9]);
                let raw_start = transform_timestamp_raw(start, segments);
                let raw_end = transform_timestamp_raw(end, segments);
                if raw_end <= 0.0 {
                    continue;
                }
                let new_start = raw_start.max(0.0);
                let new_end = raw_end.max(new_start + 0.05);
                out.push(format!(
                    "{}{},{}{}",
                    &caps[1],
                    format_ass_ts(new_start),
                    format_ass_ts(new_end),
                    &caps[10]
                ));
                continue;
            }
            out.push(line.to_string());
        }
    } else {
        let lines: Vec<&str> = body.lines().collect();
        let mut i = 0usize;
        while i < lines.len() {
            // Check whether current line (or next line after numeric SRT index) is a timing line
            let timing_here = re_srt_timing().captures(lines[i].trim());
            if timing_here.is_none()
                && lines[i].trim().chars().all(|c| c.is_ascii_digit())
                && !lines[i].trim().is_empty()
                && i + 1 < lines.len()
            {
                if let Some(caps) = re_srt_timing().captures(lines[i + 1].trim()) {
                    let start = parse_hms_ms(&caps[1], &caps[2], &caps[3], &caps[4]);
                    let end = parse_hms_ms(&caps[5], &caps[6], &caps[7], &caps[8]);
                    let raw_start = transform_timestamp_raw(start, segments);
                    let raw_end = transform_timestamp_raw(end, segments);
                    if raw_end <= 0.0 {
                        // Drop entire pre-zero SRT cue block
                        i += 2;
                        while i < lines.len() && !lines[i].trim().is_empty() {
                            i += 1;
                        }
                        if i < lines.len() && lines[i].trim().is_empty() {
                            i += 1;
                        }
                        continue;
                    }
                    let new_start = raw_start.max(0.0);
                    let new_end = raw_end.max(new_start + 0.05);
                    out.push(lines[i].to_string());
                    out.push(format!(
                        "{} --> {}{}",
                        format_srt_ts(new_start),
                        format_srt_ts(new_end),
                        &caps[9]
                    ));
                    i += 2;
                    continue;
                }
            }
            if let Some(caps) = timing_here {
                let start = parse_hms_ms(&caps[1], &caps[2], &caps[3], &caps[4]);
                let end = parse_hms_ms(&caps[5], &caps[6], &caps[7], &caps[8]);
                let raw_start = transform_timestamp_raw(start, segments);
                let raw_end = transform_timestamp_raw(end, segments);
                if raw_end <= 0.0 {
                    i += 1;
                    while i < lines.len() && !lines[i].trim().is_empty() {
                        i += 1;
                    }
                    if i < lines.len() && lines[i].trim().is_empty() {
                        i += 1;
                    }
                    continue;
                }
                let new_start = raw_start.max(0.0);
                let new_end = raw_end.max(new_start + 0.05);
                out.push(format!(
                    "{} --> {}{}",
                    format_srt_ts(new_start),
                    format_srt_ts(new_end),
                    &caps[9]
                ));
                i += 1;
                continue;
            }
            out.push(lines[i].to_string());
            i += 1;
        }
    }

    let joined = out.join(line_ending);
    if has_bom {
        format!("\u{feff}{joined}")
    } else {
        joined
    }
}

// ---------------------------------------------------------------------------
// 2. Pure-Rust Radix-2 FFT Normalized Cross-Correlation (O(N log N))
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Complex {
    re: f64,
    im: f64,
}

impl Complex {
    #[inline]
    fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }
    #[inline]
    fn add(self, o: Self) -> Self {
        Self::new(self.re + o.re, self.im + o.im)
    }
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self::new(self.re - o.re, self.im - o.im)
    }
    #[inline]
    fn mul(self, o: Self) -> Self {
        Self::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
}

fn fft_in_place(buf: &mut [Complex], invert: bool) {
    let n = buf.len();
    debug_assert!(n.is_power_of_two());

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            buf.swap(i, j);
        }
    }

    let mut len = 2;
    while len <= n {
        let angle = 2.0 * PI / (len as f64) * if invert { 1.0 } else { -1.0 };
        let wlen = Complex::new(angle.cos(), angle.sin());
        for i in (0..n).step_by(len) {
            let mut w = Complex::new(1.0, 0.0);
            for k in 0..(len / 2) {
                let u = buf[i + k];
                let v = buf[i + k + len / 2].mul(w);
                buf[i + k] = u.add(v);
                buf[i + k + len / 2] = u.sub(v);
                w = w.mul(wlen);
            }
        }
        len <<= 1;
    }

    if invert {
        let inv_n = 1.0 / (n as f64);
        for c in buf.iter_mut() {
            c.re *= inv_n;
            c.im *= inv_n;
        }
    }
}

/// Computes normalized Pearson cross-correlation between `audio` (length `n`) and every
/// length-`n` slice of `sub_window` (length `m >= n`), returning `m - n + 1` values in O(m log m).
pub fn fft_normalized_correlation(audio: &[f64], sub_window: &[f64]) -> Vec<f64> {
    let n = audio.len();
    let m = sub_window.len();
    if n == 0 || m < n {
        return vec![];
    }
    let out_len = m - n + 1;

    let audio_mean = audio.iter().sum::<f64>() / (n as f64);
    let mut centered = Vec::with_capacity(n);
    let mut audio_energy = 0.0f64;
    for &x in audio {
        let c = x - audio_mean;
        audio_energy += c * c;
        centered.push(c);
    }
    if audio_energy <= 1e-12 {
        return vec![0.0; out_len];
    }

    // FFT convolution: sum_i sub_window[k + i] * centered[i] == (sub_window * rev(centered))[k + n - 1]
    let fft_len = (m + n).next_power_of_two();
    let mut fa = vec![Complex::new(0.0, 0.0); fft_len];
    let mut fb = vec![Complex::new(0.0, 0.0); fft_len];
    for (i, &v) in sub_window.iter().enumerate() {
        fa[i].re = v;
    }
    for (i, &v) in centered.iter().rev().enumerate() {
        fb[i].re = v;
    }
    fft_in_place(&mut fa, false);
    fft_in_place(&mut fb, false);
    for i in 0..fft_len {
        fa[i] = fa[i].mul(fb[i]);
    }
    fft_in_place(&mut fa, true);

    // Prefix sums of sub_window and sub_window^2 for O(1) variance per lag
    let mut prefix_sum = vec![0.0f64; m + 1];
    let mut prefix_sq = vec![0.0f64; m + 1];
    for (i, &v) in sub_window.iter().enumerate() {
        prefix_sum[i + 1] = prefix_sum[i] + v;
        prefix_sq[i + 1] = prefix_sq[i] + v * v;
    }

    let nf = n as f64;
    let mut result = Vec::with_capacity(out_len);
    for k in 0..out_len {
        let sum = prefix_sum[k + n] - prefix_sum[k];
        let sq = prefix_sq[k + n] - prefix_sq[k];
        let var = (sq - (sum * sum) / nf).max(0.0);
        let denom = (audio_energy * var).sqrt();
        if denom > 1e-9 {
            let num = fa[k + n - 1].re;
            result.push((num / denom).clamp(-1.0, 1.0));
        } else {
            result.push(0.0);
        }
    }
    result
}

// ---------------------------------------------------------------------------
// 3. Pure-Rust Speech Activity Detection (200-3400Hz PCM -> 10Hz bins)
// ---------------------------------------------------------------------------

/// Converts 16kHz mono signed 16-bit PCM (already bandpass-filtered 200-3400Hz) into
/// 100 ms (10 Hz) speech activity bins in `[0.0, 1.0]` using adaptive noise-floor + ZCR VAD.
pub fn pcm_to_speech_activity(raw_s16le: &[u8], expected_secs: usize) -> Vec<f32> {
    let expected_samples = expected_secs * 16_000;
    let frame_samples = 320usize; // 20 ms at 16 kHz
    let total_frames = expected_samples / frame_samples; // 50 frames/sec
    let mut frame_db = Vec::with_capacity(total_frames);
    let mut frame_zcr = Vec::with_capacity(total_frames);

    for f in 0..total_frames {
        let start_byte = f * frame_samples * 2;
        let mut sq_sum = 0.0f64;
        let mut crossings = 0usize;
        let mut prev_sign = false;

        for s in 0..frame_samples {
            let idx = start_byte + s * 2;
            let sample = if idx + 1 < raw_s16le.len() {
                i16::from_le_bytes([raw_s16le[idx], raw_s16le[idx + 1]]) as f64 / 32768.0
            } else {
                0.0
            };
            sq_sum += sample * sample;
            let sign = sample >= 0.0;
            if s > 0 && sign != prev_sign {
                crossings += 1;
            }
            prev_sign = sign;
        }

        let rms = (sq_sum / (frame_samples as f64)).sqrt();
        let db = if rms > 1e-9 {
            20.0 * rms.log10()
        } else {
            -96.0
        };
        let zcr = crossings as f64 / (frame_samples as f64);
        frame_db.push(db);
        frame_zcr.push(zcr);
    }

    // Adaptive noise floor & speech peak for this window (robust against background music)
    let mut sorted_db: Vec<f64> = frame_db.iter().copied().filter(|d| *d > -90.0).collect();
    let threshold_db = if sorted_db.len() >= 20 {
        sorted_db.sort_by(|a, b| a.total_cmp(b));
        let p25 = sorted_db[sorted_db.len() * 25 / 100];
        let p90 = sorted_db[sorted_db.len() * 90 / 100];
        (p25 + 7.0).max(p90 - 16.0).max(-46.0)
    } else {
        -42.0
    };

    // Average 5 x 20ms frames into each 100ms (10Hz) bin
    let bins = total_frames / 5;
    let mut out = Vec::with_capacity(bins);
    for b in 0..bins {
        let mut hits = 0.0f32;
        for k in 0..5 {
            let fi = b * 5 + k;
            if frame_db[fi] >= threshold_db && frame_zcr[fi] >= 0.008 && frame_zcr[fi] <= 0.42 {
                hits += 1.0;
            }
        }
        out.push(hits / 5.0);
    }
    out
}

// ---------------------------------------------------------------------------
// 4. Parallel Video Reference Extraction (PGS Timestamps + 5.1 FC Audio VAD)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ProbeResult {
    #[serde(default)]
    format: ProbeFormat,
    #[serde(default)]
    streams: Vec<ProbeStream>,
}

#[derive(Debug, Default, Deserialize)]
struct ProbeFormat {
    duration: Option<String>,
    start_time: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProbeStream {
    index: usize,
    codec_type: Option<String>,
    codec_name: Option<String>,
    channels: Option<i64>,
    channel_layout: Option<String>,
    #[serde(default)]
    disposition: std::collections::HashMap<String, i64>,
    #[serde(default)]
    tags: std::collections::HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct PacketProbe {
    #[serde(default)]
    packets: Vec<RawPacket>,
}

#[derive(Debug, Deserialize)]
struct RawPacket {
    pts_time: Option<String>,
    duration_time: Option<String>,
    size: Option<String>,
}

fn run_command_with_timeout(mut cmd: Command, timeout: Duration) -> AppResult<Output> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Internal(format!("启动外部命令失败: {e}")))?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = stdout_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = stderr_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err(AppError::Upstream(format!(
                        "外部媒体命令执行超时（>{}s）",
                        timeout.as_secs()
                    )));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = out_handle.join();
                let _ = err_handle.join();
                return Err(AppError::Internal(format!("等待外部命令失败: {e}")));
            }
        }
    };

    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn ref_lock_slot(key: &str) -> &'static tokio::sync::Mutex<()> {
    static LOCKS: OnceLock<Vec<tokio::sync::Mutex<()>>> = OnceLock::new();
    let slots = LOCKS.get_or_init(|| (0..16).map(|_| tokio::sync::Mutex::new(())).collect());
    let mut h: usize = 0;
    for b in key.as_bytes() {
        h = h.wrapping_mul(31).wrapping_add(*b as usize);
    }
    &slots[h % slots.len()]
}

fn failure_cache() -> &'static Mutex<HashMap<String, (Instant, String)>> {
    static FAILURES: OnceLock<Mutex<HashMap<String, (Instant, String)>>> = OnceLock::new();
    FAILURES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn normalize_audio_lang_iso3(raw: &str) -> Option<&'static str> {
    let lower = raw.trim().to_ascii_lowercase();
    let code = lower.split(['-', '_']).next().unwrap_or("");
    match code {
        "en" | "eng" | "english" | "英语" | "英文" => Some("eng"),
        "ja" | "jpn" | "japanese" | "日语" | "日文" => Some("jpn"),
        "zh" | "zho" | "chi" | "cmn" | "chinese" | "国语" | "普通话" | "中文" => Some("zho"),
        "yue" | "cantonese" | "粤语" => Some("yue"),
        "ko" | "kor" | "korean" | "韩语" | "韩文" => Some("kor"),
        "fr" | "fra" | "fre" | "french" | "法语" => Some("fra"),
        "de" | "deu" | "ger" | "german" | "德语" => Some("deu"),
        "es" | "spa" | "spanish" | "西班牙语" => Some("spa"),
        "ru" | "rus" | "russian" | "俄语" => Some("rus"),
        "it" | "ita" | "italian" | "意大利语" => Some("ita"),
        "pt" | "por" | "portuguese" | "葡萄牙语" => Some("por"),
        _ => None,
    }
}

fn is_excluded_audio_title(title: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?i)\bcomment(?:ary|aries)?\b|\baudio[ -]*description\b|\bdescriptive[ -]*audio\b|\bdub(?:bed|bing)?\b|解说|解說|评论|評論|口述影像|视障|視障|描述音轨|描述音軌|配音|译制|譯製",
        )
        .unwrap()
    });
    re.is_match(title)
}

fn is_original_audio_title(title: &str) -> bool {
    static RE_ORIG: OnceLock<Regex> = OnceLock::new();
    static RE_NOT_ORIG: OnceLock<Regex> = OnceLock::new();
    let orig = RE_ORIG.get_or_init(|| Regex::new(r"(?i)\boriginal\b|\bnative\b|原声|原聲|原音").unwrap());
    let not_orig = RE_NOT_ORIG
        .get_or_init(|| Regex::new(r"(?i)\b(?:not|non)[ -]+original\b|非原声|非原聲|非原音").unwrap());
    orig.is_match(title) && !not_orig.is_match(title)
}

/// Selects the best original-dialogue audio track (ported from Bazarr `audio_reference.py`):
/// excludes commentary, visual-impaired audio description, and dubbed tracks, prioritizes
/// `original_lang` match -> explicit "original/原声" title -> default flag -> earliest index.
fn select_original_audio_stream(
    audio_streams: &[&ProbeStream],
    original_lang: Option<&str>,
) -> Option<(usize, bool)> {
    let wanted = original_lang.and_then(normalize_audio_lang_iso3);
    let eligible: Vec<(usize, &ProbeStream, Option<&'static str>, bool, bool)> = audio_streams
        .iter()
        .enumerate()
        .filter_map(|(audio_idx, s)| {
            let disp_excl = s.disposition.get("comment").copied().unwrap_or(0) != 0
                || s.disposition.get("visual_impaired").copied().unwrap_or(0) != 0
                || s.disposition.get("dub").copied().unwrap_or(0) != 0;
            let title = s.tags.get("title").map(String::as_str).unwrap_or("");
            if disp_excl || is_excluded_audio_title(title) {
                return None;
            }
            let lang = s
                .tags
                .get("language")
                .and_then(|v| normalize_audio_lang_iso3(v));
            let is_orig = is_original_audio_title(title);
            let is_def = s.disposition.get("default").copied().unwrap_or(0) != 0;
            Some((audio_idx, *s, lang, is_orig, is_def))
        })
        .collect();

    if eligible.is_empty() {
        return audio_streams.first().map(|s| (0, has_center_channel(s)));
    }

    if let Some(w) = wanted {
        let matching: Vec<_> = eligible
            .iter()
            .filter(|(_, _, lang, _, _)| {
                lang.is_some_and(|l| l == w || (w == "zho" && l == "yue"))
            })
            .collect();
        if let Some(best) = matching
            .into_iter()
            .min_by_key(|(idx, _, _, is_orig, is_def)| (!*is_orig, !*is_def, *idx))
        {
            return Some((best.0, has_center_channel(best.1)));
        }
    }

    let best = eligible
        .iter()
        .min_by_key(|(idx, _, _, is_orig, is_def)| (!*is_orig, !*is_def, *idx))
        .unwrap();
    Some((best.0, has_center_channel(best.1)))
}

fn has_center_channel(stream: &ProbeStream) -> bool {
    let layout = stream
        .channel_layout
        .as_deref()
        .unwrap_or("")
        .to_lowercase();
    if layout.contains("fc") || layout.starts_with("5.") || layout.starts_with("7.") || layout.starts_with("3.") {
        return true;
    }
    if layout.contains("stereo") || layout.contains("mono") || layout.contains("2.1") {
        return false;
    }
    stream.channels.unwrap_or(0) >= 5
}

fn is_excluded_bitmap_title(title: &str) -> bool {
    let t = title.to_lowercase();
    ["comment", "director", "forced", "signs", "songs", "karaoke", "解说", "评论", "强制"]
        .iter()
        .any(|kw| t.contains(kw))
}

fn bitmap_packets_to_window(
    packets: &[RawPacket],
    codec: &str,
    origin: f64,
    start_secs: f64,
    window_secs: f64,
) -> Vec<f32> {
    let mut items: Vec<(f64, Option<f64>, usize)> = packets
        .iter()
        .filter_map(|p| {
            let pts = p.pts_time.as_deref()?.parse::<f64>().ok()? - origin;
            if !pts.is_finite() || pts < 0.0 {
                return None;
            }
            let dur = p
                .duration_time
                .as_deref()
                .and_then(|d| d.parse::<f64>().ok())
                .filter(|d| d.is_finite() && *d > 0.0);
            let size = p
                .size
                .as_deref()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            Some((pts, dur, size))
        })
        .collect();
    items.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut intervals = Vec::new();
    if codec == "hdmv_pgs_subtitle" {
        let mut current_start: Option<f64> = None;
        for (pts, _, size) in items {
            if size > 100 {
                if let Some(cs) = current_start {
                    if pts > cs && (pts - cs) <= 20.0 {
                        intervals.push((cs, pts));
                    }
                }
                current_start = Some(pts);
            } else if let Some(cs) = current_start.take() {
                if pts > cs && (pts - cs) <= 20.0 {
                    intervals.push((cs, pts));
                }
            }
        }
    } else {
        for (pts, dur, _) in items {
            if let Some(d) = dur {
                if d > 0.0 && d <= 20.0 {
                    intervals.push((pts, pts + d));
                }
            }
        }
    }

    let width = (window_secs.round() as usize) * HZ;
    let mut window = vec![0.0f32; width];
    for (l, r) in intervals {
        let li = ((l - start_secs) * (HZ as f64)).round() as isize;
        let ri = ((r - start_secs) * (HZ as f64)).round() as isize;
        let lo = li.clamp(0, width as isize) as usize;
        let hi = ri.clamp(0, width as isize) as usize;
        for slot in &mut window[lo..hi] {
            *slot = 1.0;
        }
    }
    window
}

fn cache_key_for_video(video_path: &Path) -> String {
    let (size, mtime) = std::fs::metadata(video_path)
        .map(|m| {
            let secs = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            (m.len(), secs)
        })
        .unwrap_or((0, 0));

    // Deterministic FNV-1a 64-bit hash of path + size + mtime + version
    let raw = format!("{CACHE_VERSION}|{}|{size}|{mtime}", video_path.display());
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in raw.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("ref_{hash:016x}.json")
}

fn is_window_informative(w: &[f32]) -> bool {
    if w.is_empty() {
        return false;
    }
    let mean = w.iter().map(|&v| v as f64).sum::<f64>() / (w.len() as f64);
    let var = w
        .iter()
        .map(|&v| {
            let d = (v as f64) - mean;
            d * d
        })
        .sum::<f64>()
        / (w.len() as f64);
    mean > 0.04 && mean < 0.92 && var.sqrt() > 0.10
}

fn extract_single_bitmap_window_sync(
    video_path: &Path,
    stream_index: usize,
    codec: &str,
    origin: f64,
    start_secs: f64,
    window_secs: f64,
) -> AppResult<Vec<f32>> {
    let begin = (origin + (start_secs - 15.0).max(0.0)).max(0.0);
    let end = origin + start_secs + window_secs + 15.0;
    let interval_arg = format!("{begin:.3}%{end:.3}");
    let mut cmd = Command::new(crate::config::ffprobe_bin());
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        &stream_index.to_string(),
        "-read_intervals",
        &interval_arg,
        "-show_entries",
        "packet=pts_time,duration_time,size",
        "-of",
        "json",
    ])
    .arg(video_path);
    let out = run_command_with_timeout(cmd, Duration::from_secs(25))
        .map_err(|e| AppError::Internal(format!("ffprobe PGS 抽样失败: {e}")))?;

    if !out.status.success() {
        return Err(AppError::Internal("ffprobe PGS 抽样返回错误".into()));
    }
    let parsed: PacketProbe = serde_json::from_slice(&out.stdout)?;
    Ok(bitmap_packets_to_window(
        &parsed.packets,
        codec,
        origin,
        start_secs,
        window_secs,
    ))
}

fn extract_single_audio_window_sync(
    video_path: &Path,
    audio_index: usize,
    use_center: bool,
    start_secs: f64,
    window_secs: usize,
) -> AppResult<Vec<f32>> {
    let run_ffmpeg = |filter: &str, force_mono: bool| -> AppResult<Vec<u8>> {
        let mut cmd = Command::new(crate::config::ffmpeg_bin());
        cmd.args([
            "-nostdin",
            "-v",
            "error",
            "-ss",
            &format!("{start_secs:.1}"),
            "-i",
        ])
        .arg(video_path)
        .args([
            "-map",
            &format!("0:a:{audio_index}"),
            "-t",
            &window_secs.to_string(),
            "-vn",
            "-af",
            filter,
        ]);
        if force_mono {
            cmd.args(["-ac", "1"]);
        }
        cmd.args(["-ar", "16000", "-f", "s16le", "-c:a", "pcm_s16le", "pipe:1"]);

        let out = run_command_with_timeout(cmd, Duration::from_secs(FFMPEG_TIMEOUT_SECS))
            .map_err(|e| AppError::Internal(format!("ffmpeg 音频抽样失败: {e}")))?;
        if !out.status.success() || out.stdout.len() < window_secs * 16_000 {
            return Err(AppError::Internal("ffmpeg 音频抽样数据不足".into()));
        }
        Ok(out.stdout)
    };

    let pcm = if use_center {
        run_ffmpeg(CENTER_AUDIO_FILTER, false)
            .or_else(|_| run_ffmpeg(MONO_SPEECH_FILTER, true))?
    } else {
        run_ffmpeg(MONO_SPEECH_FILTER, true)?
    };
    Ok(pcm_to_speech_activity(&pcm, window_secs))
}

/// Extracts or loads the cached multi-window reference timeline for `video_path`
/// using up to 4 concurrent `ffprobe`/`ffmpeg` workers (NAS-friendly parallelism),
/// with 16-slot per-video locking, 300s failure backoff, and 512-entry LRU disk eviction.
pub async fn extract_or_load_reference(
    video_path: &Path,
    cache_dir: &Path,
) -> AppResult<TimingReference> {
    extract_or_load_reference_with_lang(video_path, cache_dir, None).await
}

pub async fn extract_or_load_reference_with_lang(
    video_path: &Path,
    cache_dir: &Path,
    original_lang: Option<&str>,
) -> AppResult<TimingReference> {
    let cache_key = cache_key_for_video(video_path);
    let cache_path = cache_dir.join(&cache_key);

    // Check failure backoff first to avoid repeatedly stalling on broken media files
    if let Ok(mut guard) = failure_cache().lock() {
        if let Some((at, msg)) = guard.get(&cache_key) {
            if at.elapsed() < Duration::from_secs(FAILURE_BACKOFF_SECS) {
                return Err(AppError::BadRequest(msg.clone()));
            }
            guard.remove(&cache_key);
        }
    }

    let _slot_guard = ref_lock_slot(&cache_key).lock().await;

    if let Ok(raw) = std::fs::read_to_string(&cache_path) {
        if let Ok(saved) = serde_json::from_str::<TimingReference>(&raw) {
            if saved.version == CACHE_VERSION && !saved.windows.is_empty() {
                return Ok(saved);
            }
        }
    }

    let res = extract_reference_uncached(video_path, original_lang).await;
    match res {
        Ok(reference) => {
            save_reference_cache(&cache_path, &reference);
            Ok(reference)
        }
        Err(err) => {
            if let Ok(mut guard) = failure_cache().lock() {
                guard.insert(cache_key, (Instant::now(), err.to_string()));
            }
            Err(err)
        }
    }
}

async fn extract_reference_uncached(
    video_path: &Path,
    original_lang: Option<&str>,
) -> AppResult<TimingReference> {
    let video_owned = video_path.to_path_buf();
    let probe: ProbeResult = tokio::task::spawn_blocking(move || -> AppResult<ProbeResult> {
        let mut cmd = Command::new(crate::config::ffprobe_bin());
        cmd.args([
            "-v",
            "error",
            "-show_entries",
            "format=duration,start_time:stream=index,codec_type,codec_name,channels,channel_layout:stream_disposition=default,comment,forced,hearing_impaired,visual_impaired,dub:stream_tags=language,title",
            "-of",
            "json",
        ])
        .arg(&video_owned);
        let out = run_command_with_timeout(cmd, Duration::from_secs(FFPROBE_TIMEOUT_SECS))
            .map_err(|e| AppError::Internal(format!("ffprobe 检测视频信息失败: {e}")))?;
        if !out.status.success() {
            return Err(AppError::Internal("ffprobe 无法读取视频元信息".into()));
        }
        Ok(serde_json::from_slice(&out.stdout)?)
    })
    .await
    .map_err(|e| AppError::Internal(format!("ffprobe 线程异常: {e}")))??;

    let duration_secs = probe
        .format
        .duration
        .as_deref()
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 600.0 && *d <= 18_000.0)
        .ok_or_else(|| {
            AppError::BadRequest("视频时长超出时间轴校验范围（需在 10 分钟至 5 小时之间）".into())
        })?;
    let format_start_time = probe
        .format
        .start_time
        .as_deref()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| s.is_finite())
        .unwrap_or(0.0);

    let file_size_bytes = std::fs::metadata(video_path).map(|m| m.len()).unwrap_or(0);
    let is_large_remux = file_size_bytes >= 15 * 1024 * 1024 * 1024; // >= 15 GB 4K Remux

    let (window_secs, fractions) = if is_large_remux && duration_secs >= 2400.0 {
        (90.0, FRACTIONS_REMUX)
    } else if duration_secs >= 2400.0 {
        (120.0, FRACTIONS_LONG)
    } else {
        (120.0, FRACTIONS_SHORT)
    };
    let starts: Vec<f64> = fractions
        .iter()
        .map(|f| (((duration_secs - window_secs).max(0.0)) * f * 10.0).round() / 10.0)
        .collect();

    // Pick best original-dialogue audio track (avoiding commentary, dub, visual-impaired)
    let audio_streams: Vec<&ProbeStream> = probe
        .streams
        .iter()
        .filter(|s| s.codec_type.as_deref() == Some("audio"))
        .collect();
    let (audio_idx, use_center) =
        select_original_audio_stream(&audio_streams, original_lang).unwrap_or((0, false));

    // Identify best embedded text subtitle stream & bitmap (PGS/VobSub) stream up front so cascade fallback always knows them
    let best_text_stream = probe
        .streams
        .iter()
        .filter(|s| s.codec_type.as_deref() == Some("subtitle"))
        .filter(|s| {
            matches!(
                s.codec_name.as_deref().unwrap_or(""),
                "ass" | "ssa" | "subrip" | "srt" | "webvtt" | "mov_text"
            )
        })
        .filter(|s| {
            if s.disposition.get("forced").copied().unwrap_or(0) != 0
                || s.disposition.get("comment").copied().unwrap_or(0) != 0
            {
                return false;
            }
            let title = s
                .tags
                .get("title")
                .map(|v| v.to_lowercase())
                .unwrap_or_default();
            !(title.contains("forced")
                || title.contains("signs")
                || title.contains("songs")
                || title.contains("commentary")
                || title.contains("karaoke"))
        })
        .max_by_key(|s| {
            let lang = s
                .tags
                .get("language")
                .and_then(|v| normalize_audio_lang_iso3(v))
                .unwrap_or("");
            let lang_score = if lang == "eng" {
                30i64
            } else if original_lang
                .and_then(normalize_audio_lang_iso3)
                .is_some_and(|w| w == lang)
            {
                28
            } else if lang == "jpn" {
                25
            } else if lang == "zho" {
                20
            } else {
                15
            };
            let is_default = s.disposition.get("default").copied().unwrap_or(0);
            (lang_score, is_default, -(s.index as i64))
        });
    let embedded_text_stream_index = best_text_stream.map(|s| s.index);

    let bitmap_stream = probe
        .streams
        .iter()
        .filter(|s| {
            s.codec_type.as_deref() == Some("subtitle")
                && matches!(
                    s.codec_name.as_deref().unwrap_or(""),
                    "hdmv_pgs_subtitle" | "dvd_subtitle"
                )
                && s.disposition.get("forced").copied().unwrap_or(0) == 0
                && s.disposition.get("comment").copied().unwrap_or(0) == 0
                && !is_excluded_bitmap_title(
                    s.tags.get("title").map(String::as_str).unwrap_or(""),
                )
        })
        .min_by_key(|s| {
            let sdh = s.disposition.get("hearing_impaired").copied().unwrap_or(0);
            let lang = s
                .tags
                .get("language")
                .and_then(|v| normalize_audio_lang_iso3(v));
            let pref_rank = if original_lang
                .and_then(normalize_audio_lang_iso3)
                .is_some_and(|w| lang == Some(w))
            {
                0
            } else if lang == Some("eng") {
                1
            } else {
                2
            };
            (pref_rank, sdh, s.index)
        });
    let fallback_bitmap_stream_index = bitmap_stream.map(|s| s.index);
    let fallback_bitmap_codec = bitmap_stream.and_then(|s| s.codec_name.clone());

    let sem = Arc::new(Semaphore::new(4));

    // Priority 0: Embedded text subtitle track (ASS/SRT) as a zero-noise ground-truth
    // timeline reference for non-Remux files (< 15 GB).
    if !is_large_remux {
        if let Some(sub_stream) = best_text_stream {
            let vpath = video_path.to_path_buf();
            let s_idx = sub_stream.index;
            let starts_c = starts.clone();
            let extracted_wins = tokio::task::spawn_blocking(move || -> Option<Vec<Vec<f32>>> {
                let mut cmd = Command::new(crate::config::ffmpeg_bin());
                cmd.args(["-nostdin", "-v", "error", "-i"])
                    .arg(&vpath)
                    .args([
                        "-vn",
                        "-an",
                        "-dn",
                        "-map",
                        &format!("0:{s_idx}"),
                        "-f",
                        "ass",
                        "pipe:1",
                    ]);
                let out = run_command_with_timeout(cmd, Duration::from_secs(FFMPEG_TIMEOUT_SECS)).ok()?;
                if !out.status.success() {
                    return None;
                }
                let text = crate::engine::ass_cleaner::decode_subtitle_bytes(&out.stdout);
                let intervals = parse_subtitle_intervals(&text);
                if intervals.len() < 40 {
                    return None;
                }
                let width = (window_secs.round() as usize) * HZ;
                let mut wins = Vec::with_capacity(starts_c.len());
                for &st in &starts_c {
                    let mut win = vec![0.0f32; width];
                    for &(l, r) in &intervals {
                        let li = ((l - st) * (HZ as f64)).round() as isize;
                        let ri = ((r - st) * (HZ as f64)).round() as isize;
                        let lo = li.clamp(0, width as isize) as usize;
                        let hi = ri.clamp(0, width as isize) as usize;
                        for slot in &mut win[lo..hi] {
                            *slot = 1.0;
                        }
                    }
                    wins.push(win);
                }
                Some(wins)
            })
            .await
            .ok()
            .flatten();

            if let Some(windows) = extracted_wins {
                let informative = windows.iter().filter(|w| is_window_informative(w)).count();
                if informative >= 3 {
                    return Ok(TimingReference {
                        version: CACHE_VERSION,
                        source: "embedded_text_sub".to_string(),
                        duration_secs,
                        window_secs,
                        hz: HZ,
                        audio_stream_index: audio_idx,
                        use_center_channel: use_center,
                        bitmap_stream_index: None,
                        bitmap_codec: None,
                        embedded_text_stream_index,
                        fallback_bitmap_stream_index,
                        fallback_bitmap_codec,
                        format_start_time,
                        starts,
                        windows,
                    });
                }
            }
        }
    }

    // Priority 1: Parallel 5.1 center-channel / mono speech VAD via fast `ffmpeg -ss` keyframe seek
    if !audio_streams.is_empty() {
        let mut handles = Vec::with_capacity(starts.len());
        let win_usize = window_secs.round() as usize;
        for &st in &starts {
            let sem_c = sem.clone();
            let vpath = video_path.to_path_buf();
            handles.push(tokio::spawn(async move {
                let _permit = sem_c.acquire().await.ok()?;
                tokio::task::spawn_blocking(move || {
                    extract_single_audio_window_sync(&vpath, audio_idx, use_center, st, win_usize)
                })
                .await
                .ok()?
                .ok()
            }));
        }

        let mut windows = Vec::with_capacity(starts.len());
        let mut ok_all = true;
        for h in handles {
            match h.await {
                Ok(Some(w)) => windows.push(w),
                _ => {
                    ok_all = false;
                    break;
                }
            }
        }

        let informative = windows.iter().filter(|w| is_window_informative(w)).count();
        if ok_all && informative >= 3 {
            return Ok(TimingReference {
                version: CACHE_VERSION,
                source: if use_center {
                    "audio_vad_5_1_fc".to_string()
                } else {
                    "audio_vad_mono".to_string()
                },
                duration_secs,
                window_secs,
                hz: HZ,
                audio_stream_index: audio_idx,
                use_center_channel: use_center,
                bitmap_stream_index: None,
                bitmap_codec: None,
                embedded_text_stream_index,
                fallback_bitmap_stream_index,
                fallback_bitmap_codec,
                format_start_time,
                starts,
                windows,
            });
        }
    }

    // Priority 2: Fallback to embedded bitmap subtitle (PGS/VobSub) packet timestamps
    if let (Some(bm_index), Some(bm_codec)) =
        (fallback_bitmap_stream_index, fallback_bitmap_codec.clone())
    {
        let windows = extract_bitmap_windows_parallel(
            video_path,
            bm_index,
            &bm_codec,
            format_start_time,
            &starts,
            window_secs,
        )
        .await?;

        return Ok(TimingReference {
            version: CACHE_VERSION,
            source: "embedded_pgs".to_string(),
            duration_secs,
            window_secs,
            hz: HZ,
            audio_stream_index: audio_idx,
            use_center_channel: use_center,
            bitmap_stream_index: Some(bm_index),
            bitmap_codec: Some(bm_codec),
            embedded_text_stream_index,
            fallback_bitmap_stream_index,
            fallback_bitmap_codec,
            format_start_time,
            starts,
            windows,
        });
    }

    Err(AppError::BadRequest(
        "无法从视频音轨或内封字幕轨提取有效参考时间轴".into(),
    ))
}

async fn extract_bitmap_windows_parallel(
    video_path: &Path,
    bm_index: usize,
    bm_codec: &str,
    format_start_time: f64,
    starts: &[f64],
    window_secs: f64,
) -> AppResult<Vec<Vec<f32>>> {
    let sem = Arc::new(Semaphore::new(4));
    let mut handles = Vec::with_capacity(starts.len());
    for &st in starts {
        let sem_c = sem.clone();
        let vpath = video_path.to_path_buf();
        let codec_c = bm_codec.to_string();
        handles.push(tokio::spawn(async move {
            let _permit = sem_c.acquire().await.ok()?;
            tokio::task::spawn_blocking(move || {
                extract_single_bitmap_window_sync(
                    &vpath,
                    bm_index,
                    &codec_c,
                    format_start_time,
                    st,
                    window_secs,
                )
            })
            .await
            .ok()?
            .ok()
        }));
    }

    let mut windows = Vec::with_capacity(starts.len());
    for h in handles {
        let w = h
            .await
            .map_err(|e| AppError::Internal(format!("并发 PGS 抽样异常: {e}")))?
            .ok_or_else(|| AppError::Internal("PGS 字幕抽样失败".into()))?;
        windows.push(w);
    }
    Ok(windows)
}

fn save_reference_cache(cache_path: &Path, reference: &TimingReference) {
    if let Some(parent) = cache_path.parent() {
        let _ = std::fs::create_dir_all(parent);
        // Evict oldest cache entries beyond MAX_CACHE_ENTRIES (512)
        if let Ok(entries) = std::fs::read_dir(parent) {
            let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    let name = p.file_name()?.to_str()?;
                    if name.starts_with("ref_") && name.ends_with(".json") {
                        let mtime = e.metadata().ok()?.modified().ok()?;
                        Some((mtime, p))
                    } else {
                        None
                    }
                })
                .collect();
            if files.len() >= MAX_CACHE_ENTRIES {
                files.sort_by_key(|(mt, _)| *mt);
                let to_remove = files.len().saturating_sub(MAX_CACHE_ENTRIES - 1);
                for (_, old_path) in files.into_iter().take(to_remove) {
                    let _ = std::fs::remove_file(old_path);
                }
            }
        }
    }
    if let Ok(json) = serde_json::to_string(reference) {
        let tmp_name = format!(
            ".{}.tmp.{}",
            cache_path.file_name().and_then(|n| n.to_str()).unwrap_or("ref"),
            uuid::Uuid::new_v4().simple()
        );
        let tmp = cache_path.with_file_name(tmp_name);
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, cache_path);
        }
    }
}

// ---------------------------------------------------------------------------
// 5. Core Evaluation, Global Rate/Offset Search & Piecewise Step-Jump Alignment
// ---------------------------------------------------------------------------

fn build_subtitle_timeline(intervals: &[(f64, f64)], rate: f64, total_bins: usize) -> Vec<f64> {
    let mut diff = vec![0i32; total_bins + 2];
    for &(l, r) in intervals {
        let li = ((l * rate * (HZ as f64)).round() as isize).clamp(0, total_bins as isize) as usize;
        let ri = ((r * rate * (HZ as f64)).round() as isize).clamp(0, total_bins as isize) as usize;
        if ri > li {
            diff[li] += 1;
            diff[ri] -= 1;
        }
    }
    let mut timeline = Vec::with_capacity(total_bins);
    let mut acc = 0i32;
    for &d in &diff[..total_bins] {
        acc += d;
        timeline.push(if acc > 0 { 1.0 } else { 0.0 });
    }
    timeline
}

fn extract_sub_window(timeline: &[f64], start_secs: f64, audio_len: usize, max_lag_bins: usize) -> Vec<f64> {
    let first = ((start_secs - MAX_OFFSET_SECS) * (HZ as f64)).round() as isize;
    let total = audio_len + 2 * max_lag_bins;
    let mut out = vec![0.0f64; total];
    let tlen = timeline.len() as isize;
    for (i, slot) in out.iter_mut().enumerate() {
        let idx = first + (i as isize);
        if idx >= 0 && idx < tlen {
            *slot = timeline[idx as usize];
        }
    }
    out
}

#[derive(Debug, Clone)]
struct RateEval {
    rate: f64,
    score: f64,
    peak_z: f64,
    offset_secs: f64,
    accepted: bool,
    window_offsets: Vec<f64>,
    window_scores: Vec<f64>,
    window_zs: Vec<f64>,
    valid_starts: Vec<f64>,
}

fn evaluate_rate(
    reference: &TimingReference,
    intervals: &[(f64, f64)],
    rate: f64,
    zero_offset_only: bool,
) -> Option<RateEval> {
    let valid_indices: Vec<usize> = reference
        .windows
        .iter()
        .enumerate()
        .filter(|(_, w)| is_window_informative(w))
        .map(|(i, _)| i)
        .collect();
    if valid_indices.len() < 3 {
        return None;
    }

    let max_lag_bins = (MAX_OFFSET_SECS * (HZ as f64)).round() as usize;
    let num_lags = 2 * max_lag_bins + 1;
    // offset[k] = MAX_OFFSET_SECS - k / HZ  (positive offset means subtitle needs +offset_secs shift)
    let offsets: Vec<f64> = (0..num_lags)
        .map(|k| MAX_OFFSET_SECS - (k as f64) / (HZ as f64))
        .collect();

    let total_bins =
        ((reference.duration_secs + MAX_OFFSET_SECS + reference.window_secs).ceil() as usize) * HZ
            + 4;
    let timeline = build_subtitle_timeline(intervals, rate, total_bins);

    let mut rows: Vec<Vec<f64>> = Vec::with_capacity(valid_indices.len());
    let mut valid_starts = Vec::with_capacity(valid_indices.len());
    for &idx in &valid_indices {
        let audio: Vec<f64> = reference.windows[idx].iter().map(|&v| v as f64).collect();
        let sub_win = extract_sub_window(&timeline, reference.starts[idx], audio.len(), max_lag_bins);
        rows.push(fft_normalized_correlation(&audio, &sub_win));
        valid_starts.push(reference.starts[idx]);
    }

    let wcount = rows.len() as f64;
    let mut combined = vec![0.0f64; num_lags];
    for row in &rows {
        for (k, &v) in row.iter().enumerate() {
            combined[k] += v / wcount;
        }
    }

    let best_k = if zero_offset_only {
        max_lag_bins
    } else {
        combined
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(k, _)| k)
            .unwrap_or(max_lag_bins)
    };
    let best_offset = offsets[best_k];
    let best_score = combined[best_k];

    let bg: Vec<f64> = combined
        .iter()
        .enumerate()
        .filter(|(k, _)| (offsets[*k] - best_offset).abs() > 10.0)
        .map(|(_, &v)| v)
        .collect();
    let bg_mean = bg.iter().sum::<f64>() / (bg.len().max(1) as f64);
    let bg_std = (bg
        .iter()
        .map(|&v| (v - bg_mean) * (v - bg_mean))
        .sum::<f64>()
        / (bg.len().max(1) as f64))
        .sqrt()
        .max(0.001);
    let peak_z = (best_score - bg_mean) / bg_std;

    let mut window_offsets = Vec::with_capacity(rows.len());
    let mut window_scores = Vec::with_capacity(rows.len());
    let mut window_zs = Vec::with_capacity(rows.len());
    let mut supported = Vec::with_capacity(rows.len());
    let mut tight_supported = Vec::with_capacity(rows.len());
    let mut conflicting = Vec::with_capacity(rows.len());

    for row in &rows {
        let (local_k, &local_peak) = row
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap_or((max_lag_bins, &0.0));
        let local_offset = offsets[local_k];
        let w_score = row[best_k];

        let far: Vec<f64> = row
            .iter()
            .enumerate()
            .filter(|(k, _)| (offsets[*k] - best_offset).abs() > 3.0)
            .map(|(_, &v)| v)
            .collect();
        let far_mean = far.iter().sum::<f64>() / (far.len().max(1) as f64);
        let far_std = (far
            .iter()
            .map(|&v| (v - far_mean) * (v - far_mean))
            .sum::<f64>()
            / (far.len().max(1) as f64))
            .sqrt()
            .max(0.001);
        let far_max = far.iter().copied().fold(f64::NEG_INFINITY, f64::max);

        let near_score = row
            .iter()
            .enumerate()
            .filter(|(k, _)| (offsets[*k] - best_offset).abs() <= 1.5)
            .map(|(_, &v)| v)
            .fold(w_score, f64::max);

        let local_bg: Vec<f64> = row
            .iter()
            .enumerate()
            .filter(|(k, _)| (offsets[*k] - local_offset).abs() > 10.0)
            .map(|(_, &v)| v)
            .collect();
        let lbg_mean = local_bg.iter().sum::<f64>() / (local_bg.len().max(1) as f64);
        let lbg_std = (local_bg
            .iter()
            .map(|&v| (v - lbg_mean) * (v - lbg_mean))
            .sum::<f64>()
            / (local_bg.len().max(1) as f64))
            .sqrt()
            .max(0.001);
        let local_z = (local_peak - lbg_mean) / lbg_std;

        let near_z = (near_score - far_mean) / far_std;
        let far_z = (far_max - far_mean) / far_std;

        let strict_ok = w_score >= 0.15 && (local_offset - best_offset).abs() <= 1.5;
        let tight_ok = w_score >= 0.20 && (local_offset - best_offset).abs() <= 1.5;
        let strong_at_global = w_score >= 0.25 && near_z >= 1.8;
        let local_peak_ok = w_score >= 0.18 && near_z >= 2.5 && near_score >= far_max - 0.08;
        let ok = strict_ok || strong_at_global || local_peak_ok;
        supported.push(ok);
        tight_supported.push(tight_ok);
        conflicting.push(!ok && far_max >= 0.35 && far_z >= 4.5);

        window_offsets.push((local_offset * 10.0).round() / 10.0);
        window_scores.push((w_score * 1000.0).round() / 1000.0);
        window_zs.push((local_z * 10.0).round() / 10.0);
    }

    let strong_peak = best_score >= 0.18 && peak_z >= 5.0;
    let strong_corr = best_score >= 0.25 && peak_z >= 4.0;
    let all_supported = supported.iter().all(|&b| b);
    let supported_count = supported.iter().filter(|&&b| b).count();
    let supported_mean = window_scores
        .iter()
        .zip(&supported)
        .filter(|(_, &ok)| ok)
        .map(|(&s, _)| s)
        .sum::<f64>()
        / (supported_count.max(1) as f64);
    let interior_outlier_ok = supported.len() >= 4
        && supported_count == supported.len() - 1
        && *supported.first().unwrap_or(&false)
        && *supported.last().unwrap_or(&false)
        && !conflicting.iter().any(|&c| c)
        && window_scores
            .iter()
            .zip(&supported)
            .filter(|(_, &ok)| ok)
            .all(|(&s, _)| s >= 0.18)
        && supported_mean >= 0.25;
    let has_conflict = conflicting.iter().any(|&c| c);
    let tight_count = tight_supported.iter().filter(|&&b| b).count();
    let tight_mean = window_scores
        .iter()
        .zip(&tight_supported)
        .filter(|(_, &ok)| ok)
        .map(|(&s, _)| s)
        .sum::<f64>()
        / (tight_count.max(1) as f64);

    // Handles quiet dramas, moody thrillers, and 24-minute anime episodes (3-4 dialogue windows + OP/ED edges)
    // where 1-2 windows overlap music/silence while >=2/3 of windows lock tightly with zero conflict.
    let majority_strong_ok = supported.len() >= 3
        && supported_count * 3 >= supported.len() * 2
        && !has_conflict
        && ((best_score >= 0.25 && peak_z >= 4.5 && supported_mean >= 0.26)
            || (best_score >= 0.20 && peak_z >= 5.5 && supported_mean >= 0.22));
    // Near-zero-offset exact match: avoids multiple-testing penalty across ±120s when the subtitle
    // is already natively synced (|offset| <= 1.5s) with solid correlation and zero conflicting windows.
    // Also handles moody/BGM-heavy anime episodes (e.g. horror/orchestral OSTs where Z dips to 2.4-3.1)
    // provided >=2 independent windows individually peak within ±2.0s of the near-zero offset.
    let tight_near_zero_windows = window_offsets
        .iter()
        .zip(&window_scores)
        .filter(|(&wo, &ws)| ws >= 0.16 && (wo - best_offset).abs() <= 2.0)
        .count();
    let near_zero_sync_ok = best_offset.abs() <= 1.5
        && supported_count >= 2
        && supported_count * 3 >= supported.len() * 2
        && !has_conflict
        && ((best_score >= 0.24 && peak_z >= 3.2)
            || (best_score >= 0.23 && peak_z >= 2.4 && tight_near_zero_windows >= 2));
    // Independent argmax consensus cluster for 2.0 stereo mixes with loud music/ambience windows:
    // the probability that >=3 independent windows all peak within ±1.5s across a 240s range with
    // strong correlation and zero conflicting windows is < 10^-6.
    let consensus_cluster_ok = !has_conflict
        && ((tight_count >= 3 && tight_mean >= 0.28 && peak_z >= 4.0)
            || (supported.len() <= 4
                && tight_count >= 2
                && best_offset.abs() <= 2.0
                && tight_mean >= 0.24
                && peak_z >= 3.2));

    let accepted = ((strong_peak || strong_corr)
        && (all_supported || interior_outlier_ok || majority_strong_ok))
        || near_zero_sync_ok
        || consensus_cluster_ok;

    Some(RateEval {
        rate,
        score: (best_score * 1000.0).round() / 1000.0,
        peak_z: (peak_z * 10.0).round() / 10.0,
        offset_secs: (best_offset * 10.0).round() / 10.0,
        accepted,
        window_offsets,
        window_scores,
        window_zs,
        valid_starts,
    })
}

fn median_f64(vals: &[f64]) -> f64 {
    let mut s = vals.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    if s.is_empty() {
        return 0.0;
    }
    let mid = s.len() / 2;
    if s.len() % 2 == 1 {
        s[mid]
    } else {
        (s[mid - 1] + s[mid]) / 2.0
    }
}

/// Detects a clean single step-jump between front and back halves of the movie/episode
/// (e.g. theatrical vs extended cut, extra recap, or mid-episode ad break).
/// Returns `(left_offset, right_offset, bracket_lo_secs, bracket_hi_secs)`.
fn detect_single_step_jump(eval: &RateEval, window_secs: f64) -> Option<(f64, f64, f64, f64)> {
    // Keep only windows with strong independent local peaks
    let strong: Vec<(f64, f64)> = eval
        .valid_starts
        .iter()
        .zip(&eval.window_offsets)
        .zip(&eval.window_zs)
        .filter(|((_, _), &z)| z >= 3.8)
        .map(|((&st, &off), _)| (st, off))
        .collect();

    if strong.len() < 4 {
        return None;
    }

    for split in 2..=(strong.len() - 2) {
        let left_offs: Vec<f64> = strong[..split].iter().map(|(_, o)| *o).collect();
        let right_offs: Vec<f64> = strong[split..].iter().map(|(_, o)| *o).collect();
        let left_med = median_f64(&left_offs);
        let right_med = median_f64(&right_offs);

        if (right_med - left_med).abs() < 2.0 {
            continue;
        }
        let left_tight = left_offs.iter().all(|o| (*o - left_med).abs() <= 1.5);
        let right_tight = right_offs.iter().all(|o| (*o - right_med).abs() <= 1.5);
        if left_tight && right_tight {
            let lo = strong[split - 1].0 + window_secs * 0.5;
            let hi = strong[split].0 + window_secs * 0.5;
            return Some((left_med, right_med, lo, hi));
        }
    }
    None
}

/// Finds the midpoint of the longest subtitle-free silent gap (`>= min_gap_secs`) inside
/// `[sub_lo, sub_hi]` in **subtitle coordinates** so a piecewise cut never splits mid-sentence.
fn snap_cut_to_silent_gap(
    intervals: &[(f64, f64)],
    sub_lo: f64,
    sub_hi: f64,
    min_gap_secs: f64,
) -> Option<f64> {
    let search_lo = (sub_lo - 15.0).max(0.0);
    let search_hi = sub_hi + 15.0;
    let mut best_gap = -1.0f64;
    let mut best_mid: Option<f64> = None;

    for pair in intervals.windows(2) {
        let gap_start = pair[0].1;
        let gap_end = pair[1].0;
        let mid = (gap_start + gap_end) / 2.0;
        if mid >= search_lo && mid <= search_hi && gap_end > gap_start {
            let len = gap_end - gap_start;
            if len >= min_gap_secs && len > best_gap {
                best_gap = len;
                best_mid = Some(mid);
            }
        }
    }
    best_mid.map(|m| (m * 10.0).round() / 10.0)
}

fn score_probe_window_at_offset(
    probe_activity: &[f32],
    probe_start: f64,
    timeline: &[f64],
    offset_secs: f64,
) -> f64 {
    let n = probe_activity.len();
    if n == 0 {
        return 0.0;
    }
    let audio: Vec<f64> = probe_activity.iter().map(|&v| v as f64).collect();
    let audio_mean = audio.iter().sum::<f64>() / (n as f64);
    let sub_start_bin = ((probe_start - offset_secs) * (HZ as f64)).round() as isize;
    let tlen = timeline.len() as isize;
    let mut sub = vec![0.0f64; n];
    for (i, slot) in sub.iter_mut().enumerate() {
        let idx = sub_start_bin + (i as isize);
        if idx >= 0 && idx < tlen {
            *slot = timeline[idx as usize];
        }
    }
    let sub_mean = sub.iter().sum::<f64>() / (n as f64);
    let mut num = 0.0;
    let mut da = 0.0;
    let mut ds = 0.0;
    for i in 0..n {
        let a = audio[i] - audio_mean;
        let s = sub[i] - sub_mean;
        num += a * s;
        da += a * a;
        ds += s * s;
    }
    let denom = (da * ds).sqrt();
    if denom > 1e-9 {
        num / denom
    } else {
        0.0
    }
}

/// Refines a detected step-jump bracket `[lo, hi]` (in video coordinates) using up to 3 binary-search
/// 60s probes, converts back to subtitle coordinates `sub = video - left_offset`, and snaps to a
/// confirmed `>=1.0s` silent gap (returning `(video_cut_secs, sub_cut_secs)`).
async fn refine_cut_point_binary_search(
    video_path: Option<&Path>,
    reference: &TimingReference,
    intervals: &[(f64, f64)],
    left_offset: f64,
    right_offset: f64,
    mut lo: f64,
    mut hi: f64,
) -> Option<(f64, f64)> {
    if let Some(vpath) = video_path {
        let total_bins =
            ((reference.duration_secs + MAX_OFFSET_SECS + 120.0).ceil() as usize) * HZ + 4;
        let timeline = build_subtitle_timeline(intervals, 1.0, total_bins);

        for _ in 0..3 {
            if hi - lo <= 45.0 {
                break;
            }
            let mid = (lo + hi) / 2.0;
            let probe_start = (mid - 30.0).max(0.0);
            let vpath_owned = vpath.to_path_buf();
            let bm_idx = reference.bitmap_stream_index;
            let bm_codec = reference.bitmap_codec.clone();
            let origin = reference.format_start_time;
            let audio_idx = reference.audio_stream_index;
            let use_center = reference.use_center_channel;

            let probe_res = tokio::task::spawn_blocking(move || {
                if let (Some(idx), Some(codec)) = (bm_idx, bm_codec) {
                    extract_single_bitmap_window_sync(
                        &vpath_owned,
                        idx,
                        &codec,
                        origin,
                        probe_start,
                        60.0,
                    )
                } else {
                    extract_single_audio_window_sync(
                        &vpath_owned,
                        audio_idx,
                        use_center,
                        probe_start,
                        60,
                    )
                }
            })
            .await;

            let Ok(Ok(probe_win)) = probe_res else {
                break;
            };
            if !is_window_informative(&probe_win) {
                break;
            }
            let s_left =
                score_probe_window_at_offset(&probe_win, probe_start, &timeline, left_offset);
            let s_right =
                score_probe_window_at_offset(&probe_win, probe_start, &timeline, right_offset);
            if s_left >= s_right {
                lo = mid;
            } else {
                hi = mid;
            }
        }
    }

    // Properly convert video-timeline bracket `[lo, hi]` into candidate subtitle timeline before snapping
    let sub_lo = (lo - left_offset).max(0.0);
    let sub_hi = (hi - left_offset).max(sub_lo);
    let sub_cut = snap_cut_to_silent_gap(intervals, sub_lo, sub_hi, 1.0)?;
    let video_cut = (sub_cut + left_offset).max(0.0);
    Some((video_cut, sub_cut))
}

fn format_mmss(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

async fn validate_against_single_reference(
    reference: &TimingReference,
    subtitle_text: &str,
    intervals: &[(f64, f64)],
    auto_shift: bool,
    video_path_for_bisect: Option<&Path>,
) -> (TimingVerdict, Option<String>) {
    // Stage 1: Ultra-fast zero-offset check (rate = 1.0)
    let Some(zero_eval) = evaluate_rate(reference, intervals, 1.0, true) else {
        return (
            TimingVerdict {
                accepted: false,
                inconclusive: true,
                method: reference.source.clone(),
                score: 0.0,
                peak_z: 0.0,
                offset_secs: 0.0,
                rate: 1.0,
                segmented: false,
                cut_point_secs: None,
                corrected: false,
                segments: vec![],
                window_offsets: vec![],
                window_scores: vec![],
                summary: "参考视频有效语音/字幕窗口不足（<3 个），无法确认时间轴".to_string(),
            },
            None,
        );
    };

    if zero_eval.accepted {
        return (
            TimingVerdict {
                accepted: true,
                inconclusive: false,
                method: reference.source.clone(),
                score: zero_eval.score,
                peak_z: zero_eval.peak_z,
                offset_secs: 0.0,
                rate: 1.0,
                segmented: false,
                cut_point_secs: None,
                corrected: false,
                segments: vec![TimingSegment {
                    start_secs: 0.0,
                    end_secs: reference.duration_secs + 600.0,
                    rate: 1.0,
                    offset_secs: 0.0,
                }],
                window_offsets: zero_eval.window_offsets,
                window_scores: zero_eval.window_scores,
                summary: format!(
                    "时间轴精准对齐（相关 {:.2}，Z={:.1}，无需纠偏）",
                    zero_eval.score, zero_eval.peak_z
                ),
            },
            None,
        );
    }

    // Stage 2: Search global offset (±120s) + 7 standard FPS ratios
    let mut rate_evals = Vec::with_capacity(RATES.len());
    for &rate in RATES {
        if let Some(ev) = evaluate_rate(reference, intervals, rate, false) {
            rate_evals.push(ev);
        }
    }
    let best_global = rate_evals
        .iter()
        .max_by(|a, b| a.score.total_cmp(&b.score))
        .cloned()
        .unwrap_or(zero_eval.clone());

    if best_global.accepted {
        // Leave already-aligned subtitles untouched when offset < MIN_OFFSET_CORRECTION (0.75s)
        if best_global.offset_secs.abs() < MIN_OFFSET_CORRECTION
            && (best_global.rate - 1.0).abs() < 1e-4
        {
            return (
                TimingVerdict {
                    accepted: true,
                    inconclusive: false,
                    method: reference.source.clone(),
                    score: best_global.score,
                    peak_z: best_global.peak_z,
                    offset_secs: best_global.offset_secs,
                    rate: 1.0,
                    segmented: false,
                    cut_point_secs: None,
                    corrected: false,
                    segments: vec![TimingSegment {
                        start_secs: 0.0,
                        end_secs: reference.duration_secs + 600.0,
                        rate: 1.0,
                        offset_secs: 0.0,
                    }],
                    window_offsets: best_global.window_offsets,
                    window_scores: best_global.window_scores,
                    summary: format!(
                        "时间轴基本对齐（微小偏差 {:+.2}s < 0.75s，无需改写）",
                        best_global.offset_secs
                    ),
                },
                None,
            );
        }

        if auto_shift {
            let segs = vec![TimingSegment {
                start_secs: 0.0,
                end_secs: reference.duration_secs + 600.0,
                rate: best_global.rate,
                offset_secs: best_global.offset_secs,
            }];
            let shifted = apply_timing_segments(subtitle_text, &segs);
            let shifted_intervals = parse_subtitle_intervals(&shifted);
            if let Some(recheck) = evaluate_rate(reference, &shifted_intervals, 1.0, true) {
                if recheck.accepted {
                    let fps_note = if (best_global.rate - 1.0).abs() > 1e-4 {
                        format!("，帧率比 {:.5}", best_global.rate)
                    } else {
                        String::new()
                    };
                    return (
                        TimingVerdict {
                            accepted: true,
                            inconclusive: false,
                            method: format!("{}_global_shift", reference.source),
                            score: recheck.score,
                            peak_z: recheck.peak_z,
                            offset_secs: best_global.offset_secs,
                            rate: best_global.rate,
                            segmented: false,
                            cut_point_secs: None,
                            corrected: true,
                            segments: segs,
                            window_offsets: recheck.window_offsets,
                            window_scores: recheck.window_scores,
                            summary: format!(
                                "已自动全局对齐（平移 {:+.1}s{}，复验相关 {:.2}，Z={:.1}）",
                                best_global.offset_secs, fps_note, recheck.score, recheck.peak_z
                            ),
                        },
                        Some(shifted),
                    );
                }
            }
        }
    }

    // Stage 3: Piecewise step-jump detection + coordinate-corrected binary-search cut point with silent-gap guard
    if auto_shift {
        if let Some(unit_eval) = rate_evals.iter().find(|e| (e.rate - 1.0).abs() < 1e-6) {
            if let Some((left_off, right_off, lo, hi)) =
                detect_single_step_jump(unit_eval, reference.window_secs)
            {
                if let Some((video_cut_secs, sub_cut_secs)) = refine_cut_point_binary_search(
                    video_path_for_bisect,
                    reference,
                    intervals,
                    left_off,
                    right_off,
                    lo,
                    hi,
                )
                .await
                {
                    let segs = vec![
                        TimingSegment {
                            start_secs: 0.0,
                            end_secs: sub_cut_secs,
                            rate: 1.0,
                            offset_secs: left_off,
                        },
                        TimingSegment {
                            start_secs: sub_cut_secs,
                            end_secs: reference.duration_secs + 600.0,
                            rate: 1.0,
                            offset_secs: right_off,
                        },
                    ];
                    let shifted = apply_timing_segments(subtitle_text, &segs);
                    let shifted_intervals = parse_subtitle_intervals(&shifted);
                    if let Some(recheck) = evaluate_rate(reference, &shifted_intervals, 1.0, true) {
                        if recheck.accepted {
                            let jump = right_off - left_off;
                            return (
                                TimingVerdict {
                                    accepted: true,
                                    inconclusive: false,
                                    method: format!("{}_segmented_align", reference.source),
                                    score: recheck.score,
                                    peak_z: recheck.peak_z,
                                    offset_secs: right_off,
                                    rate: 1.0,
                                    segmented: true,
                                    cut_point_secs: Some(video_cut_secs),
                                    corrected: true,
                                    segments: segs,
                                    window_offsets: recheck.window_offsets,
                                    window_scores: recheck.window_scores,
                                    summary: format!(
                                        "检测到约 {} 处版本剪辑跳变 ({:+.1}s → {:+.1}s，差 {:+.1}s)，已分段自动对齐并复验通过（相关 {:.2}，Z={:.1}）",
                                        format_mmss(video_cut_secs),
                                        left_off,
                                        right_off,
                                        jump,
                                        recheck.score,
                                        recheck.peak_z
                                    ),
                                },
                                Some(shifted),
                            );
                        }
                    }
                }
            }
        }
    }

    (
        TimingVerdict {
            accepted: false,
            inconclusive: false,
            method: reference.source.clone(),
            score: best_global.score,
            peak_z: best_global.peak_z,
            offset_secs: best_global.offset_secs,
            rate: best_global.rate,
            segmented: false,
            cut_point_secs: None,
            corrected: false,
            segments: vec![],
            window_offsets: best_global.window_offsets,
            window_scores: best_global.window_scores,
            summary: format!(
                "时间轴不匹配（最佳相关 {:.2}，Z={:.1}，推测偏移 {:+.1}s），疑似错版本或错集",
                best_global.score, best_global.peak_z, best_global.offset_secs
            ),
        },
        None,
    )
}

/// Validates a subtitle text against `reference`, running:
/// 1. Coverage & parse-loss pre-check (`subtitle_coverage`)
/// 2. Primary reference FFT validation & alignment
/// 3. Cascade fallback when inconclusive/rejected:
///    - Embedded English text-anchor alignment (supporting multi-segment nonlinear edits & 8 guards)
///    - Embedded PGS/VobSub bitmap timeline secondary verification (especially for 4K Remux files)
pub async fn validate_and_align_subtitle(
    reference: &TimingReference,
    subtitle_text: &str,
    auto_shift: bool,
    video_path_for_bisect: Option<&Path>,
) -> (TimingVerdict, Option<String>) {
    // Pre-check: structural integrity, parse retention & 10-bin coverage
    let cov = evaluate_subtitle_coverage(subtitle_text, Some(reference.duration_secs), false, false);
    if !cov.accepted {
        return (
            TimingVerdict {
                accepted: false,
                inconclusive: false,
                method: format!("coverage_{}", cov.reason),
                score: 0.0,
                peak_z: 0.0,
                offset_secs: 0.0,
                rate: 1.0,
                segmented: false,
                cut_point_secs: None,
                corrected: false,
                segments: vec![],
                window_offsets: vec![],
                window_scores: vec![],
                summary: format!(
                    "字幕覆盖率/结构校验未通过（原因：{}，有效对白 {} 条）",
                    cov.reason, cov.dialogue_cues
                ),
            },
            None,
        );
    }

    let intervals = parse_subtitle_intervals(subtitle_text);
    if intervals.len() < 25 {
        return (
            TimingVerdict {
                accepted: false,
                inconclusive: false,
                method: reference.source.clone(),
                score: 0.0,
                peak_z: 0.0,
                offset_secs: 0.0,
                rate: 1.0,
                segmented: false,
                cut_point_secs: None,
                corrected: false,
                segments: vec![],
                window_offsets: vec![],
                window_scores: vec![],
                summary: format!("字幕有效对白条数过少（仅 {} 条），未通过覆盖校验", intervals.len()),
            },
            None,
        );
    }

    let (primary_verdict, primary_aligned) = validate_against_single_reference(
        reference,
        subtitle_text,
        &intervals,
        auto_shift,
        video_path_for_bisect,
    )
    .await;
    let primary_verdict = primary_verdict;
    if primary_verdict.accepted {
        return (primary_verdict, primary_aligned);
    }

    // Cascade Fallback A: Embedded English text-anchor alignment (supports multi-segment nonlinear edits)
    if let (Some(vpath), Some(text_idx)) = (video_path_for_bisect, reference.embedded_text_stream_index) {
        let vpath_owned = vpath.to_path_buf();
        let ref_text_opt = tokio::task::spawn_blocking(move || -> Option<String> {
            let mut cmd = Command::new(crate::config::ffmpeg_bin());
            cmd.args(["-nostdin", "-v", "error", "-i"])
                .arg(&vpath_owned)
                .args([
                    "-vn",
                    "-an",
                    "-dn",
                    "-map",
                    &format!("0:{text_idx}"),
                    "-f",
                    "ass",
                    "pipe:1",
                ]);
            let out = run_command_with_timeout(cmd, Duration::from_secs(FFMPEG_TIMEOUT_SECS)).ok()?;
            if !out.status.success() {
                return None;
            }
            Some(crate::engine::ass_cleaner::decode_subtitle_bytes(&out.stdout))
        })
        .await
        .ok()
        .flatten();

        if let Some(ref_text) = ref_text_opt {
            let anchor_res = align_against_embedded_english(
                subtitle_text,
                &ref_text,
                reference.duration_secs,
                auto_shift,
            );
            if anchor_res.accepted {
                let first_seg = anchor_res.segments.first();
                return (
                    TimingVerdict {
                        accepted: true,
                        inconclusive: false,
                        method: if anchor_res.segments.len() > 1 {
                            "embedded_text_anchor_segmented".to_string()
                        } else {
                            "embedded_text_anchor".to_string()
                        },
                        score: 0.95,
                        peak_z: 10.0,
                        offset_secs: first_seg.map(|s| s.offset_secs).unwrap_or(0.0),
                        rate: first_seg.map(|s| s.rate).unwrap_or(1.0),
                        segmented: anchor_res.segments.len() > 1,
                        cut_point_secs: (anchor_res.segments.len() > 1)
                            .then(|| anchor_res.segments[0].end_secs),
                        corrected: anchor_res.corrected,
                        segments: anchor_res.segments,
                        window_offsets: vec![],
                        window_scores: vec![],
                        summary: format!(
                            "已通过内封英文字幕文本锚点校验（{} 个锚点，{}）",
                            anchor_res.anchor_count, anchor_res.detail
                        ),
                    },
                    anchor_res.aligned_text,
                );
            }
            if anchor_res.authoritative_reject {
                return (
                    TimingVerdict {
                        accepted: false,
                        inconclusive: false,
                        method: "embedded_text_anchor_reject".to_string(),
                        score: primary_verdict.score,
                        peak_z: primary_verdict.peak_z,
                        offset_secs: primary_verdict.offset_secs,
                        rate: primary_verdict.rate,
                        segmented: false,
                        cut_point_secs: None,
                        corrected: false,
                        segments: vec![],
                        window_offsets: primary_verdict.window_offsets,
                        window_scores: primary_verdict.window_scores,
                        summary: format!(
                            "内封英文字幕文本对白权威校验拒绝（{}，锚点仅 {} 个）",
                            anchor_res.detail, anchor_res.anchor_count
                        ),
                    },
                    None,
                );
            }
        }
    }

    // Cascade Fallback B: Embedded PGS/VobSub bitmap timing when audio VAD failed (crucial for 4K Remux)
    if reference.source != "embedded_pgs" {
        if let (Some(vpath), Some(bm_idx), Some(ref bm_codec)) = (
            video_path_for_bisect,
            reference.fallback_bitmap_stream_index,
            &reference.fallback_bitmap_codec,
        ) {
            if let Ok(bm_windows) = extract_bitmap_windows_parallel(
                vpath,
                bm_idx,
                bm_codec,
                reference.format_start_time,
                &reference.starts,
                reference.window_secs,
            )
            .await
            {
                let bm_ref = TimingReference {
                    version: reference.version,
                    source: "embedded_pgs_fallback".to_string(),
                    duration_secs: reference.duration_secs,
                    window_secs: reference.window_secs,
                    hz: reference.hz,
                    audio_stream_index: reference.audio_stream_index,
                    use_center_channel: reference.use_center_channel,
                    bitmap_stream_index: Some(bm_idx),
                    bitmap_codec: Some(bm_codec.clone()),
                    embedded_text_stream_index: reference.embedded_text_stream_index,
                    fallback_bitmap_stream_index: None,
                    fallback_bitmap_codec: None,
                    format_start_time: reference.format_start_time,
                    starts: reference.starts.clone(),
                    windows: bm_windows,
                };
                let (pgs_verdict, pgs_aligned) = validate_against_single_reference(
                    &bm_ref,
                    subtitle_text,
                    &intervals,
                    auto_shift,
                    Some(vpath),
                )
                .await;
                if pgs_verdict.accepted {
                    return (pgs_verdict, pgs_aligned);
                }
            }
        }
    }

    (primary_verdict, None)
}

/// Secondary consensus check for a multi-episode season archive:
/// When `>= 3` sibling episodes from the EXACT same archive already passed strict timing
/// verification with tightly consistent offsets (spread <= 2.0s around median `m`),
/// rescues remaining quiet/music-heavy episodes whose own peak agrees with `m ± 2.5s`.
pub fn try_accept_with_pack_consensus(
    verdict: &TimingVerdict,
    subtitle_text: &str,
    auto_shift: bool,
    sibling_offsets: &[f64],
) -> Option<(TimingVerdict, Option<String>)> {
    if verdict.accepted || sibling_offsets.len() < 3 || verdict.method.starts_with("coverage_") {
        return None;
    }
    let med = median_f64(sibling_offsets);
    let consistent_siblings = sibling_offsets
        .iter()
        .filter(|&&o| (o - med).abs() <= 2.0)
        .count();
    if consistent_siblings * 4 < sibling_offsets.len() * 3 {
        return None;
    }
    if verdict.score < 0.14 || verdict.peak_z < 2.0 || (verdict.offset_secs - med).abs() > 2.5 {
        return None;
    }
    let shift = if auto_shift && verdict.offset_secs.abs() >= 0.35 {
        verdict.offset_secs
    } else {
        0.0
    };
    let segs = if shift.abs() >= 0.35 {
        vec![TimingSegment {
            start_secs: 0.0,
            end_secs: f64::MAX,
            rate: 1.0,
            offset_secs: shift,
        }]
    } else {
        vec![]
    };
    let aligned = (!segs.is_empty()).then(|| apply_timing_segments(subtitle_text, &segs));
    let mut updated = verdict.clone();
    updated.accepted = true;
    updated.inconclusive = false;
    updated.method = format!("{}+pack_consensus", verdict.method);
    updated.corrected = aligned.is_some();
    updated.segments = segs;
    updated.summary = format!(
        "同季包共识验轴通过（参照同包 {} 集偏移中位数 {:+.1}s，本集相关 {:.2} / Z={:.1} / 偏移 {:+.1}s）",
        sibling_offsets.len(),
        med,
        verdict.score,
        verdict.peak_z,
        verdict.offset_secs
    );
    Some((updated, aligned))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_synthetic_cues(duration_secs: f64, seed: u64) -> Vec<(f64, f64)> {
        // Generate pseudo-random realistic speech cues across the movie (non-periodic so FFT peak is unique)
        let mut x = seed;
        let mut t = 15.0;
        let mut out = Vec::new();
        while t < duration_secs - 20.0 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let gap = 1.5 + ((x >> 32) % 90) as f64 / 10.0; // 1.5s .. 10.5s
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let dur = 1.2 + ((x >> 32) % 35) as f64 / 10.0; // 1.2s .. 4.7s
            t += gap;
            if t + dur < duration_secs - 10.0 {
                out.push((t, t + dur));
            }
            t += dur;
        }
        out
    }

    fn cues_to_srt(cues: &[(f64, f64)]) -> String {
        cues.iter()
            .enumerate()
            .map(|(i, (s, e))| {
                format!(
                    "{}\n{} --> {}\nTest dialogue line {}\n",
                    i + 1,
                    format_srt_ts(*s),
                    format_srt_ts(*e),
                    i + 1
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn build_reference_from_cues(duration_secs: f64, cues: &[(f64, f64)]) -> TimingReference {
        let window_secs = 180.0;
        let starts: Vec<f64> = FRACTIONS_LONG
            .iter()
            .map(|f| (((duration_secs - window_secs) * f) * 10.0).round() / 10.0)
            .collect();
        let total_bins = (duration_secs.ceil() as usize + 300) * HZ;
        let tl = build_subtitle_timeline(cues, 1.0, total_bins);
        let width = (window_secs as usize) * HZ;
        let windows: Vec<Vec<f32>> = starts
            .iter()
            .map(|&st| {
                let first = (st * (HZ as f64)).round() as usize;
                (0..width)
                    .map(|i| tl.get(first + i).copied().unwrap_or(0.0) as f32)
                    .collect()
            })
            .collect();
        TimingReference {
            version: CACHE_VERSION,
            source: "synthetic_test".to_string(),
            duration_secs,
            window_secs,
            hz: HZ,
            audio_stream_index: 0,
            use_center_channel: false,
            bitmap_stream_index: None,
            bitmap_codec: None,
            embedded_text_stream_index: None,
            fallback_bitmap_stream_index: None,
            fallback_bitmap_codec: None,
            format_start_time: 0.0,
            starts,
            windows,
        }
    }

    #[test]
    fn parses_and_shifts_ass_dialogues_without_ascii_commas() {
        let ass = "[Script Info]\nScriptType: v4.00+\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:10.00,0:00:13.50,Target,,0,0,0,,这是一句没有英文逗号的中文对白\nDialogue: 0,0:00:15.00,0:00:18.00,Original,,0,0,0,,Hello world\n";
        let intervals = parse_subtitle_intervals(ass);
        assert_eq!(intervals.len(), 2);
        assert!((intervals[0].0 - 10.0).abs() < 1e-6);
        assert!((intervals[1].1 - 18.0).abs() < 1e-6);

        let shifted = apply_timing_segments(
            ass,
            &[TimingSegment {
                start_secs: 0.0,
                end_secs: 1000.0,
                rate: 1.0,
                offset_secs: 2.5,
            }],
        );
        assert!(shifted.contains("Dialogue: 0,0:00:12.50,0:00:16.00,Target"));
        assert!(shifted.contains("这是一句没有英文逗号的中文对白"));
    }

    #[test]
    fn drops_cues_shifted_before_zero_instead_of_stacking_at_start() {
        let srt = "1\n00:00:01,000 --> 00:00:03,000\nToo early\n\n2\n00:00:20,000 --> 00:00:22,000\nKeep me\n";
        let shifted = apply_timing_segments(
            srt,
            &[TimingSegment {
                start_secs: 0.0,
                end_secs: 1000.0,
                rate: 1.0,
                offset_secs: -10.0,
            }],
        );
        assert!(!shifted.contains("Too early"));
        assert!(shifted.contains("00:00:10,000 --> 00:00:12,000"));
        assert!(shifted.contains("Keep me"));
    }

    #[test]
    fn selects_original_audio_skipping_dub_and_commentary() {
        let mut dub_tags = HashMap::new();
        dub_tags.insert("language".into(), "chi".into());
        dub_tags.insert("title".into(), "国语配音 5.1".into());
        let dub = ProbeStream {
            index: 1,
            codec_type: Some("audio".into()),
            codec_name: Some("aac".into()),
            channels: Some(6),
            channel_layout: Some("5.1".into()),
            disposition: HashMap::new(),
            tags: dub_tags,
        };
        let mut orig_tags = HashMap::new();
        orig_tags.insert("language".into(), "eng".into());
        orig_tags.insert("title".into(), "English Original 5.1".into());
        let orig = ProbeStream {
            index: 2,
            codec_type: Some("audio".into()),
            codec_name: Some("dts".into()),
            channels: Some(6),
            channel_layout: Some("5.1".into()),
            disposition: HashMap::new(),
            tags: orig_tags,
        };
        let selected = select_original_audio_stream(&[&dub, &orig], Some("en"));
        assert_eq!(selected, Some((1, true)));
    }

    #[test]
    fn fft_correlation_matches_naive_pearson_exactly() {
        let audio = vec![0.0, 1.0, 1.0, 0.2, 0.0, 0.8, 1.0, 0.0, 0.5, 0.0, 1.0, 0.0];
        let sub = vec![
            0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.2, 0.0, 0.8, 1.0, 0.0, 0.5, 0.0, 1.0, 0.0, 0.0, 1.0,
        ];
        let fft_res = fft_normalized_correlation(&audio, &sub);
        let n = audio.len();
        let am = audio.iter().sum::<f64>() / (n as f64);
        for k in 0..=(sub.len() - n) {
            let slice = &sub[k..k + n];
            let sm = slice.iter().sum::<f64>() / (n as f64);
            let mut num = 0.0;
            let mut da = 0.0;
            let mut ds = 0.0;
            for i in 0..n {
                num += (audio[i] - am) * (slice[i] - sm);
                da += (audio[i] - am).powi(2);
                ds += (slice[i] - sm).powi(2);
            }
            let naive = num / (da * ds).sqrt();
            assert!((fft_res[k] - naive).abs() < 1e-9, "mismatch at lag {k}");
        }
        // Exact match at lag 3
        assert!((fft_res[3] - 1.0).abs() < 1e-9);
    }

    #[tokio::test]
    async fn validates_aligned_shifted_step_jump_and_rejects_wrong_movie() {
        let duration = 5400.0; // 90 min movie
        let ref_cues = make_synthetic_cues(duration, 42);
        let reference = build_reference_from_cues(duration, &ref_cues);

        // 1. Exact alignment passes at 0 offset with zero correction
        let aligned_srt = cues_to_srt(&ref_cues);
        let (v1, fixed1) = validate_and_align_subtitle(&reference, &aligned_srt, true, None).await;
        assert!(v1.accepted && !v1.corrected && v1.score > 0.95);
        assert!(fixed1.is_none());

        // 2. Constant +12.5s offset is auto-shifted and re-verified
        let shifted_cues: Vec<(f64, f64)> = ref_cues
            .iter()
            .filter_map(|&(s, e)| (s > 12.5).then_some((s - 12.5, e - 12.5)))
            .collect();
        let shifted_srt = cues_to_srt(&shifted_cues);
        let (v2, fixed2) = validate_and_align_subtitle(&reference, &shifted_srt, true, None).await;
        assert!(v2.accepted && v2.corrected && !v2.segmented);
        assert!((v2.offset_secs - 12.5).abs() <= 0.3);
        assert!(fixed2.is_some());

        // 3. Version edit (step jump): front matches +0.5s, after 45:00 shifts by +18.0s!
        let cut_time = 2700.0;
        let jump_cues: Vec<(f64, f64)> = ref_cues
            .iter()
            .filter_map(|&(s, e)| {
                let off = if s < cut_time { 0.5 } else { 18.5 };
                (s > off).then_some((s - off, e - off))
            })
            .collect();
        let jump_srt = cues_to_srt(&jump_cues);
        let (v3, fixed3) = validate_and_align_subtitle(&reference, &jump_srt, true, None).await;
        assert!(v3.accepted && v3.segmented && v3.corrected, "verdict: {v3:?}");
        assert!(fixed3.is_some());

        // 4. Completely different movie is cleanly rejected
        let wrong_cues = make_synthetic_cues(duration, 99999);
        let wrong_srt = cues_to_srt(&wrong_cues);
        let (v4, fixed4) = validate_and_align_subtitle(&reference, &wrong_srt, true, None).await;
        assert!(!v4.accepted);
        assert!(fixed4.is_none());
    }
}
