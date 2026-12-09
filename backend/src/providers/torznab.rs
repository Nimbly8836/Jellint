use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Client;
use serde_json::Value;

use crate::domain::{Indexer, ReleaseCandidate};
use crate::engine::parser::parse_release_title;
use crate::error::{AppError, AppResult};

/// Queries a Prowlarr or Jackett endpoint.
/// - If `indexer.url` is a Prowlarr base URL (not ending with `/api` or returning HTML),
///   automatically uses Prowlarr's native aggregate search API (`/api/v1/search` with `X-Api-Key`).
/// - Otherwise queries standard Torznab XML (`t=search&q=...`).
pub async fn search_torznab(
    http: &Client,
    indexer: &Indexer,
    query: &str,
) -> AppResult<Vec<ReleaseCandidate>> {
    let trimmed = indexer.url.trim().trim_end_matches('/');
    let looks_like_torznab_api = trimmed.ends_with("/api")
        || trimmed.contains("/torznab")
        || trimmed.contains("t=search");

    if !looks_like_torznab_api {
        return search_prowlarr_v1(http, indexer, trimmed, query).await;
    }

    let mut req = http.get(&indexer.url).query(&[("t", "search"), ("q", query)]);

    if let Some(api_key) = indexer.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
        req = req.query(&[("apikey", api_key)]);
    }
    if let Some(cats) = indexer
        .categories
        .as_deref()
        .filter(|c| !c.trim().is_empty())
    {
        req = req.query(&[("cat", cats)]);
    }

    let resp = req.send().await?;
    if !resp.status().is_success() {
        return Err(AppError::Upstream(format!(
            "Torznab indexer '{}' returned HTTP {}",
            indexer.name,
            resp.status()
        )));
    }

    let xml = resp.text().await?;
    if xml.trim_start().starts_with("<!DOCTYPE html") || xml.trim_start().starts_with("<html") {
        return search_prowlarr_v1(http, indexer, trimmed, query).await;
    }
    parse_torznab_xml(&xml, indexer)
}

async fn search_prowlarr_v1(
    http: &Client,
    indexer: &Indexer,
    base_url: &str,
    query: &str,
) -> AppResult<Vec<ReleaseCandidate>> {
    let mut req = http
        .get(format!("{base_url}/api/v1/search"))
        .query(&[("query", query), ("type", "search")]);

    if let Some(api_key) = indexer.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
        req = req.header("X-Api-Key", api_key);
    }

    let resp = req.send().await?;
    if !resp.status().is_success() {
        return Err(AppError::Upstream(format!(
            "Prowlarr API '{}' returned HTTP {} (请检查 API Key 或地址)",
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
