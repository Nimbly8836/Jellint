use reqwest::Client;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::domain::TmdbSettings;
use crate::error::{AppError, AppResult};

const TMDB_BASE_URL: &str = "https://api.themoviedb.org/3";

#[derive(Clone)]
pub struct TmdbClient {
    http: Client,
    settings: TmdbSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbSummary {
    pub tmdb_id: i64,
    pub media_type: String,
    pub title: String,
    pub original_title: Option<String>,
    pub overview: String,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub release_date: Option<String>,
    pub vote_average: f64,
    pub is_anime: bool,
    #[serde(default)]
    pub in_library: bool,
    pub library_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbSeasonSummary {
    pub season_number: i64,
    pub name: String,
    pub episode_count: i64,
    pub air_date: Option<String>,
    pub poster_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbDetail {
    pub summary: TmdbSummary,
    pub genres: Vec<String>,
    pub seasons: Vec<TmdbSeasonSummary>,
}

#[derive(Debug, Deserialize)]
struct RawListResponse {
    results: Vec<RawItem>,
}

#[derive(Debug, Deserialize)]
struct RawItem {
    id: i64,
    media_type: Option<String>,
    title: Option<String>,
    name: Option<String>,
    original_title: Option<String>,
    original_name: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    vote_average: Option<f64>,
    #[serde(default)]
    genre_ids: Vec<i64>,
    #[serde(default)]
    origin_country: Vec<String>,
    original_language: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawGenre {
    id: i64,
    name: String,
}

#[derive(Debug, Deserialize)]
struct RawSeason {
    season_number: i64,
    name: String,
    episode_count: i64,
    air_date: Option<String>,
    poster_path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawDetail {
    id: i64,
    title: Option<String>,
    name: Option<String>,
    original_title: Option<String>,
    original_name: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    vote_average: Option<f64>,
    #[serde(default)]
    genres: Vec<RawGenre>,
    #[serde(default)]
    origin_country: Vec<String>,
    original_language: Option<String>,
    #[serde(default)]
    seasons: Vec<RawSeason>,
}

#[derive(Debug, Clone, Default)]
pub struct TmdbDiscoverFilter {
    pub sort_by: Option<String>,
    pub genre: Option<String>,
    pub language: Option<String>,
    pub year_from: Option<i32>,
    pub year_to: Option<i32>,
    pub min_rating: Option<f64>,
    pub page: u32,
}

impl TmdbClient {
    pub fn new(http: Client, settings: TmdbSettings) -> Self {
        Self { http, settings }
    }

    fn require_key(&self) -> AppResult<&str> {
        let key = self.settings.api_key.trim();
        if key.is_empty() {
            return Err(AppError::BadRequest(
                "TMDB API key is not configured".to_string(),
            ));
        }
        Ok(key)
    }

    pub async fn test_connection(&self) -> AppResult<String> {
        let key = self.require_key()?;
        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/configuration"))
            .query(&[("api_key", key)])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB API returned HTTP {}",
                resp.status()
            )));
        }
        Ok("TMDB v3 API connected".to_string())
    }

    pub async fn trending(&self, media_type: &str, page: u32) -> AppResult<Vec<TmdbSummary>> {
        let key = self.require_key()?;
        let kind = match media_type {
            "movie" | "tv" | "all" => media_type,
            _ => "all",
        };

        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/trending/{kind}/week"))
            .query(&[
                ("api_key", key),
                ("language", &self.settings.language),
                ("page", &page.to_string()),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB trending failed with HTTP {}",
                resp.status()
            )));
        }

        let body: RawListResponse = resp.json().await?;
        Ok(body
            .results
            .into_iter()
            .filter_map(|item| map_raw_item(item, if kind == "all" { None } else { Some(kind) }))
            .collect())
    }

    pub async fn search_multi(&self, query: &str, page: u32) -> AppResult<Vec<TmdbSummary>> {
        let key = self.require_key()?;
        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/search/multi"))
            .query(&[
                ("api_key", key),
                ("language", &self.settings.language),
                ("query", query),
                ("page", &page.to_string()),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB search failed with HTTP {}",
                resp.status()
            )));
        }

        let body: RawListResponse = resp.json().await?;
        Ok(body
            .results
            .into_iter()
            .filter_map(|item| map_raw_item(item, None))
            .collect())
    }

    pub async fn detail(&self, media_type: &str, tmdb_id: i64) -> AppResult<TmdbDetail> {
        let key = self.require_key()?;
        if media_type != "movie" && media_type != "tv" {
            return Err(AppError::BadRequest(format!(
                "invalid media_type: {media_type}"
            )));
        }

        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/{media_type}/{tmdb_id}"))
            .query(&[("api_key", key), ("language", &self.settings.language)])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB detail failed with HTTP {}",
                resp.status()
            )));
        }

        let raw: RawDetail = resp.json().await?;
        let is_animation = raw.genres.iter().any(|g| g.id == 16);
        let is_jp = raw.origin_country.iter().any(|c| c == "JP")
            || raw.original_language.as_deref() == Some("ja");

        let summary = TmdbSummary {
            tmdb_id: raw.id,
            media_type: media_type.to_string(),
            title: raw
                .title
                .or(raw.name)
                .unwrap_or_else(|| format!("TMDB #{tmdb_id}")),
            original_title: raw.original_title.or(raw.original_name),
            overview: raw.overview.unwrap_or_default(),
            poster_path: raw.poster_path,
            backdrop_path: raw.backdrop_path,
            release_date: raw.release_date.or(raw.first_air_date),
            vote_average: raw.vote_average.unwrap_or(0.0),
            is_anime: is_animation && is_jp,
            in_library: false,
            library_status: None,
        };

        Ok(TmdbDetail {
            summary,
            genres: raw.genres.into_iter().map(|g| g.name).collect(),
            seasons: raw
                .seasons
                .into_iter()
                .map(|s| TmdbSeasonSummary {
                    season_number: s.season_number,
                    name: s.name,
                    episode_count: s.episode_count,
                    air_date: s.air_date,
                    poster_path: s.poster_path,
                })
                .collect(),
        })
    }

    pub async fn recommendations(
        &self,
        media_type: &str,
        tmdb_id: i64,
        page: u32,
    ) -> AppResult<Vec<TmdbSummary>> {
        let key = self.require_key()?;
        if media_type != "movie" && media_type != "tv" {
            return Err(AppError::BadRequest(format!(
                "invalid media_type: {media_type}"
            )));
        }

        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/{media_type}/{tmdb_id}/recommendations"))
            .query(&[
                ("api_key", key),
                ("language", &self.settings.language),
                ("page", &page.to_string()),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB recommendations failed with HTTP {}",
                resp.status()
            )));
        }

        let body: RawListResponse = resp.json().await?;
        Ok(body
            .results
            .into_iter()
            .filter_map(|item| map_raw_item(item, Some(media_type)))
            .collect())
    }

    pub async fn top_rated(&self, media_type: &str, page: u32) -> AppResult<Vec<TmdbSummary>> {
        let key = self.require_key()?;
        let kind = if media_type == "tv" { "tv" } else { "movie" };
        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/{kind}/top_rated"))
            .query(&[
                ("api_key", key),
                ("language", &self.settings.language),
                ("page", &page.to_string()),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB top_rated failed with HTTP {}",
                resp.status()
            )));
        }

        let body: RawListResponse = resp.json().await?;
        Ok(body
            .results
            .into_iter()
            .filter_map(|item| map_raw_item(item, Some(kind)))
            .collect())
    }

    pub async fn discover_anime(&self, media_type: &str, page: u32) -> AppResult<Vec<TmdbSummary>> {
        let key = self.require_key()?;
        let kind = if media_type == "movie" { "movie" } else { "tv" };
        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/discover/{kind}"))
            .query(&[
                ("api_key", key),
                ("language", &self.settings.language),
                ("with_genres", "16"),
                ("with_original_language", "ja"),
                ("sort_by", "vote_average.desc"),
                ("vote_count.gte", if kind == "movie" { "300" } else { "200" }),
                ("page", &page.to_string()),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB discover anime failed with HTTP {}",
                resp.status()
            )));
        }

        let body: RawListResponse = resp.json().await?;
        Ok(body
            .results
            .into_iter()
            .filter_map(|item| map_raw_item(item, Some(kind)))
            .collect())
    }

    pub async fn discover_filtered(
        &self,
        media_type: &str,
        filter: &TmdbDiscoverFilter,
    ) -> AppResult<Vec<TmdbSummary>> {
        let key = self.require_key()?;
        let kind = if media_type == "tv" { "tv" } else { "movie" };
        let date_field = if kind == "tv" {
            "first_air_date"
        } else {
            "primary_release_date"
        };

        let sort_by = match filter.sort_by.as_deref() {
            Some("vote_average.desc") => "vote_average.desc".to_string(),
            Some("vote_count.desc") => "vote_count.desc".to_string(),
            Some("release_date.desc") => format!("{date_field}.desc"),
            Some("release_date.asc") => format!("{date_field}.asc"),
            _ => "popularity.desc".to_string(),
        };

        let page_str = filter.page.max(1).to_string();
        let mut params: Vec<(String, String)> = vec![
            ("api_key".into(), key.to_string()),
            ("language".into(), self.settings.language.clone()),
            ("sort_by".into(), sort_by.clone()),
            ("page".into(), page_str),
            ("include_adult".into(), "false".into()),
        ];

        if let Some(ref genre) = filter.genre {
            let trimmed = genre.trim();
            if !trimmed.is_empty() {
                params.push(("with_genres".into(), trimmed.to_string()));
            }
        }
        if let Some(ref lang) = filter.language {
            let trimmed = lang.trim();
            if !trimmed.is_empty() {
                params.push(("with_original_language".into(), trimmed.to_string()));
            }
        }
        if let Some(yf) = filter.year_from {
            params.push((format!("{date_field}.gte"), format!("{yf}-01-01")));
        }
        if let Some(yt) = filter.year_to {
            params.push((format!("{date_field}.lte"), format!("{yt}-12-31")));
        }
        if let Some(mr) = filter.min_rating {
            if mr > 0.0 {
                params.push(("vote_average.gte".into(), format!("{mr:.1}")));
            }
        }

        // Prevent obscure 1-vote titles from dominating rating/date sorts
        let needs_min_votes = sort_by == "vote_average.desc"
            || filter.min_rating.is_some_and(|r| r >= 6.0);
        if needs_min_votes {
            params.push((
                "vote_count.gte".into(),
                if kind == "tv" { "100" } else { "150" }.into(),
            ));
        }

        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/discover/{kind}"))
            .query(&params)
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB discover failed with HTTP {}",
                resp.status()
            )));
        }

        let body: RawListResponse = resp.json().await?;
        Ok(body
            .results
            .into_iter()
            .filter_map(|item| map_raw_item(item, Some(kind)))
            .collect())
    }
}

fn map_raw_item(raw: RawItem, forced_type: Option<&str>) -> Option<TmdbSummary> {
    let media_type = forced_type
        .map(ToString::to_string)
        .or(raw.media_type)
        .unwrap_or_else(|| "movie".to_string());

    if media_type != "movie" && media_type != "tv" {
        return None;
    }

    let is_animation = raw.genre_ids.contains(&16);
    let is_jp = raw.origin_country.iter().any(|c| c == "JP")
        || raw.original_language.as_deref() == Some("ja");

    Some(TmdbSummary {
        tmdb_id: raw.id,
        media_type,
        title: raw.title.or(raw.name)?,
        original_title: raw.original_title.or(raw.original_name),
        overview: raw.overview.unwrap_or_default(),
        poster_path: raw.poster_path,
        backdrop_path: raw.backdrop_path,
        release_date: raw.release_date.or(raw.first_air_date),
        vote_average: raw.vote_average.unwrap_or(0.0),
        is_anime: is_animation && is_jp,
        in_library: false,
        library_status: None,
    })
}
