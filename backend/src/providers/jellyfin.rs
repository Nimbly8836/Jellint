use std::collections::HashMap;

use reqwest::Client;
use serde::Deserialize;

use crate::domain::JellyfinSettings;
use crate::error::{AppError, AppResult};

#[derive(Clone)]
pub struct JellyfinClient {
    http: Client,
    settings: JellyfinSettings,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SystemInfo {
    server_name: Option<String>,
    version: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ItemsResponse {
    items: Vec<JellyfinItem>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct JellyfinItem {
    id: String,
    #[serde(rename = "Type")]
    item_type: String,
    #[serde(default)]
    provider_ids: HashMap<String, String>,
}

impl JellyfinClient {
    pub fn new(http: Client, settings: JellyfinSettings) -> Self {
        Self { http, settings }
    }

    fn base_url(&self) -> AppResult<String> {
        let base = self.settings.url.trim().trim_end_matches('/');
        if base.is_empty() {
            return Err(AppError::BadRequest(
                "Jellyfin URL is not configured".to_string(),
            ));
        }
        Ok(base.to_string())
    }

    pub async fn test_connection(&self) -> AppResult<String> {
        let base = self.base_url()?;
        let resp = self
            .http
            .get(format!("{base}/System/Info"))
            .header("X-Emby-Token", &self.settings.api_key)
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Jellyfin returned HTTP {}",
                resp.status()
            )));
        }

        let info: SystemInfo = resp.json().await?;
        Ok(format!(
            "{} ({})",
            info.server_name.unwrap_or_else(|| "Jellyfin".into()),
            info.version.unwrap_or_else(|| "unknown".into())
        ))
    }

    /// Returns a map of `(tmdb_id, media_type)` -> `jellyfin_item_id`.
    pub async fn fetch_library_tmdb_index(&self) -> AppResult<HashMap<(i64, String), String>> {
        let base = self.base_url()?;
        let resp = self
            .http
            .get(format!("{base}/Items"))
            .header("X-Emby-Token", &self.settings.api_key)
            .query(&[
                ("Recursive", "true"),
                ("IncludeItemTypes", "Movie,Series"),
                ("Fields", "ProviderIds"),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Jellyfin library query failed with HTTP {}",
                resp.status()
            )));
        }

        let body: ItemsResponse = resp.json().await?;
        let mut index = HashMap::new();

        for item in body.items {
            let media_type = match item.item_type.as_str() {
                "Movie" => "movie",
                "Series" => "tv",
                _ => continue,
            };
            if let Some(tmdb_str) = item.provider_ids.get("Tmdb") {
                if let Ok(tmdb_id) = tmdb_str.parse::<i64>() {
                    index.insert((tmdb_id, media_type.to_string()), item.id);
                }
            }
        }

        Ok(index)
    }

    pub async fn refresh_library(&self) -> AppResult<()> {
        let base = self.base_url()?;
        let resp = self
            .http
            .post(format!("{base}/Library/Refresh"))
            .header("X-Emby-Token", &self.settings.api_key)
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Jellyfin Library/Refresh failed with HTTP {}",
                resp.status()
            )));
        }
        Ok(())
    }
}
