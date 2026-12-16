pub mod transmission;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error::AppResult;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TorrentFile {
    pub name: String,
    pub length: u64,
    pub bytes_completed: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TorrentInfo {
    pub hash: String,
    pub name: String,
    pub download_dir: String,
    pub percent_done: f64,
    pub is_finished: bool,
    pub status: String,
    pub total_size: u64,
    pub rate_download: u64,
    pub rate_upload: u64,
    #[serde(default)]
    pub added_at: i64,
    #[serde(default)]
    pub last_activity_at: i64,
    #[serde(default)]
    pub peers_connected: u32,
    #[serde(default)]
    pub peers_sending_to_us: u32,
    #[serde(default)]
    pub error_code: i32,
    #[serde(default)]
    pub error_string: String,
    #[serde(default = "default_metadata_complete")]
    pub metadata_percent_complete: f64,
    pub files: Vec<TorrentFile>,
}

fn default_metadata_complete() -> f64 {
    1.0
}

#[derive(Debug, Clone)]
pub struct AddTorrentRequest {
    pub filename_or_magnet: String,
    pub download_dir: Option<String>,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AddedTorrent {
    pub hash: String,
    pub name: String,
    pub duplicate: bool,
}

/// Pluggable download client interface.
/// Ships with Transmission RPC first; qBittorrent / Aria2 implement this same trait.
#[async_trait]
pub trait DownloadClient: Send + Sync {
    fn kind(&self) -> &'static str;
    async fn test_connection(&self) -> AppResult<String>;
    async fn add_torrent(&self, req: AddTorrentRequest) -> AppResult<AddedTorrent>;
    async fn list_torrents(&self) -> AppResult<Vec<TorrentInfo>>;
    async fn remove_torrent(&self, hash: &str, delete_local_data: bool) -> AppResult<()>;
}
