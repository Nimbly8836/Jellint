use std::sync::Arc;

use async_trait::async_trait;
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::RwLock;

use crate::domain::TransmissionSettings;
use crate::error::{AppError, AppResult};

use super::{AddTorrentRequest, AddedTorrent, DownloadClient, TorrentFile, TorrentInfo};

const SESSION_HEADER: &str = "X-Transmission-Session-Id";

#[derive(Clone)]
pub struct TransmissionClient {
    http: Client,
    settings: TransmissionSettings,
    session_id: Arc<RwLock<Option<String>>>,
}

impl TransmissionClient {
    pub fn new(http: Client, settings: TransmissionSettings) -> Self {
        Self {
            http,
            settings,
            session_id: Arc::new(RwLock::new(None)),
        }
    }

    async fn rpc_call(&self, method: &str, arguments: Value) -> AppResult<Value> {
        if self.settings.url.trim().is_empty() {
            return Err(AppError::BadRequest(
                "Transmission RPC URL is not configured".to_string(),
            ));
        }

        let payload = json!({
            "method": method,
            "arguments": arguments,
        });

        for attempt in 0..2 {
            let mut req = self.http.post(&self.settings.url).json(&payload);

            if !self.settings.username.is_empty() {
                req = req.basic_auth(
                    &self.settings.username,
                    if self.settings.password.is_empty() {
                        None
                    } else {
                        Some(&self.settings.password)
                    },
                );
            }

            if let Some(sid) = self.session_id.read().await.as_ref() {
                req = req.header(SESSION_HEADER, sid);
            }

            let resp = req.send().await?;

            // Transmission CSRF handshake: HTTP 409 returns fresh X-Transmission-Session-Id
            if resp.status() == StatusCode::CONFLICT && attempt == 0 {
                if let Some(new_sid) = resp
                    .headers()
                    .get(SESSION_HEADER)
                    .and_then(|v| v.to_str().ok())
                {
                    *self.session_id.write().await = Some(new_sid.to_string());
                    continue;
                }
            }

            if !resp.status().is_success() {
                return Err(AppError::Upstream(format!(
                    "Transmission RPC returned HTTP {}",
                    resp.status()
                )));
            }

            let body: Value = resp.json().await?;
            let result = body
                .get("result")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            if result != "success" {
                return Err(AppError::Upstream(format!(
                    "Transmission RPC error ({method}): {result}"
                )));
            }

            return Ok(body.get("arguments").cloned().unwrap_or(Value::Null));
        }

        Err(AppError::Upstream(
            "Transmission session handshake failed after retry".to_string(),
        ))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTorrent {
    hash_string: String,
    name: String,
    download_dir: String,
    percent_done: f64,
    status: i64,
    total_size: u64,
    #[serde(default)]
    rate_download: u64,
    #[serde(default)]
    rate_upload: u64,
    #[serde(default)]
    files: Vec<RawTorrentFile>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTorrentFile {
    name: String,
    length: u64,
    bytes_completed: u64,
}

fn map_transmission_status(code: i64) -> &'static str {
    match code {
        0 => "stopped",
        1 => "check_wait",
        2 => "checking",
        3 => "download_wait",
        4 => "downloading",
        5 => "seed_wait",
        6 => "seeding",
        _ => "unknown",
    }
}

#[async_trait]
impl DownloadClient for TransmissionClient {
    fn kind(&self) -> &'static str {
        "transmission"
    }

    async fn test_connection(&self) -> AppResult<String> {
        let args = self.rpc_call("session-get", json!({})).await?;
        let version = args
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        Ok(format!("Transmission {version}"))
    }

    async fn add_torrent(&self, req: AddTorrentRequest) -> AppResult<AddedTorrent> {
        let mut arguments = json!({
            "filename": req.filename_or_magnet,
        });

        let target_dir = req
            .download_dir
            .filter(|d| !d.trim().is_empty())
            .or_else(|| {
                (!self.settings.download_dir.trim().is_empty())
                    .then(|| self.settings.download_dir.clone())
            });

        if let Some(dir) = target_dir {
            arguments["download-dir"] = json!(dir);
        }
        if !req.labels.is_empty() {
            arguments["labels"] = json!(req.labels);
        }

        let args = self.rpc_call("torrent-add", arguments).await?;
        let (node, duplicate) = if let Some(added) = args.get("torrent-added") {
            (added, false)
        } else if let Some(dup) = args.get("torrent-duplicate") {
            (dup, true)
        } else {
            return Err(AppError::Upstream(
                "Transmission torrent-add returned neither torrent-added nor torrent-duplicate"
                    .to_string(),
            ));
        };

        let hash = node
            .get("hashString")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Upstream("missing hashString in Transmission response".into()))?
            .to_lowercase();
        let name = node
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("unnamed")
            .to_string();

        Ok(AddedTorrent {
            hash,
            name,
            duplicate,
        })
    }

    async fn list_torrents(&self) -> AppResult<Vec<TorrentInfo>> {
        let args = self
            .rpc_call(
                "torrent-get",
                json!({
                    "fields": [
                        "hashString",
                        "name",
                        "downloadDir",
                        "percentDone",
                        "status",
                        "totalSize",
                        "rateDownload",
                        "rateUpload",
                        "files"
                    ]
                }),
            )
            .await?;

        let torrents_val = args
            .get("torrents")
            .cloned()
            .unwrap_or_else(|| Value::Array(vec![]));
        let raw_list: Vec<RawTorrent> = serde_json::from_value(torrents_val)?;

        Ok(raw_list
            .into_iter()
            .map(|t| TorrentInfo {
                hash: t.hash_string.to_lowercase(),
                name: t.name,
                download_dir: t.download_dir,
                percent_done: t.percent_done,
                is_finished: t.percent_done >= 1.0,
                status: map_transmission_status(t.status).to_string(),
                total_size: t.total_size,
                rate_download: t.rate_download,
                rate_upload: t.rate_upload,
                files: t
                    .files
                    .into_iter()
                    .map(|f| TorrentFile {
                        name: f.name,
                        length: f.length,
                        bytes_completed: f.bytes_completed,
                    })
                    .collect(),
            })
            .collect())
    }

    async fn remove_torrent(&self, hash: &str, delete_local_data: bool) -> AppResult<()> {
        self.rpc_call(
            "torrent-remove",
            json!({
                "ids": [hash],
                "delete-local-data": delete_local_data,
            }),
        )
        .await?;
        Ok(())
    }
}
