use std::net::SocketAddr;
use std::path::PathBuf;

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

    /// Local cache directory inside the project data folder (e.g. `./data/cache/subtitles`)
    /// for extracted embedded subtitles & LLM translation checkpoints.
    pub fn subtitle_cache_dir(&self) -> PathBuf {
        self.db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("./data"))
            .join("cache")
            .join("subtitles")
    }

    /// Local cache directory inside the project data folder (e.g. `./data/cache/timing`)
    /// for sampled audio VAD / embedded PGS reference timing timelines.
    pub fn timing_cache_dir(&self) -> PathBuf {
        self.db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("./data"))
            .join("cache")
            .join("timing")
    }
}
