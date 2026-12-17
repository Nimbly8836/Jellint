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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TmdbEpisodeSummary {
    pub episode_number: i32,
    pub name: String,
    pub air_date: Option<String>,
}

/// Multilingual title bundle resolved from TMDB (`en-US` + `translations` + `alternative_titles` + `external_ids`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TmdbMultilingualTitles {
    pub en_title: Option<String>,
    pub zh_cn_title: Option<String>,
    pub zh_tw_title: Option<String>,
    pub original_title: Option<String>,
    #[serde(default)]
    pub alt_titles: Vec<String>,
    pub imdb_id: Option<String>,
    /// Distinctive non-generic TMDB season arc names (e.g. Bleach S17 -> "Thousand-Year Blood War").
    #[serde(default)]
    pub season_names: std::collections::HashMap<i32, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbGenre {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbStudio {
    pub id: i64,
    pub name: String,
    pub logo_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbPersonCredit {
    pub id: i64,
    pub name: String,
    pub role: Option<String>,
    pub department: Option<String>,
    pub profile_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbPersonSummary {
    pub id: i64,
    pub name: String,
    pub known_for_department: Option<String>,
    pub profile_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbPersonCreditWork {
    #[serde(flatten)]
    pub summary: TmdbSummary,
    pub credit_role: String,
    pub role_kind: String, // "crew" | "cast"
    pub popularity: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbPersonFilmography {
    pub id: i64,
    pub name: String,
    pub known_for_department: Option<String>,
    pub birthday: Option<String>,
    pub place_of_birth: Option<String>,
    pub biography: String,
    pub profile_path: Option<String>,
    pub works: Vec<TmdbPersonCreditWork>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbCollectionRef {
    pub id: i64,
    pub name: String,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbCollectionDetail {
    pub id: i64,
    pub name: String,
    pub overview: String,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub parts: Vec<TmdbSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TmdbDetail {
    pub summary: TmdbSummary,
    pub genres: Vec<String>,
    pub genre_items: Vec<TmdbGenre>,
    pub runtime: Option<i64>,
    pub tagline: Option<String>,
    pub status: Option<String>,
    pub vote_count: i64,
    pub countries: Vec<String>,
    pub studios: Vec<TmdbStudio>,
    pub directors: Vec<TmdbPersonCredit>,
    pub writers: Vec<TmdbPersonCredit>,
    pub cast: Vec<TmdbPersonCredit>,
    pub number_of_seasons: Option<i64>,
    pub number_of_episodes: Option<i64>,
    pub seasons: Vec<TmdbSeasonSummary>,
    pub belongs_to_collection: Option<TmdbCollectionRef>,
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
struct RawCompany {
    id: i64,
    name: String,
    logo_path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawCountry {
    name: String,
}

#[derive(Debug, Deserialize)]
struct RawCreator {
    id: i64,
    name: String,
    profile_path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawCastMember {
    id: i64,
    name: String,
    character: Option<String>,
    profile_path: Option<String>,
    #[serde(default)]
    order: i64,
}

#[derive(Debug, Deserialize)]
struct RawCrewMember {
    id: i64,
    name: String,
    job: Option<String>,
    department: Option<String>,
    profile_path: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct RawCredits {
    #[serde(default)]
    cast: Vec<RawCastMember>,
    #[serde(default)]
    crew: Vec<RawCrewMember>,
}

#[derive(Debug, Deserialize)]
struct RawDetail {
    id: i64,
    title: Option<String>,
    name: Option<String>,
    original_title: Option<String>,
    original_name: Option<String>,
    overview: Option<String>,
    tagline: Option<String>,
    status: Option<String>,
    runtime: Option<i64>,
    #[serde(default)]
    episode_run_time: Vec<i64>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: i64,
    #[serde(default)]
    genres: Vec<RawGenre>,
    #[serde(default)]
    origin_country: Vec<String>,
    original_language: Option<String>,
    #[serde(default)]
    production_countries: Vec<RawCountry>,
    #[serde(default)]
    production_companies: Vec<RawCompany>,
    #[serde(default)]
    networks: Vec<RawCompany>,
    #[serde(default)]
    created_by: Vec<RawCreator>,
    number_of_seasons: Option<i64>,
    number_of_episodes: Option<i64>,
    #[serde(default)]
    seasons: Vec<RawSeason>,
    belongs_to_collection: Option<TmdbCollectionRef>,
    credits: Option<RawCredits>,
}

#[derive(Debug, Deserialize)]
struct RawPersonSearchList {
    results: Vec<RawPersonSearchItem>,
}

#[derive(Debug, Deserialize)]
struct RawPersonSearchItem {
    id: i64,
    name: String,
    known_for_department: Option<String>,
    profile_path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawPersonCreditItem {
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
    popularity: f64,
    #[serde(default)]
    genre_ids: Vec<i64>,
    #[serde(default)]
    origin_country: Vec<String>,
    original_language: Option<String>,
    character: Option<String>,
    job: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct RawPersonCombinedCredits {
    #[serde(default)]
    cast: Vec<RawPersonCreditItem>,
    #[serde(default)]
    crew: Vec<RawPersonCreditItem>,
}

#[derive(Debug, Deserialize)]
struct RawPersonDetail {
    id: i64,
    name: String,
    known_for_department: Option<String>,
    birthday: Option<String>,
    place_of_birth: Option<String>,
    biography: Option<String>,
    profile_path: Option<String>,
    combined_credits: Option<RawPersonCombinedCredits>,
}

#[derive(Debug, Clone, Default)]
pub struct TmdbDiscoverFilter {
    pub sort_by: Option<String>,
    pub genre: Option<String>,
    pub company: Option<String>,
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
            .query(&[
                ("api_key", key),
                ("language", &self.settings.language),
                ("append_to_response", "credits"),
            ])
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

        let genre_items: Vec<TmdbGenre> = raw
            .genres
            .iter()
            .map(|g| TmdbGenre {
                id: g.id,
                name: g.name.clone(),
            })
            .collect();
        let genres: Vec<String> = raw.genres.into_iter().map(|g| g.name).collect();

        let runtime = raw
            .runtime
            .or_else(|| raw.episode_run_time.first().copied())
            .filter(|r| *r > 0);

        let countries: Vec<String> = if !raw.production_countries.is_empty() {
            raw.production_countries
                .into_iter()
                .map(|c| c.name)
                .take(4)
                .collect()
        } else {
            raw.origin_country
        };

        let mut studios: Vec<TmdbStudio> = raw
            .production_companies
            .into_iter()
            .chain(raw.networks.into_iter())
            .map(|c| TmdbStudio {
                id: c.id,
                name: c.name,
                logo_path: c.logo_path,
            })
            .collect();
        // Deduplicate studios by id
        let mut seen_studios = std::collections::HashSet::new();
        studios.retain(|s| seen_studios.insert(s.id));
        studios.truncate(6);

        let credits = raw.credits.unwrap_or_default();

        // Directors / Creators
        let mut directors: Vec<TmdbPersonCredit> = Vec::new();
        let mut seen_directors = std::collections::HashSet::new();
        for c in raw.created_by {
            if seen_directors.insert(c.id) {
                directors.push(TmdbPersonCredit {
                    id: c.id,
                    name: c.name,
                    role: Some("主创".to_string()),
                    department: Some("Directing".to_string()),
                    profile_path: c.profile_path,
                });
            }
        }
        for c in &credits.crew {
            let job = c.job.as_deref().unwrap_or("");
            if matches!(job, "Director" | "Series Director" | "Chief Director")
                && seen_directors.insert(c.id)
            {
                directors.push(TmdbPersonCredit {
                    id: c.id,
                    name: c.name.clone(),
                    role: Some("导演".to_string()),
                    department: c.department.clone(),
                    profile_path: c.profile_path.clone(),
                });
            }
        }
        directors.truncate(6);

        // Writers
        let mut writers: Vec<TmdbPersonCredit> = Vec::new();
        let mut seen_writers = std::collections::HashSet::new();
        for c in &credits.crew {
            let job = c.job.as_deref().unwrap_or("");
            if matches!(
                job,
                "Screenplay" | "Writer" | "Story" | "Original Story" | "Series Composition"
            ) && seen_writers.insert(c.id)
            {
                writers.push(TmdbPersonCredit {
                    id: c.id,
                    name: c.name.clone(),
                    role: Some(match job {
                        "Series Composition" => "系列构成".to_string(),
                        "Original Story" => "原作".to_string(),
                        _ => "编剧".to_string(),
                    }),
                    department: c.department.clone(),
                    profile_path: c.profile_path.clone(),
                });
            }
        }
        writers.truncate(5);

        // Cast sorted by billing order
        let mut raw_cast = credits.cast;
        raw_cast.sort_by_key(|c| c.order);
        let mut seen_cast = std::collections::HashSet::new();
        let cast: Vec<TmdbPersonCredit> = raw_cast
            .into_iter()
            .filter(|c| seen_cast.insert(c.id))
            .take(12)
            .map(|c| TmdbPersonCredit {
                id: c.id,
                name: c.name,
                role: c.character.filter(|ch| !ch.trim().is_empty()),
                department: Some("Acting".to_string()),
                profile_path: c.profile_path,
            })
            .collect();

        Ok(TmdbDetail {
            summary,
            genres,
            genre_items,
            runtime,
            tagline: raw.tagline.filter(|t| !t.trim().is_empty()),
            status: raw.status,
            vote_count: raw.vote_count,
            countries,
            studios,
            directors,
            writers,
            cast,
            number_of_seasons: raw.number_of_seasons,
            number_of_episodes: raw.number_of_episodes,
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
            belongs_to_collection: raw.belongs_to_collection,
        })
    }

    /// Fetches a TMDB official movie collection (`GET /collection/{collection_id}`),
    /// returning all parts sorted chronologically by release date.
    pub async fn collection(&self, collection_id: i64) -> AppResult<TmdbCollectionDetail> {
        let key = self.require_key()?;
        if collection_id <= 0 {
            return Err(AppError::BadRequest(format!(
                "invalid collection_id: {collection_id}"
            )));
        }

        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/collection/{collection_id}"))
            .timeout(std::time::Duration::from_secs(10))
            .query(&[
                ("api_key", key),
                ("language", self.settings.language.as_str()),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB collection #{collection_id} failed with HTTP {}",
                resp.status()
            )));
        }

        #[derive(Deserialize)]
        struct RawCollection {
            id: i64,
            name: String,
            overview: Option<String>,
            poster_path: Option<String>,
            backdrop_path: Option<String>,
            #[serde(default)]
            parts: Vec<RawItem>,
        }

        let raw: RawCollection = resp.json().await?;
        let mut parts: Vec<TmdbSummary> = raw
            .parts
            .into_iter()
            .filter_map(|item| map_raw_item(item, Some("movie")))
            .collect();

        parts.sort_by(|a, b| {
            let da = a.release_date.as_deref().filter(|s| !s.is_empty()).unwrap_or("9999-99-99");
            let db = b.release_date.as_deref().filter(|s| !s.is_empty()).unwrap_or("9999-99-99");
            da.cmp(db).then_with(|| a.title.cmp(&b.title))
        });

        Ok(TmdbCollectionDetail {
            id: raw.id,
            name: raw.name,
            overview: raw.overview.unwrap_or_default(),
            poster_path: raw.poster_path,
            backdrop_path: raw.backdrop_path,
            parts,
        })
    }

    pub async fn search_people(&self, query: &str) -> AppResult<Vec<TmdbPersonSummary>> {
        let key = self.require_key()?;
        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/search/person"))
            .query(&[
                ("api_key", key),
                ("language", &self.settings.language),
                ("query", query),
                ("page", "1"),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB person search failed with HTTP {}",
                resp.status()
            )));
        }

        let body: RawPersonSearchList = resp.json().await?;
        Ok(body
            .results
            .into_iter()
            .take(6)
            .map(|p| TmdbPersonSummary {
                id: p.id,
                name: p.name,
                known_for_department: p.known_for_department,
                profile_path: p.profile_path,
            })
            .collect())
    }

    pub async fn person_filmography(&self, person_id: i64) -> AppResult<TmdbPersonFilmography> {
        let key = self.require_key()?;
        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/person/{person_id}"))
            .query(&[
                ("api_key", key),
                ("language", &self.settings.language),
                ("append_to_response", "combined_credits"),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB person detail failed with HTTP {}",
                resp.status()
            )));
        }

        let raw: RawPersonDetail = resp.json().await?;
        let combined = raw.combined_credits.unwrap_or_default();

        // Merge crew & cast works, deduplicating by (tmdb_id, media_type, role_kind)
        let mut works_map: std::collections::HashMap<(i64, String, String), TmdbPersonCreditWork> =
            std::collections::HashMap::new();

        let map_credit = |item: RawPersonCreditItem, role_kind: &str| -> Option<TmdbPersonCreditWork> {
            let media_type = item.media_type.unwrap_or_else(|| "movie".to_string());
            if media_type != "movie" && media_type != "tv" {
                return None;
            }
            let title = item.title.or(item.name)?;
            let is_animation = item.genre_ids.contains(&16);
            let is_jp = item.origin_country.iter().any(|c| c == "JP")
                || item.original_language.as_deref() == Some("ja");
            let credit_role = if role_kind == "crew" {
                match item.job.as_deref().unwrap_or("") {
                    "Director" | "Series Director" | "Chief Director" => "导演".to_string(),
                    "Screenplay" | "Writer" => "编剧".to_string(),
                    "Original Story" | "Story" => "原作 / 故事".to_string(),
                    "Producer" | "Executive Producer" => "制片".to_string(),
                    other if !other.is_empty() => other.to_string(),
                    _ => "主创".to_string(),
                }
            } else {
                item.character
                    .filter(|c| !c.trim().is_empty())
                    .unwrap_or_else(|| "演员 / 配音".to_string())
            };

            Some(TmdbPersonCreditWork {
                summary: TmdbSummary {
                    tmdb_id: item.id,
                    media_type,
                    title,
                    original_title: item.original_title.or(item.original_name),
                    overview: item.overview.unwrap_or_default(),
                    poster_path: item.poster_path,
                    backdrop_path: item.backdrop_path,
                    release_date: item.release_date.or(item.first_air_date),
                    vote_average: item.vote_average.unwrap_or(0.0),
                    is_anime: is_animation && is_jp,
                    in_library: false,
                    library_status: None,
                },
                credit_role,
                role_kind: role_kind.to_string(),
                popularity: item.popularity,
            })
        };

        for item in combined.crew {
            let job = item.job.as_deref().unwrap_or("");
            // Keep key creative credits so filmography stays high-signal
            if !matches!(
                job,
                "Director"
                    | "Series Director"
                    | "Chief Director"
                    | "Screenplay"
                    | "Writer"
                    | "Story"
                    | "Original Story"
                    | "Series Composition"
                    | "Producer"
                    | "Executive Producer"
                    | "Creator"
            ) {
                continue;
            }
            if let Some(work) = map_credit(item, "crew") {
                let key = (
                    work.summary.tmdb_id,
                    work.summary.media_type.clone(),
                    "crew".to_string(),
                );
                works_map
                    .entry(key)
                    .and_modify(|existing| {
                        if work.credit_role == "导演" {
                            existing.credit_role = "导演".to_string();
                        }
                    })
                    .or_insert(work);
            }
        }

        for item in combined.cast {
            if let Some(work) = map_credit(item, "cast") {
                let key = (
                    work.summary.tmdb_id,
                    work.summary.media_type.clone(),
                    "cast".to_string(),
                );
                works_map.entry(key).or_insert(work);
            }
        }

        let mut works: Vec<TmdbPersonCreditWork> = works_map.into_values().collect();
        works.sort_by(|a, b| {
            b.popularity
                .partial_cmp(&a.popularity)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        works.truncate(80);

        Ok(TmdbPersonFilmography {
            id: raw.id,
            name: raw.name,
            known_for_department: raw.known_for_department,
            birthday: raw.birthday,
            place_of_birth: raw.place_of_birth,
            biography: raw.biography.unwrap_or_default(),
            profile_path: raw.profile_path,
            works,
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
        if let Some(ref company) = filter.company {
            let trimmed = company.trim();
            if !trimmed.is_empty() {
                params.push(("with_companies".into(), trimmed.to_string()));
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

    /// Resolves the canonical IMDb ID (e.g. `tt0209144`) for a TMDB movie or TV show.
    pub async fn fetch_imdb_id(&self, media_type: &str, tmdb_id: i64) -> Option<String> {
        let api_key = self.settings.api_key.trim();
        if api_key.is_empty() || tmdb_id <= 0 {
            return None;
        }
        let kind = if media_type == "tv" { "tv" } else { "movie" };
        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/{kind}/{tmdb_id}/external_ids"))
            .timeout(std::time::Duration::from_secs(6))
            .query(&[("api_key", api_key)])
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        #[derive(Deserialize)]
        struct ExternalIds {
            imdb_id: Option<String>,
        }
        let parsed: ExternalIds = resp.json().await.ok()?;
        parsed
            .imdb_id
            .map(|s| s.trim().to_string())
            .filter(|s| s.starts_with("tt") && s.len() >= 5)
    }

    /// Searches TMDB movies specifically with optional release year (used for franchise pack splitting).
    pub async fn search_movie(&self, query: &str, year: Option<i32>) -> AppResult<Vec<TmdbSummary>> {
        let key = self.require_key()?;
        let mut params: Vec<(&str, String)> = vec![
            ("api_key", key.to_string()),
            ("language", self.settings.language.clone()),
            ("query", query.to_string()),
            ("page", "1".to_string()),
        ];
        if let Some(y) = year {
            params.push(("year", y.to_string()));
        }
        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/search/movie"))
            .timeout(std::time::Duration::from_secs(8))
            .query(&params)
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB movie search failed with HTTP {}",
                resp.status()
            )));
        }

        let body: RawListResponse = resp.json().await?;
        Ok(body
            .results
            .into_iter()
            .filter_map(|item| map_raw_item(item, Some("movie")))
            .collect())
    }

    /// Searches TMDB TV shows specifically (used for identity self-healing when a series is misidentified).
    pub async fn search_tv(&self, query: &str) -> AppResult<Vec<TmdbSummary>> {
        let key = self.require_key()?;
        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/search/tv"))
            .timeout(std::time::Duration::from_secs(8))
            .query(&[
                ("api_key", key),
                ("language", self.settings.language.as_str()),
                ("query", query),
                ("page", "1"),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "TMDB TV search failed with HTTP {}",
                resp.status()
            )));
        }

        let body: RawListResponse = resp.json().await?;
        Ok(body
            .results
            .into_iter()
            .filter_map(|item| map_raw_item(item, Some("tv")))
            .collect())
    }

    /// Fetches episode titles for a given TV season (with optional language override such as `ja-JP` or `en-US`).
    pub async fn fetch_season_episodes(
        &self,
        tmdb_id: i64,
        season_number: i32,
        language_override: Option<&str>,
    ) -> AppResult<Vec<TmdbEpisodeSummary>> {
        let key = self.require_key()?;
        let lang = language_override.unwrap_or(self.settings.language.as_str());
        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/tv/{tmdb_id}/season/{season_number}"))
            .timeout(std::time::Duration::from_secs(8))
            .query(&[("api_key", key), ("language", lang)])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Ok(vec![]);
        }

        #[derive(Deserialize)]
        struct RawSeason {
            #[serde(default)]
            episodes: Vec<RawEpisode>,
        }
        #[derive(Deserialize)]
        struct RawEpisode {
            episode_number: i32,
            #[serde(default)]
            name: String,
            air_date: Option<String>,
        }

        let body: RawSeason = resp.json().await.unwrap_or(RawSeason { episodes: vec![] });
        Ok(body
            .episodes
            .into_iter()
            .map(|e| TmdbEpisodeSummary {
                episode_number: e.episode_number,
                name: e.name,
                air_date: e.air_date,
            })
            .collect())
    }

    /// Fetches English, Simplified/Traditional Chinese, original, and alternative titles plus IMDb ID
    /// in a single TMDB request (`append_to_response=translations,alternative_titles,external_ids`).
    pub async fn fetch_multilingual_titles(
        &self,
        media_type: &str,
        tmdb_id: i64,
    ) -> Option<TmdbMultilingualTitles> {
        let api_key = self.settings.api_key.trim();
        if api_key.is_empty() || tmdb_id <= 0 {
            return None;
        }
        let kind = if media_type == "tv" { "tv" } else { "movie" };
        let resp = self
            .http
            .get(format!("{TMDB_BASE_URL}/{kind}/{tmdb_id}"))
            .timeout(std::time::Duration::from_secs(8))
            .query(&[
                ("api_key", api_key),
                ("language", "en-US"),
                (
                    "append_to_response",
                    "translations,alternative_titles,external_ids",
                ),
            ])
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }

        #[derive(Deserialize)]
        struct RawTransData {
            title: Option<String>,
            name: Option<String>,
        }
        #[derive(Deserialize)]
        struct RawTransEntry {
            iso_639_1: Option<String>,
            iso_3166_1: Option<String>,
            data: Option<RawTransData>,
        }
        #[derive(Deserialize)]
        struct RawTransWrap {
            #[serde(default)]
            translations: Vec<RawTransEntry>,
        }
        #[derive(Deserialize)]
        struct RawAltEntry {
            iso_3166_1: Option<String>,
            title: Option<String>,
        }
        #[derive(Deserialize)]
        struct RawAltWrap {
            #[serde(default)]
            titles: Vec<RawAltEntry>,
            #[serde(default)]
            results: Vec<RawAltEntry>,
        }
        #[derive(Deserialize)]
        struct RawExtIds {
            imdb_id: Option<String>,
        }
        #[derive(Deserialize)]
        struct RawSeasonEntry {
            season_number: Option<i32>,
            name: Option<String>,
        }
        #[derive(Deserialize)]
        struct RawMultiResp {
            title: Option<String>,
            name: Option<String>,
            original_title: Option<String>,
            original_name: Option<String>,
            translations: Option<RawTransWrap>,
            alternative_titles: Option<RawAltWrap>,
            external_ids: Option<RawExtIds>,
            #[serde(default)]
            seasons: Vec<RawSeasonEntry>,
        }

        let raw: RawMultiResp = resp.json().await.ok()?;
        let mut en_title = raw
            .title
            .or(raw.name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let original_title = raw
            .original_title
            .or(raw.original_name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let mut zh_cn_title: Option<String> = None;
        let mut zh_tw_title: Option<String> = None;

        if let Some(tw) = raw.translations {
            for t in tw.translations {
                let lang = t.iso_639_1.as_deref().unwrap_or("");
                let region = t.iso_3166_1.as_deref().unwrap_or("");
                let val = t
                    .data
                    .and_then(|d| d.title.or(d.name))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let Some(val) = val else { continue };
                match (lang, region) {
                    ("en", "US") | ("en", "GB") if en_title.is_none() => en_title = Some(val),
                    ("zh", "CN") if zh_cn_title.is_none() => zh_cn_title = Some(val),
                    ("zh", "TW") | ("zh", "HK") if zh_tw_title.is_none() => zh_tw_title = Some(val),
                    _ => {}
                }
            }
        }

        let mut alt_titles = Vec::new();
        let mut seen = std::collections::HashSet::new();

        if let Some(ref en) = en_title {
            seen.insert(en.to_lowercase());
        }
        if let Some(ref cn) = zh_cn_title {
            seen.insert(cn.to_lowercase());
        }
        if let Some(ref tw) = zh_tw_title {
            seen.insert(tw.to_lowercase());
        }
        if let Some(ref orig) = original_title {
            seen.insert(orig.to_lowercase());
        }

        if let Some(alts) = raw.alternative_titles {
            let entries = if !alts.titles.is_empty() {
                alts.titles
            } else {
                alts.results
            };
            // Prioritize English/US/GB, then JP (often Romaji!), then CN/TW/HK
            for target_regions in [&["US", "GB", "CA", "AU"][..], &["JP"][..], &["CN", "TW", "HK"][..]] {
                for e in &entries {
                    if alt_titles.len() >= 6 {
                        break;
                    }
                    let reg = e.iso_3166_1.as_deref().unwrap_or("");
                    if target_regions.contains(&reg) {
                        if let Some(ref t) = e.title {
                            let trimmed = t.trim();
                            if trimmed.chars().count() >= 2 && seen.insert(trimmed.to_lowercase()) {
                                alt_titles.push(trimmed.to_string());
                            }
                        }
                    }
                }
            }
        }

        let imdb_id = raw
            .external_ids
            .and_then(|e| e.imdb_id)
            .map(|s| s.trim().to_string())
            .filter(|s| s.starts_with("tt") && s.len() >= 5);

        let mut season_names = std::collections::HashMap::new();
        for s in raw.seasons {
            let (Some(num), Some(name)) = (s.season_number, s.name) else {
                continue;
            };
            if num <= 0 {
                continue;
            }
            let trimmed = name.trim();
            let lower = trimmed.to_ascii_lowercase();
            let is_generic = trimmed.is_empty()
                || lower == format!("season {num}")
                || lower == format!("season {num:02}")
                || lower == format!("series {num}")
                || lower == format!("part {num}")
                || lower == "specials"
                || (trimmed.starts_with('第') && trimmed.ends_with('季'));
            if !is_generic && trimmed.chars().count() >= 3 {
                season_names.insert(num, trimmed.to_string());
            }
        }

        Some(TmdbMultilingualTitles {
            en_title,
            zh_cn_title,
            zh_tw_title,
            original_title,
            alt_titles,
            imdb_id,
            season_names,
        })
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
