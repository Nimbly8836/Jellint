use std::sync::{Arc, OnceLock};
use std::time::Duration;

use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Client;
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::domain::{Indexer, ReleaseCandidate};
use crate::engine::parser::parse_release_title;
use crate::error::{AppError, AppResult};

/// Prowlarr aggregate searches wait for the slowest upstream tracker (often ~20-35s when one
/// tracker or FlareSolverr is slow), so 20s global client timeout cuts off valid responses too early.
const INDEXER_SEARCH_TIMEOUT: Duration = Duration::from_secs(65);
const INDEXER_RETRY_BACKOFF: Duration = Duration::from_millis(1500);

/// Caps concurrent outbound Prowlarr/Torznab searches so retrying several requests in parallel
/// queues smoothly instead of flooding Prowlarr / FlareSolverr with 40+ simultaneous tracker hits.
fn indexer_search_semaphore() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(2)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TorznabSearchScope {
    Any,
    Movie,
    Tv,
    AnimeMovie,
    AnimeTv,
}

impl TorznabSearchScope {
    pub fn from_media(media_type: &str, is_anime: bool) -> Self {
        match (media_type, is_anime) {
            ("movie", true) => Self::AnimeMovie,
            ("movie", false) => Self::Movie,
            ("tv", true) => Self::AnimeTv,
            ("tv", false) => Self::Tv,
            _ => Self::Any,
        }
    }
}

/// Computes Newznab/Torznab category IDs for Prowlarr `/api/v1/search`.
/// - Respects explicit comma-separated `indexer.categories` if configured by the user.
/// - Otherwise filters to video categories (`2000` Movie / `5000` TV & Anime) so adult/XXX
///   indexers (`6000`) and unrelated trackers are skipped automatically (faster & cleaner).
pub fn build_prowlarr_categories(indexer: &Indexer, scope: TorznabSearchScope) -> Vec<String> {
    if let Some(custom) = indexer
        .categories
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parsed: Vec<String> = custom
            .split([',', ';', ' '])
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
            .map(ToString::to_string)
            .collect();
        if !parsed.is_empty() {
            return parsed;
        }
    }

    match scope {
        TorznabSearchScope::Movie => vec!["2000".to_string()],
        TorznabSearchScope::Tv | TorznabSearchScope::AnimeTv => vec!["5000".to_string()],
        // Anime movies often appear under TV/Anime (5000) on fansub sites (dmhy/Mikan/ACG.RIP)
        // as well as Movie (2000) on general trackers.
        TorznabSearchScope::AnimeMovie | TorznabSearchScope::Any => {
            vec!["2000".to_string(), "5000".to_string()]
        }
    }
}

fn format_indexer_http_error(indexer_name: &str, err: &reqwest::Error) -> AppError {
    if err.is_timeout() {
        AppError::Upstream(format!(
            "索引源「{indexer_name}」响应超时（超过 {} 秒，可能是 Prowlarr 中某个站点过慢或 FlareSolverr 正在排队，可稍后重试或在 Prowlarr 禁用超时站点）",
            INDEXER_SEARCH_TIMEOUT.as_secs()
        ))
    } else if err.is_connect() {
        AppError::Upstream(format!(
            "无法连接索引源「{indexer_name}」（请检查 Prowlarr/Jackett 服务是否在线及内网地址是否正确）"
        ))
    } else {
        AppError::Upstream(format!("索引源「{indexer_name}」请求失败：{err}"))
    }
}

/// Queries a Prowlarr or Jackett endpoint (general video scope).
pub async fn search_torznab(
    http: &Client,
    indexer: &Indexer,
    query: &str,
) -> AppResult<Vec<ReleaseCandidate>> {
    search_torznab_with_scope(http, indexer, query, TorznabSearchScope::Any).await
}

/// Queries a Prowlarr or Jackett endpoint with media-type category filtering, 65s timeout,
/// concurrency throttling, and 1 automatic retry on transient timeout/connection failures.
/// - If `indexer.url` is a Prowlarr base URL (not ending with `/api` or returning HTML),
///   automatically uses Prowlarr's native aggregate search API (`/api/v1/search` with `X-Api-Key`).
/// - Otherwise queries standard Torznab XML (`t=search&q=...`).
pub async fn search_torznab_with_scope(
    http: &Client,
    indexer: &Indexer,
    query: &str,
    scope: TorznabSearchScope,
) -> AppResult<Vec<ReleaseCandidate>> {
    let _permit = indexer_search_semaphore()
        .acquire()
        .await
        .map_err(|_| AppError::Upstream("索引源并发队列不可用".to_string()))?;

    let trimmed = indexer.url.trim().trim_end_matches('/');
    let looks_like_torznab_api = trimmed.ends_with("/api")
        || trimmed.contains("/torznab")
        || trimmed.contains("t=search");

    if !looks_like_torznab_api {
        return search_prowlarr_v1(http, indexer, trimmed, query, scope).await;
    }

    let cats = build_prowlarr_categories(indexer, scope).join(",");
    let mut last_err = None;
    for attempt in 0..2 {
        let mut req = http
            .get(&indexer.url)
            .timeout(INDEXER_SEARCH_TIMEOUT)
            .query(&[("t", "search"), ("q", query)]);

        if let Some(api_key) = indexer.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
            req = req.query(&[("apikey", api_key)]);
        }
        if !cats.is_empty() {
            req = req.query(&[("cat", cats.as_str())]);
        }

        match req.send().await {
            Ok(resp) => {
                if !resp.status().is_success() {
                    return Err(AppError::Upstream(format!(
                        "Torznab 索引源「{}」返回 HTTP {}",
                        indexer.name,
                        resp.status()
                    )));
                }
                let xml = resp.text().await?;
                if xml.trim_start().starts_with("<!DOCTYPE html")
                    || xml.trim_start().starts_with("<html")
                {
                    return search_prowlarr_v1(http, indexer, trimmed, query, scope).await;
                }
                return parse_torznab_xml(&xml, indexer);
            }
            Err(err) => {
                let retryable = err.is_timeout() || err.is_connect();
                last_err = Some(format_indexer_http_error(&indexer.name, &err));
                if attempt == 0 && retryable {
                    tracing::warn!(
                        indexer = %indexer.name,
                        query = %query,
                        error = %err,
                        "torznab search hit transient error, retrying once"
                    );
                    tokio::time::sleep(INDEXER_RETRY_BACKOFF).await;
                    continue;
                }
                break;
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        AppError::Upstream(format!("索引源「{}」查询失败", indexer.name))
    }))
}

async fn search_prowlarr_v1(
    http: &Client,
    indexer: &Indexer,
    base_url: &str,
    query: &str,
    scope: TorznabSearchScope,
) -> AppResult<Vec<ReleaseCandidate>> {
    let categories = build_prowlarr_categories(indexer, scope);
    let mut query_params: Vec<(&str, String)> = vec![
        ("query", query.to_string()),
        ("type", "search".to_string()),
    ];
    for cat in &categories {
        query_params.push(("categories", cat.clone()));
    }

    let mut last_err = None;
    let mut resp_opt = None;
    for attempt in 0..2 {
        let mut req = http
            .get(format!("{base_url}/api/v1/search"))
            .timeout(INDEXER_SEARCH_TIMEOUT)
            .query(&query_params);

        if let Some(api_key) = indexer.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
            req = req.header("X-Api-Key", api_key);
        }

        match req.send().await {
            Ok(resp) => {
                resp_opt = Some(resp);
                break;
            }
            Err(err) => {
                let retryable = err.is_timeout() || err.is_connect();
                last_err = Some(format_indexer_http_error(&indexer.name, &err));
                if attempt == 0 && retryable {
                    tracing::warn!(
                        indexer = %indexer.name,
                        query = %query,
                        error = %err,
                        "Prowlarr search hit transient error, retrying once"
                    );
                    tokio::time::sleep(INDEXER_RETRY_BACKOFF).await;
                    continue;
                }
                break;
            }
        }
    }

    let resp = match resp_opt {
        Some(r) => r,
        None => {
            return Err(last_err.unwrap_or_else(|| {
                AppError::Upstream(format!("索引源「{}」查询失败", indexer.name))
            }));
        }
    };

    if !resp.status().is_success() {
        return Err(AppError::Upstream(format!(
            "Prowlarr 接口「{}」返回 HTTP {}（请检查 API Key 或服务地址）",
            indexer.name,
            resp.status()
        )));
    }

    let items: Vec<Value> = resp.json().await?;
    let mut results = Vec::new();
    for item in items {
        let Some(title) = item.get("title").and_then(Value::as_str) else {
            continue;
        };
        let download_url = item
            .get("magnetUrl")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                item.get("downloadUrl")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            });
        let Some(download_url) = download_url else {
            continue;
        };

        let sub_indexer = item
            .get("indexer")
            .and_then(Value::as_str)
            .map(|s| format!("{} · {s}", indexer.name))
            .unwrap_or_else(|| indexer.name.clone());

        results.push(ReleaseCandidate {
            indexer_id: indexer.id,
            indexer_name: sub_indexer,
            title: title.to_string(),
            download_url: download_url.to_string(),
            info_hash: item
                .get("infoHash")
                .and_then(Value::as_str)
                .map(|s| s.to_lowercase()),
            size_bytes: item.get("size").and_then(Value::as_u64),
            seeders: item
                .get("seeders")
                .and_then(Value::as_u64)
                .map(|v| v as u32),
            peers: item.get("leechers").and_then(Value::as_u64).map(|v| v as u32),
            published_at: item
                .get("publishDate")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            parsed: parse_release_title(title),
            score: 0,
        });
    }
    Ok(results)
}

pub fn parse_torznab_xml(xml: &str, indexer: &Indexer) -> AppResult<Vec<ReleaseCandidate>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut results = Vec::new();
    let mut in_item = false;
    let mut current_tag = String::new();

    let mut title = String::new();
    let mut link = String::new();
    let mut enclosure_url: Option<String> = None;
    let mut size_bytes: Option<u64> = None;
    let mut seeders: Option<u32> = None;
    let mut peers: Option<u32> = None;
    let mut info_hash: Option<String> = None;
    let mut published_at: Option<String> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_lowercase();
                if name == "item" {
                    in_item = true;
                    title.clear();
                    link.clear();
                    enclosure_url = None;
                    size_bytes = None;
                    seeders = None;
                    peers = None;
                    info_hash = None;
                    published_at = None;
                } else if in_item {
                    current_tag = name;
                    extract_tag_attributes(
                        e,
                        &mut enclosure_url,
                        &mut size_bytes,
                        &mut seeders,
                        &mut peers,
                        &mut info_hash,
                    );
                }
            }
            Ok(Event::Empty(ref e)) if in_item => {
                extract_tag_attributes(
                    e,
                    &mut enclosure_url,
                    &mut size_bytes,
                    &mut seeders,
                    &mut peers,
                    &mut info_hash,
                );
            }
            Ok(Event::Text(ref e)) if in_item => {
                let text = e.unescape().unwrap_or_default().into_owned();
                match current_tag.as_str() {
                    "title" => title.push_str(&text),
                    "link" => link.push_str(&text),
                    "size" => {
                        if let Ok(sz) = text.parse::<u64>() {
                            size_bytes = Some(sz);
                        }
                    }
                    "pubdate" => published_at = Some(text),
                    _ => {}
                }
            }
            Ok(Event::CData(ref e)) if in_item => {
                let text = String::from_utf8_lossy(e.as_ref()).into_owned();
                match current_tag.as_str() {
                    "title" => title.push_str(&text),
                    "link" => link.push_str(&text),
                    _ => {}
                }
            }
            Ok(Event::End(ref e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_lowercase();
                if name == "item" && in_item {
                    in_item = false;
                    let download_url = enclosure_url.clone().unwrap_or_else(|| link.clone());
                    if !title.is_empty() && !download_url.is_empty() {
                        let parsed = parse_release_title(&title);
                        results.push(ReleaseCandidate {
                            indexer_id: indexer.id,
                            indexer_name: indexer.name.clone(),
                            title: title.clone(),
                            download_url,
                            info_hash: info_hash.clone(),
                            size_bytes,
                            seeders,
                            peers,
                            published_at: published_at.clone(),
                            parsed,
                            score: 0,
                        });
                    }
                }
                current_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::Upstream(format!(
                    "failed to parse Torznab XML from '{}': {e}",
                    indexer.name
                )));
            }
            _ => {}
        }
    }

    Ok(results)
}

fn extract_tag_attributes(
    e: &quick_xml::events::BytesStart<'_>,
    enclosure_url: &mut Option<String>,
    size_bytes: &mut Option<u64>,
    seeders: &mut Option<u32>,
    peers: &mut Option<u32>,
    info_hash: &mut Option<String>,
) {
    let tag_name = String::from_utf8_lossy(e.name().as_ref()).to_lowercase();

    if tag_name == "enclosure" {
        for attr in e.attributes().flatten() {
            let key = String::from_utf8_lossy(attr.key.as_ref()).to_lowercase();
            let val = attr.unescape_value().unwrap_or_default().into_owned();
            if key == "url" && !val.is_empty() {
                *enclosure_url = Some(val);
            } else if key == "length" {
                if let Ok(len) = val.parse::<u64>() {
                    if len > 0 {
                        *size_bytes = Some(len);
                    }
                }
            }
        }
    } else if tag_name.ends_with(":attr") || tag_name == "attr" {
        let mut attr_name = None;
        let mut attr_val = None;
        for attr in e.attributes().flatten() {
            let key = String::from_utf8_lossy(attr.key.as_ref()).to_lowercase();
            let val = attr.unescape_value().unwrap_or_default().into_owned();
            if key == "name" {
                attr_name = Some(val.to_lowercase());
            } else if key == "value" {
                attr_val = Some(val);
            }
        }
        if let (Some(k), Some(v)) = (attr_name, attr_val) {
            match k.as_str() {
                "seeders" => *seeders = v.parse().ok(),
                "peers" => *peers = v.parse().ok(),
                "size" => *size_bytes = v.parse().ok(),
                "infohash" => *info_hash = Some(v.to_lowercase()),
                "magneturl" => {
                    if enclosure_url.is_none() && !v.is_empty() {
                        *enclosure_url = Some(v);
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_indexer(categories: Option<&str>) -> Indexer {
        Indexer {
            id: 1,
            name: "Prowlarr".to_string(),
            kind: "torznab".to_string(),
            url: "http://10.0.0.202:9696".to_string(),
            api_key: Some("secret".to_string()),
            categories: categories.map(ToString::to_string),
            priority: 100,
            enabled: true,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn prowlarr_categories_scope_filters_out_adult_and_respects_custom_override() {
        let idx = sample_indexer(None);
        assert_eq!(
            build_prowlarr_categories(&idx, TorznabSearchScope::from_media("movie", false)),
            vec!["2000"]
        );
        assert_eq!(
            build_prowlarr_categories(&idx, TorznabSearchScope::from_media("tv", false)),
            vec!["5000"]
        );
        assert_eq!(
            build_prowlarr_categories(&idx, TorznabSearchScope::from_media("tv", true)),
            vec!["5000"]
        );
        assert_eq!(
            build_prowlarr_categories(&idx, TorznabSearchScope::from_media("movie", true)),
            vec!["2000", "5000"]
        );
        assert_eq!(
            build_prowlarr_categories(&idx, TorznabSearchScope::Any),
            vec!["2000", "5000"]
        );

        let custom = sample_indexer(Some("2000, 5070"));
        assert_eq!(
            build_prowlarr_categories(&custom, TorznabSearchScope::Movie),
            vec!["2000", "5070"]
        );
    }
}
