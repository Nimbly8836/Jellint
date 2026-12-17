use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct FfmpegCapabilities {
    pub ffmpeg_bin: String,
    pub ffprobe_bin: String,
    pub hwaccels: Vec<String>,
    pub active_hwaccel: Option<String>,
    pub apple_videotoolbox: bool,
}

static FFMPEG_BIN: OnceLock<String> = OnceLock::new();
static FFPROBE_BIN: OnceLock<String> = OnceLock::new();
static FFMPEG_CAPS: OnceLock<FfmpegCapabilities> = OnceLock::new();

fn probe_binary_works(bin: &str) -> bool {
    Command::new(bin)
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn resolve_media_tool(env_var: &str, default_name: &str, macos_candidates: &[&str]) -> String {
    if let Ok(explicit) = std::env::var(env_var) {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    if cfg!(target_os = "macos") {
        for cand in macos_candidates {
            if std::path::Path::new(cand).is_file() && probe_binary_works(cand) {
                return (*cand).to_string();
            }
        }
    }

    default_name.to_string()
}

/// Returns the resolved `ffmpeg` executable path (`JELLINT_FFMPEG_PATH`, or on macOS
/// preferring working VideoToolbox-enabled binaries such as Jellyfin.app's bundled ffmpeg).
pub fn ffmpeg_bin() -> &'static str {
    FFMPEG_BIN.get_or_init(|| {
        resolve_media_tool(
            "JELLINT_FFMPEG_PATH",
            "ffmpeg",
            &[
                "/Applications/Jellyfin.app/Contents/MacOS/ffmpeg",
                "/opt/homebrew/bin/ffmpeg",
                "/usr/local/bin/ffmpeg",
            ],
        )
    })
}

/// Returns the resolved `ffprobe` executable path (`JELLINT_FFPROBE_PATH`, with macOS fallback).
pub fn ffprobe_bin() -> &'static str {
    FFPROBE_BIN.get_or_init(|| {
        resolve_media_tool(
            "JELLINT_FFPROBE_PATH",
            "ffprobe",
            &[
                "/Applications/Jellyfin.app/Contents/MacOS/ffprobe",
                "/opt/homebrew/bin/ffprobe",
                "/usr/local/bin/ffprobe",
            ],
        )
    })
}

/// Detects available ffmpeg hardware decode acceleration methods (e.g. `videotoolbox` on Apple Silicon).
pub fn ffmpeg_runtime_capabilities() -> &'static FfmpegCapabilities {
    FFMPEG_CAPS.get_or_init(|| {
        let ffmpeg = ffmpeg_bin().to_string();
        let ffprobe = ffprobe_bin().to_string();
        let mut hwaccels = Vec::new();
        if let Ok(out) = Command::new(&ffmpeg)
            .args(["-hide_banner", "-hwaccels"])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    let t = line.trim().to_ascii_lowercase();
                    if t.is_empty() || t.starts_with("hardware acceleration") || t.contains(':') {
                        continue;
                    }
                    if !hwaccels.contains(&t) {
                        hwaccels.push(t);
                    }
                }
            }
        }

        let requested = std::env::var("JELLINT_FFMPEG_HWACCEL")
            .unwrap_or_else(|_| "auto".to_string())
            .trim()
            .to_ascii_lowercase();

        let active_hwaccel = match requested.as_str() {
            "none" | "off" | "false" | "0" => None,
            "auto" | "" => {
                if hwaccels.iter().any(|h| h == "videotoolbox") {
                    Some("videotoolbox".to_string())
                } else if hwaccels.iter().any(|h| h == "vaapi") {
                    Some("vaapi".to_string())
                } else if hwaccels.iter().any(|h| h == "cuda") {
                    Some("cuda".to_string())
                } else {
                    None
                }
            }
            explicit => {
                if hwaccels.iter().any(|h| h == explicit) {
                    Some(explicit.to_string())
                } else {
                    None
                }
            }
        };

        let apple_videotoolbox = hwaccels.iter().any(|h| h == "videotoolbox");
        FfmpegCapabilities {
            ffmpeg_bin: ffmpeg,
            ffprobe_bin: ffprobe,
            hwaccels,
            active_hwaccel,
            apple_videotoolbox,
        }
    })
}

/// Applies `-hwaccel <method>` (e.g. `-hwaccel videotoolbox` on Apple Silicon) before `-i`
/// for any `ffmpeg` command that decodes video frames.
#[allow(dead_code)]
pub fn apply_video_hwaccel_args(cmd: &mut Command) {
    if let Some(hw) = ffmpeg_runtime_capabilities().active_hwaccel.as_deref() {
        cmd.args(["-hwaccel", hw]);
    }
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub bind: SocketAddr,
    pub db_path: PathBuf,
    pub frontend_dist: Option<PathBuf>,
    pub default_download_dir: PathBuf,
    pub default_movies_dir: PathBuf,
    pub default_series_dir: PathBuf,
    pub default_anime_dir: PathBuf,
}

impl AppConfig {
    pub fn from_env() -> Self {
        let _ = dotenvy::dotenv();

        let bind = std::env::var("JELLINT_BIND")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], 8080)));

        let db_path = std::env::var("JELLINT_DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("./data/jellint.db"));

        let frontend_dist = std::env::var("JELLINT_FRONTEND_DIST")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from);

        let default_download_dir = std::env::var("JELLINT_DOWNLOAD_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/downloads"));

        let default_movies_dir = std::env::var("JELLINT_MOVIES_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/media/Movies"));

        let default_series_dir = std::env::var("JELLINT_SERIES_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/media/TV"));

        let default_anime_dir = std::env::var("JELLINT_ANIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/media/Anime"));

        Self {
            bind,
            db_path,
            frontend_dist,
            default_download_dir,
            default_movies_dir,
            default_series_dir,
            default_anime_dir,
        }
    }

    /// Base local cache directory inside the project data folder (e.g. `./data/cache`).
    pub fn cache_dir(&self) -> PathBuf {
        self.db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("./data"))
            .join("cache")
    }

    /// Local cache directory inside the project data folder (e.g. `./data/cache/subtitles`)
    /// for extracted embedded subtitles & LLM translation checkpoints.
    pub fn subtitle_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("subtitles")
    }

    /// Local cache directory inside the project data folder (e.g. `./data/cache/timing`)
    /// for sampled audio VAD / embedded PGS reference timing timelines.
    pub fn timing_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("timing")
    }
}
