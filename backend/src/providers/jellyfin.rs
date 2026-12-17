use std::collections::{HashMap, HashSet};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::domain::JellyfinSettings;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JellyfinBoxSet {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JellyfinLibrary {
    pub id: String,
    pub name: String,
    pub collection_type: Option<String>,
    pub locations: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawVirtualFolder {
    item_id: Option<String>,
    name: String,
    collection_type: Option<String>,
    #[serde(default)]
    locations: Vec<String>,
}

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
    #[serde(default)]
    items: Vec<JellyfinRawItem>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct JellyfinRawItem {
    id: String,
    name: String,
    original_title: Option<String>,
    #[serde(rename = "Type")]
    item_type: String,
    production_year: Option<i64>,
    overview: Option<String>,
    path: Option<String>,
    series_id: Option<String>,
    parent_index_number: Option<i64>,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default)]
    provider_ids: HashMap<String, String>,
    #[serde(default)]
    media_streams: Vec<JellyfinMediaStream>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct JellyfinMediaStream {
    #[serde(rename = "Type")]
    stream_type: String,
    language: Option<String>,
    display_title: Option<String>,
    codec: Option<String>,
    #[serde(default)]
    is_external: bool,
    path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SyncedJellyfinItem {
    pub jellyfin_id: String,
    pub tmdb_id: i64,
    pub media_type: String, // "movie" | "tv"
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub library_path: Option<String>,
    pub is_anime: bool,
    pub subtitle_status: String, // "embedded" | "external" | "llm" | "missing" | "unknown"
    pub subtitle_summary: String,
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

    pub async fn list_libraries(&self) -> AppResult<Vec<JellyfinLibrary>> {
        let base = self.base_url()?;
        let resp = self
            .http
            .get(format!("{base}/Library/VirtualFolders"))
            .header("X-Emby-Token", &self.settings.api_key)
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Jellyfin VirtualFolders query failed with HTTP {}",
                resp.status()
            )));
        }

        let raw: Vec<RawVirtualFolder> = resp.json().await?;
        Ok(raw
            .into_iter()
            .filter_map(|f| {
                let id = f.item_id?;
                Some(JellyfinLibrary {
                    id,
                    name: f.name,
                    collection_type: f.collection_type,
                    locations: f.locations,
                })
            })
            .collect())
    }

    /// Fetches all Movies & Series from non-excluded Jellyfin libraries along with subtitle stream audits
    /// (aggregating episode subtitle tracks for Series).
    pub async fn fetch_library_catalog(
        &self,
        excluded_library_ids: &[String],
    ) -> AppResult<Vec<SyncedJellyfinItem>> {
        let base = self.base_url()?;
        let excluded_set: HashSet<&str> = excluded_library_ids.iter().map(String::as_str).collect();

        let mut raw_items: Vec<JellyfinRawItem> = Vec::new();
        let mut raw_episodes: Vec<JellyfinRawItem> = Vec::new();

        if excluded_set.is_empty() {
            let resp = self
                .http
                .get(format!("{base}/Items"))
                .header("X-Emby-Token", &self.settings.api_key)
                .query(&[
                    ("Recursive", "true"),
                    ("IncludeItemTypes", "Movie,Series"),
                    (
                        "Fields",
                        "ProviderIds,Path,MediaStreams,Overview,OriginalTitle,Genres",
                    ),
                ])
                .send()
                .await?;

            if !resp.status().is_success() {
                return Err(AppError::Upstream(format!(
                    "Jellyfin library query failed with HTTP {}",
                    resp.status()
                )));
            }
            raw_items = resp.json::<ItemsResponse>().await?.items;

            if let Ok(r) = self
                .http
                .get(format!("{base}/Items"))
                .header("X-Emby-Token", &self.settings.api_key)
                .query(&[
                    ("Recursive", "true"),
                    ("IncludeItemTypes", "Episode"),
                    ("Fields", "MediaStreams,Path"),
                ])
                .send()
                .await
            {
                if r.status().is_success() {
                    if let Ok(ep_body) = r.json::<ItemsResponse>().await {
                        raw_episodes = ep_body.items;
                    }
                }
            }
        } else {
            let libs = self.list_libraries().await?;
            let mut seen_ids = HashSet::new();
            let mut seen_ep_ids = HashSet::new();

            for lib in libs {
                if excluded_set.contains(lib.id.as_str()) {
                    continue;
                }
                let resp = self
                    .http
                    .get(format!("{base}/Items"))
                    .header("X-Emby-Token", &self.settings.api_key)
                    .query(&[
                        ("ParentId", lib.id.as_str()),
                        ("Recursive", "true"),
                        ("IncludeItemTypes", "Movie,Series"),
                        (
                            "Fields",
                            "ProviderIds,Path,MediaStreams,Overview,OriginalTitle,Genres",
                        ),
                    ])
                    .send()
                    .await?;

                if resp.status().is_success() {
                    if let Ok(body) = resp.json::<ItemsResponse>().await {
                        for item in body.items {
                            if seen_ids.insert(item.id.clone()) {
                                raw_items.push(item);
                            }
                        }
                    }
                }

                if let Ok(r) = self
                    .http
                    .get(format!("{base}/Items"))
                    .header("X-Emby-Token", &self.settings.api_key)
                    .query(&[
                        ("ParentId", lib.id.as_str()),
                        ("Recursive", "true"),
                        ("IncludeItemTypes", "Episode"),
                        ("Fields", "MediaStreams,Path"),
                    ])
                    .send()
                    .await
                {
                    if r.status().is_success() {
                        if let Ok(ep_body) = r.json::<ItemsResponse>().await {
                            for ep in ep_body.items {
                                if seen_ep_ids.insert(ep.id.clone()) {
                                    raw_episodes.push(ep);
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut series_ep_stats: HashMap<String, SeriesSubStats> = HashMap::new();
        for ep in raw_episodes {
            // Skip Season 0 / Specials and bonus extras (OP/ED/Menu/SP/特典映像/Easter Egg)
            if ep.parent_index_number == Some(0) {
                continue;
            }
            if ep
                .path
                .as_deref()
                .is_some_and(|p| crate::engine::organizer::is_sample_or_extra(std::path::Path::new(p)))
            {
                continue;
            }
            if let Some(series_id) = ep.series_id {
                let (status, _) = analyze_subtitle_streams(&ep.media_streams);
                let entry = series_ep_stats.entry(series_id).or_default();
                entry.total += 1;
                match status.as_str() {
                    "embedded" => entry.embedded += 1,
                    "external" => entry.external += 1,
                    "llm" => entry.llm += 1,
                    _ => entry.missing += 1,
                }
            }
        }

        let mut out = Vec::new();
        for item in raw_items {
            let media_type = match item.item_type.as_str() {
                "Movie" => "movie",
                "Series" => "tv",
                _ => continue,
            };

            let Some(tmdb_id) = item
                .provider_ids
                .get("Tmdb")
                .and_then(|s| s.parse::<i64>().ok())
            else {
                // Skip items without a TMDB ID for now (could be surfaced in unmatched later)
                continue;
            };

            let is_anime = item.genres.iter().any(|g| {
                let gl = g.to_lowercase();
                gl == "anime" || gl == "animation" || g.contains("动画") || g.contains("动漫")
            }) && item
                .path
                .as_deref()
                .map(|p| {
                    let pl = p.to_lowercase();
                    pl.contains("anime")
                        || p.contains("番")
                        || p.contains("动漫")
                        || has_japanese_chars(item.original_title.as_deref().unwrap_or(""))
                })
                .unwrap_or_else(|| {
                    has_japanese_chars(item.original_title.as_deref().unwrap_or(""))
                });

            let (subtitle_status, subtitle_summary) = if media_type == "movie" {
                analyze_subtitle_streams(&item.media_streams)
            } else if let Some(stats) = series_ep_stats.get(&item.id) {
                stats.summarize()
            } else {
                ("unknown".to_string(), "未检测到剧集媒体流".to_string())
            };

            out.push(SyncedJellyfinItem {
                jellyfin_id: item.id,
                tmdb_id,
                media_type: media_type.to_string(),
                title: item.name,
                original_title: item.original_title,
                year: item.production_year,
                overview: item.overview,
                library_path: item.path,
                is_anime,
                subtitle_status,
                subtitle_summary,
            });
        }

        Ok(out)
    }

    /// Triggers a targeted `Default` metadata/subtitle refresh on a single Jellyfin item
    /// (serialized via process-wide lock so batch season uploads are never dropped by Jellyfin).
    pub async fn refresh_item(&self, item_id: &str) -> AppResult<()> {
        static REFRESH_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> =
            std::sync::OnceLock::new();
        let _guard = REFRESH_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;

        let base = self.base_url()?;
        let clean_id = item_id.trim();
        if clean_id.is_empty() {
            return self.refresh_library().await;
        }
        let resp = self
            .http
            .post(format!("{base}/Items/{clean_id}/Refresh"))
            .header("X-Emby-Token", &self.settings.api_key)
            .query(&[
                ("Recursive", "true"),
                ("MetadataRefreshMode", "Default"),
                ("ImageRefreshMode", "Default"),
                ("ReplaceAllMetadata", "false"),
                ("ReplaceAllImages", "false"),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Jellyfin Item/{clean_id}/Refresh failed with HTTP {}",
                resp.status()
            )));
        }
        Ok(())
    }

    /// Prefers targeted item refresh when `jellyfin_item_id` is known, falling back to full library scan.
    pub async fn refresh_item_or_library(&self, item_id: Option<&str>) -> AppResult<()> {
        if let Some(id) = item_id.map(str::trim).filter(|s| !s.is_empty()) {
            if self.refresh_item(id).await.is_ok() {
                return Ok(());
            }
        }
        self.refresh_library().await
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

    /// Lists existing BoxSet collections on the Jellyfin server.
    pub async fn list_collections(&self) -> AppResult<Vec<JellyfinBoxSet>> {
        let base = self.base_url()?;
        let resp = self
            .http
            .get(format!("{base}/Items"))
            .header("X-Emby-Token", &self.settings.api_key)
            .query(&[
                ("IncludeItemTypes", "BoxSet"),
                ("Recursive", "true"),
                ("Fields", "Path"),
            ])
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Jellyfin list BoxSets failed with HTTP {}",
                resp.status()
            )));
        }
        let body: ItemsResponse = resp.json().await?;
        Ok(body
            .items
            .into_iter()
            .map(|it| JellyfinBoxSet {
                id: it.id,
                name: it.name,
            })
            .collect())
    }

    /// Lists Jellyfin item IDs already inside a BoxSet collection.
    pub async fn list_collection_item_ids(&self, collection_id: &str) -> AppResult<HashSet<String>> {
        let base = self.base_url()?;
        let resp = self
            .http
            .get(format!("{base}/Items"))
            .header("X-Emby-Token", &self.settings.api_key)
            .query(&[("ParentId", collection_id)])
            .send()
            .await?;
        if !resp.status().is_success() {
            return Ok(HashSet::new());
        }
        let body: ItemsResponse = resp.json().await?;
        Ok(body.items.into_iter().map(|it| it.id).collect())
    }

    /// Idempotently creates or updates a Jellyfin BoxSet collection with the given `item_ids`.
    /// Returns `(collection_id, created_new, added_item_count)`.
    pub async fn upsert_collection(
        &self,
        name: &str,
        item_ids: &[String],
        existing: &[JellyfinBoxSet],
    ) -> AppResult<(String, bool, usize)> {
        let base = self.base_url()?;
        let unique_ids: Vec<String> = {
            let mut seen = HashSet::new();
            item_ids
                .iter()
                .filter(|id| !id.trim().is_empty() && seen.insert((*id).clone()))
                .cloned()
                .collect()
        };
        if unique_ids.is_empty() {
            return Err(AppError::BadRequest("合集内没有已同步的 Jellyfin 条目".into()));
        }

        if let Some(found) = existing
            .iter()
            .find(|b| b.name.trim().eq_ignore_ascii_case(name.trim()))
        {
            let already = self.list_collection_item_ids(&found.id).await.unwrap_or_default();
            let missing: Vec<String> = unique_ids
                .into_iter()
                .filter(|id| !already.contains(id))
                .collect();
            if missing.is_empty() {
                return Ok((found.id.clone(), false, 0));
            }
            let ids_csv = missing.join(",");
            let resp = self
                .http
                .post(format!("{base}/Collections/{}/Items", found.id))
                .header("X-Emby-Token", &self.settings.api_key)
                .query(&[("Ids", ids_csv.as_str())])
                .send()
                .await?;
            if !resp.status().is_success() {
                return Err(AppError::Upstream(format!(
                    "向 Jellyfin 合集《{name}》追加条目失败：HTTP {}",
                    resp.status()
                )));
            }
            return Ok((found.id.clone(), false, missing.len()));
        }

        let ids_csv = unique_ids.join(",");
        let resp = self
            .http
            .post(format!("{base}/Collections"))
            .header("X-Emby-Token", &self.settings.api_key)
            .query(&[("Name", name.trim()), ("Ids", ids_csv.as_str())])
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "创建 Jellyfin 合集《{name}》失败：HTTP {}",
                resp.status()
            )));
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct CreateResp {
            id: Option<String>,
        }
        let created_id = resp
            .json::<CreateResp>()
            .await
            .ok()
            .and_then(|r| r.id)
            .unwrap_or_default();
        Ok((created_id, true, unique_ids.len()))
    }
}

#[derive(Default)]
struct SeriesSubStats {
    total: usize,
    embedded: usize,
    external: usize,
    llm: usize,
    missing: usize,
}

impl SeriesSubStats {
    fn summarize(&self) -> (String, String) {
        if self.total == 0 {
            return ("unknown".to_string(), "无剧集".to_string());
        }
        let covered = self.embedded + self.external + self.llm;
        if self.missing > 0 {
            (
                "missing".to_string(),
                format!("缺中字 {}/{} 集（已覆盖 {} 集）", self.missing, self.total, covered),
            )
        } else if self.llm > 0 && self.embedded == 0 && self.external == 0 {
            ("llm".to_string(), format!("LLM 双语 {}/{} 集", self.llm, self.total))
        } else if self.external >= self.embedded {
            (
                "external".to_string(),
                format!(
                    "已覆盖 {}/{} 集（外挂 {} / 内封 {}）",
                    covered, self.total, self.external, self.embedded
                ),
            )
        } else {
            (
                "embedded".to_string(),
                format!(
                    "已覆盖 {}/{} 集（内封 {} / 外挂 {}）",
                    covered, self.total, self.embedded, self.external
                ),
            )
        }
    }
}

fn is_chinese_stream(s: &JellyfinMediaStream) -> bool {
    let lang = s.language.as_deref().unwrap_or("").to_lowercase();
    let title = s.display_title.as_deref().unwrap_or("").to_lowercase();
    let path = s.path.as_deref().unwrap_or("").to_lowercase();

    matches!(
        lang.as_str(),
        "chi" | "zho" | "zh" | "zh-cn" | "zh-tw" | "zh-hans" | "zh-hant" | "chs" | "cht"
    ) || title.contains("chinese")
        || title.contains("中")
        || title.contains("简")
        || title.contains("繁")
        || title.contains("chs")
        || title.contains("cht")
        || path.contains(".zh")
        || path.contains(".zho")
        || path.contains(".chi")
        || path.contains(".chs")
        || path.contains(".cht")
        || path.contains(".sc.")
        || path.contains(".tc.")
        || path.contains(".cn.")
        || path.contains(".llm.")
}

fn analyze_subtitle_streams(streams: &[JellyfinMediaStream]) -> (String, String) {
    let subs: Vec<_> = streams
        .iter()
        .filter(|s| s.stream_type.eq_ignore_ascii_case("Subtitle"))
        .collect();

    if subs.is_empty() {
        return ("missing".to_string(), "无任何字幕轨道".to_string());
    }

    let mut has_embedded_zh = false;
    let mut has_external_zh = false;
    let mut has_llm_zh = false;
    let mut other_text_langs: Vec<String> = Vec::new();

    for s in &subs {
        if is_chinese_stream(s) {
            let is_llm = s
                .path
                .as_deref()
                .map(|p| p.to_lowercase().contains(".llm."))
                .unwrap_or(false);
            if is_llm {
                has_llm_zh = true;
            } else if s.is_external {
                has_external_zh = true;
            } else {
                has_embedded_zh = true;
            }
        } else {
            let codec = s.codec.as_deref().unwrap_or("").to_lowercase();
            let is_text = matches!(codec.as_str(), "ass" | "ssa" | "subrip" | "srt" | "webvtt");
            if is_text {
                let lang = s
                    .language
                    .clone()
                    .unwrap_or_else(|| "und".to_string())
                    .to_uppercase();
                if !other_text_langs.contains(&lang) {
                    other_text_langs.push(lang);
                }
            }
        }
    }

    if has_external_zh {
        ("external".to_string(), "已有外挂中文字幕".to_string())
    } else if has_embedded_zh {
        ("embedded".to_string(), "已有内封中文字幕".to_string())
    } else if has_llm_zh {
        ("llm".to_string(), "已有 LLM 双语中字（可被人工字幕升级）".to_string())
    } else if !other_text_langs.is_empty() {
        (
            "missing".to_string(),
            format!(
                "缺中字（含 {} 软字幕，可直接 LLM 翻译）",
                other_text_langs.join("/")
            ),
        )
    } else {
        (
            "missing".to_string(),
            format!("缺中字（共 {} 条非中文/图形字幕）", subs.len()),
        )
    }
}

fn has_japanese_chars(text: &str) -> bool {
    text.chars()
        .any(|c| ('\u{3040}'..='\u{30FF}').contains(&c))
}
