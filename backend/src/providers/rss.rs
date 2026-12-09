use reqwest::Client;

use crate::domain::{Indexer, ReleaseCandidate};
use crate::error::{AppError, AppResult};
use crate::providers::torznab::parse_torznab_xml;

/// Fetches and parses a generic RSS feed (e.g., Mikan, Nyaa, DMHY anime fansub feeds).
/// Reuses the Torznab/RSS XML parser and optionally filters by query substring.
pub async fn fetch_rss(
    http: &Client,
    indexer: &Indexer,
    query: Option<&str>,
) -> AppResult<Vec<ReleaseCandidate>> {
    let resp = http.get(&indexer.url).send().await?;
    if !resp.status().is_success() {
        return Err(AppError::Upstream(format!(
            "RSS feed '{}' returned HTTP {}",
            indexer.name,
            resp.status()
        )));
    }

    let xml = resp.text().await?;
    let mut items = parse_torznab_xml(&xml, indexer)?;

    if let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) {
        let needle = q.to_lowercase();
        items.retain(|item| item.title.to_lowercase().contains(&needle));
    }

    Ok(items)
}
