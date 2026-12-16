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
    added_date: i64,
    #[serde(default)]
    activity_date: i64,
    #[serde(default)]
    peers_connected: u32,
    #[serde(default)]
    peers_sending_to_us: u32,
    #[serde(default)]
    error: i32,
    #[serde(default)]
    error_string: String,
    #[serde(default = "default_raw_metadata_complete")]
    metadata_percent_complete: f64,
    #[serde(default)]
    files: Vec<RawTorrentFile>,
}

fn default_raw_metadata_complete() -> f64 {
    1.0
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

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn sanitize_url_for_log(raw: &str) -> String {
    let Ok(mut parsed) = reqwest::Url::parse(raw) else {
        return raw.to_string();
    };
    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| {
            let kl = k.to_ascii_lowercase();
            if kl.contains("key") || kl.contains("token") || kl.contains("secret") || kl.contains("pass") {
                (k.into_owned(), "***".to_string())
            } else {
                (k.into_owned(), v.into_owned())
            }
        })
        .collect();
    if !pairs.is_empty() {
        let mut qp = parsed.query_pairs_mut();
        qp.clear();
        for (k, v) in pairs {
            qp.append_pair(&k, &v);
        }
    }
    parsed.to_string()
}

/// Resolves Prowlarr/Jackett HTTP download URLs before sending to Transmission:
/// - Uses a generous 45s timeout + 1 automatic retry for slow upstream trackers / FlareSolverr.
/// - Follows HTTP 301/302 redirects cleanly; if it lands on a `magnet:` URI, returns `Ok((Some(magnet), None))`.
/// - If it returns raw `.torrent` bytes, returns `Ok((None, Some(base64_metainfo)))`.
async fn resolve_http_torrent_url(url: &str) -> AppResult<(Option<String>, Option<String>)> {
    let no_redirect = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(45))
        .build()?;

    let mut last_err = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        }
        let mut current = url.to_string();
        let mut retryable = false;

        for _ in 0..6 {
            let resp = match no_redirect.get(&current).send().await {
                Ok(r) => r,
                Err(err) => {
                    let safe = sanitize_url_for_log(&current);
                    if err.is_timeout() {
                        last_err = format!("拉取种子文件超时（45s，上游站点响应过慢）：{safe}");
                        retryable = true;
                    } else if err.is_connect() {
                        last_err = format!("无法连接索引源下载种子：{safe}");
                        retryable = true;
                    } else {
                        last_err = format!("拉取种子网络异常（{err}）：{safe}");
                        retryable = true;
                    }
                    break;
                }
            };

            let status = resp.status();
            if status.is_redirection() {
                if let Some(loc) = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                {
                    if loc.starts_with("magnet:") {
                        return Ok((Some(loc.to_string()), None));
                    }
                    if loc.starts_with("http://") || loc.starts_with("https://") {
                        current = loc.to_string();
                    } else if let Ok(base) = reqwest::Url::parse(&current) {
                        if let Ok(joined) = base.join(loc) {
                            current = joined.to_string();
                        }
                    }
                    continue;
                }
            }

            if !status.is_success() {
                let safe = sanitize_url_for_log(&current);
                last_err = format!("获取种子文件失败 (HTTP {status})：{safe}");
                retryable = status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS;
                break;
            }

            let bytes = match resp.bytes().await {
                Ok(b) => b,
                Err(err) => {
                    last_err = format!("读取种子文件内容超时/中断：{err}");
                    retryable = true;
                    break;
                }
            };
            if bytes.is_empty() {
                last_err = "下载到的种子文件为空".into();
                break;
            }
            return Ok((None, Some(encode_base64(&bytes))));
        }

        if !retryable {
            break;
        }
    }

    Err(AppError::Upstream(if last_err.is_empty() {
        "种子链接重定向次数过多".into()
    } else {
        last_err
    }))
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
        let mut arguments = if req.filename_or_magnet.starts_with("http://")
            || req.filename_or_magnet.starts_with("https://")
        {
            match resolve_http_torrent_url(&req.filename_or_magnet).await? {
                (Some(magnet), _) => json!({ "filename": magnet }),
                (_, Some(metainfo)) => json!({ "metainfo": metainfo }),
                _ => json!({ "filename": req.filename_or_magnet }),
            }
        } else {
            json!({ "filename": req.filename_or_magnet })
        };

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
                        "addedDate",
                        "activityDate",
                        "peersConnected",
                        "peersSendingToUs",
                        "error",
                        "errorString",
                        "metadataPercentComplete",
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
                added_at: t.added_date,
                last_activity_at: t.activity_date,
                peers_connected: t.peers_connected,
                peers_sending_to_us: t.peers_sending_to_us,
                error_code: t.error,
                error_string: t.error_string,
                metadata_percent_complete: t.metadata_percent_complete,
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
