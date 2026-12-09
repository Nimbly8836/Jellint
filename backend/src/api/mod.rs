use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use utoipa::{OpenApi, ToSchema};

use crate::config::AppConfig;
use crate::db::Database;
use crate::domain::{
    AppSettings, CreateIndexerInput, DownloadTask, Indexer, MediaItem, MediaRequest, Profile,
    ProfileRules, ReleaseCandidate, Season, UnmatchedFile,
};
use crate::engine::scorer::score_candidate;
use crate::error::{AppError, AppResult};
use crate::providers::downloader::transmission::TransmissionClient;
use crate::providers::downloader::{AddTorrentRequest, AddedTorrent, DownloadClient, TorrentInfo};
use crate::providers::jellyfin::JellyfinClient;
use crate::providers::rss::fetch_rss;
use crate::providers::subtitle::{
    AssrtProvider, OpenAiSubtitleTranslator, SubtitleCandidate, SubtitleProvider,
    SubtitleSearchQuery,
};
use crate::providers::tmdb::{TmdbClient, TmdbDetail, TmdbSummary};
use crate::providers::torznab::search_torznab;

#[derive(Clone)]
pub struct AppState {
    pub config: AppConfig,
    pub db: Database,
    pub http: Client,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ConnectionTestResponse {
    pub ok: bool,
    pub message: String,
}

#[derive(Debug, Deserialize)]
pub struct TrendingQuery {
    #[serde(default = "default_media_type")]
    pub media_type: String,
    #[serde(default = "default_page")]
    pub page: u32,
}

fn default_media_type() -> String {
    "all".to_string()
}

fn default_page() -> u32 {
    1
}

#[derive(Debug, Deserialize)]
pub struct DiscoverSearchQuery {
    pub q: String,
    #[serde(default = "default_page")]
    pub page: u32,
}

#[derive(Debug, Deserialize)]
pub struct ReleaseSearchQuery {
    pub q: String,
    pub profile_id: Option<i64>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateMediaRequestInput {
    pub tmdb_id: i64,
    pub media_type: String,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    #[serde(default)]
    pub is_anime: bool,
    #[serde(default = "default_requester")]
    pub requested_by: String,
    #[serde(default = "default_scope")]
    pub scope: String,
    pub note: Option<String>,
}

fn default_requester() -> String {
    "admin".to_string()
}

fn default_scope() -> String {
    "all".to_string()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateSeasonConfigInput {
    pub season_number: i64,
    #[serde(default)]
    pub episode_offset: i64,
    pub rss_url: Option<String>,
    pub fansub_filter: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct GrabReleaseInput {
    pub download_url: String,
    pub raw_title: String,
    pub media_id: Option<i64>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    pub download_dir: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GrabReleaseResponse {
    pub added: AddedTorrent,
    pub task: DownloadTask,
}

#[derive(Debug, Deserialize)]
pub struct SubtitleSearchParams {
    pub title: String,
    pub tmdb_id: Option<i64>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DownloadsOverview {
    pub tasks: Vec<DownloadTask>,
    pub live_torrents: Vec<TorrentInfo>,
}

#[derive(OpenApi)]
#[openapi(
    paths(
        health,
        get_settings,
        save_settings,
        test_connection,
        discover_trending,
        discover_search,
        discover_detail,
        list_indexers,
        create_indexer,
        delete_indexer,
        search_releases,
        list_profiles,
        list_media,
        list_seasons,
        upsert_season,
        list_requests,
        create_request,
        list_downloads,
        grab_release,
        list_unmatched,
        search_subtitles,
    ),
    components(schemas(
        HealthResponse,
        ConnectionTestResponse,
        AppSettings,
        Indexer,
        CreateIndexerInput,
        Profile,
        ProfileRules,
        MediaItem,
        Season,
        MediaRequest,
        CreateMediaRequestInput,
        UpdateSeasonConfigInput,
        DownloadTask,
        DownloadsOverview,
        GrabReleaseInput,
        GrabReleaseResponse,
        UnmatchedFile,
        ReleaseCandidate,
        SubtitleCandidate,
        TmdbSummary,
        TmdbDetail,
        TorrentInfo,
        AddedTorrent,
    )),
    info(
        title = "Jellint API",
        version = "0.1.0",
        description = "Unified media discovery, Torznab/RSS search, Transmission download, and Jellyfin organization API"
    )
)]
pub struct ApiDoc;

pub fn build_router(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/openapi.json", get(openapi_json))
        .route("/settings", get(get_settings).put(save_settings))
        .route("/settings/test/{service}", post(test_connection))
        .route("/discover/trending", get(discover_trending))
        .route("/discover/search", get(discover_search))
        .route("/discover/{media_type}/{tmdb_id}", get(discover_detail))
        .route("/indexers", get(list_indexers).post(create_indexer))
        .route("/indexers/{id}", delete(delete_indexer))
        .route("/search/releases", get(search_releases))
        .route("/profiles", get(list_profiles))
        .route("/media", get(list_media))
        .route("/media/{id}/seasons", get(list_seasons).put(upsert_season))
        .route("/requests", get(list_requests).post(create_request))
        .route("/downloads", get(list_downloads))
        .route("/downloads/grab", post(grab_release))
        .route("/subtitles/search", get(search_subtitles))
        .route("/unmatched", get(list_unmatched));

    let mut router = Router::new()
        .nest("/api", api)
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state.clone());

    if let Some(dist_dir) = state.config.frontend_dist.as_ref() {
        if dist_dir.exists() {
            let index_file = dist_dir.join("index.html");
            router = router.fallback_service(
                ServeDir::new(dist_dir).not_found_service(ServeFile::new(index_file)),
            );
        }
    }

    router
}

async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

#[utoipa::path(get, path = "/api/health", responses((status = 200, body = HealthResponse)))]
async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

#[utoipa::path(get, path = "/api/settings", responses((status = 200, body = AppSettings)))]
async fn get_settings(State(state): State<AppState>) -> AppResult<Json<AppSettings>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    Ok(Json(settings))
}

#[utoipa::path(put, path = "/api/settings", request_body = AppSettings, responses((status = 200, body = AppSettings)))]
async fn save_settings(
    State(state): State<AppState>,
    Json(payload): Json<AppSettings>,
) -> AppResult<Json<AppSettings>> {
    state.db.save_app_settings(&payload).await?;
    Ok(Json(payload))
}

#[utoipa::path(post, path = "/api/settings/test/{service}", responses((status = 200, body = ConnectionTestResponse)))]
async fn test_connection(
    State(state): State<AppState>,
    Path(service): Path<String>,
) -> AppResult<Json<ConnectionTestResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;

    let result = match service.as_str() {
        "tmdb" => TmdbClient::new(state.http.clone(), settings.tmdb)
            .test_connection()
            .await,
        "jellyfin" => JellyfinClient::new(state.http.clone(), settings.jellyfin)
            .test_connection()
            .await,
        "transmission" => TransmissionClient::new(state.http.clone(), settings.transmission)
            .test_connection()
            .await,
        "llm" => OpenAiSubtitleTranslator::new(state.http.clone(), settings.subtitles)
            .test_connection()
            .await,
        other => {
            return Err(AppError::BadRequest(format!(
                "unknown service '{other}', expected tmdb | jellyfin | transmission | llm"
            )));
        }
    };

    match result {
        Ok(message) => Ok(Json(ConnectionTestResponse { ok: true, message })),
        Err(err) => Ok(Json(ConnectionTestResponse {
            ok: false,
            message: err.to_string(),
        })),
    }
}

#[utoipa::path(get, path = "/api/discover/trending", responses((status = 200, body = [TmdbSummary])))]
async fn discover_trending(
    State(state): State<AppState>,
    Query(query): Query<TrendingQuery>,
) -> AppResult<Json<Vec<TmdbSummary>>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);
    let items = client.trending(&query.media_type, query.page).await?;
    Ok(Json(items))
}

#[utoipa::path(get, path = "/api/discover/search", responses((status = 200, body = [TmdbSummary])))]
async fn discover_search(
    State(state): State<AppState>,
    Query(query): Query<DiscoverSearchQuery>,
) -> AppResult<Json<Vec<TmdbSummary>>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);
    let items = client.search_multi(&query.q, query.page).await?;
    Ok(Json(items))
}

#[utoipa::path(get, path = "/api/discover/{media_type}/{tmdb_id}", responses((status = 200, body = TmdbDetail)))]
async fn discover_detail(
    State(state): State<AppState>,
    Path((media_type, tmdb_id)): Path<(String, i64)>,
) -> AppResult<Json<TmdbDetail>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TmdbClient::new(state.http.clone(), settings.tmdb);
    let detail = client.detail(&media_type, tmdb_id).await?;
    Ok(Json(detail))
}

#[utoipa::path(get, path = "/api/indexers", responses((status = 200, body = [Indexer])))]
async fn list_indexers(State(state): State<AppState>) -> AppResult<Json<Vec<Indexer>>> {
    Ok(Json(state.db.list_indexers().await?))
}

#[utoipa::path(post, path = "/api/indexers", request_body = CreateIndexerInput, responses((status = 200, body = Indexer)))]
async fn create_indexer(
    State(state): State<AppState>,
    Json(input): Json<CreateIndexerInput>,
) -> AppResult<Json<Indexer>> {
    if input.kind != "torznab" && input.kind != "rss" {
        return Err(AppError::BadRequest(
            "indexer kind must be 'torznab' or 'rss'".to_string(),
        ));
    }
    let created = state.db.create_indexer(&input).await?;
    Ok(Json(created))
}

#[utoipa::path(delete, path = "/api/indexers/{id}", responses((status = 200)))]
async fn delete_indexer(State(state): State<AppState>, Path(id): Path<i64>) -> AppResult<Json<bool>> {
    Ok(Json(state.db.delete_indexer(id).await?))
}

#[utoipa::path(get, path = "/api/search/releases", responses((status = 200, body = [ReleaseCandidate])))]
async fn search_releases(
    State(state): State<AppState>,
    Query(query): Query<ReleaseSearchQuery>,
) -> AppResult<Json<Vec<ReleaseCandidate>>> {
    let indexers: Vec<_> = state
        .db
        .list_indexers()
        .await?
        .into_iter()
        .filter(|i| i.enabled)
        .collect();

    let profiles = state.db.list_profiles().await?;
    let rules = query
        .profile_id
        .and_then(|pid| profiles.iter().find(|p| p.id == pid))
        .or_else(|| profiles.first())
        .and_then(|p| serde_json::from_str::<ProfileRules>(&p.rules_json).ok())
        .unwrap_or_default();

    let mut all = Vec::new();
    for indexer in &indexers {
        let fetched = match indexer.kind.as_str() {
            "torznab" => search_torznab(&state.http, indexer, &query.q).await,
            "rss" => fetch_rss(&state.http, indexer, Some(&query.q)).await,
            _ => continue,
        };

        match fetched {
            Ok(mut items) => {
                for item in &mut items {
                    item.score = score_candidate(item, &rules);
                }
                all.extend(items);
            }
            Err(err) => {
                tracing::warn!(indexer = %indexer.name, error = %err, "indexer search failed");
            }
        }
    }

    all.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| b.seeders.cmp(&a.seeders)));
    Ok(Json(all))
}

#[utoipa::path(get, path = "/api/profiles", responses((status = 200, body = [Profile])))]
async fn list_profiles(State(state): State<AppState>) -> AppResult<Json<Vec<Profile>>> {
    Ok(Json(state.db.list_profiles().await?))
}

#[utoipa::path(get, path = "/api/media", responses((status = 200, body = [MediaItem])))]
async fn list_media(State(state): State<AppState>) -> AppResult<Json<Vec<MediaItem>>> {
    Ok(Json(state.db.list_media().await?))
}

#[utoipa::path(get, path = "/api/media/{id}/seasons", responses((status = 200, body = [Season])))]
async fn list_seasons(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<Vec<Season>>> {
    Ok(Json(state.db.list_seasons(id).await?))
}

#[utoipa::path(put, path = "/api/media/{id}/seasons", request_body = UpdateSeasonConfigInput, responses((status = 200, body = Season)))]
async fn upsert_season(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<UpdateSeasonConfigInput>,
) -> AppResult<Json<Season>> {
    let season = state
        .db
        .upsert_season(
            id,
            input.season_number,
            input.episode_offset,
            input.rss_url.as_deref(),
            input.fansub_filter.as_deref(),
        )
        .await?;
    Ok(Json(season))
}

#[utoipa::path(get, path = "/api/requests", responses((status = 200, body = [MediaRequest])))]
async fn list_requests(State(state): State<AppState>) -> AppResult<Json<Vec<MediaRequest>>> {
    Ok(Json(state.db.list_requests().await?))
}

#[utoipa::path(post, path = "/api/requests", request_body = CreateMediaRequestInput, responses((status = 200, body = MediaRequest)))]
async fn create_request(
    State(state): State<AppState>,
    Json(input): Json<CreateMediaRequestInput>,
) -> AppResult<Json<MediaRequest>> {
    let media = state
        .db
        .upsert_media(
            input.tmdb_id,
            &input.media_type,
            &input.title,
            input.original_title.as_deref(),
            input.year,
            input.overview.as_deref(),
            input.poster_path.as_deref(),
            input.backdrop_path.as_deref(),
            input.is_anime,
        )
        .await?;

    let req = state
        .db
        .create_request(media.id, &input.requested_by, &input.scope, input.note.as_deref())
        .await?;
    Ok(Json(req))
}

#[utoipa::path(get, path = "/api/downloads", responses((status = 200, body = DownloadsOverview)))]
async fn list_downloads(State(state): State<AppState>) -> AppResult<Json<DownloadsOverview>> {
    let tasks = state.db.list_downloads().await?;
    let settings = state.db.get_app_settings(&state.config).await?;

    let live_torrents = if !settings.transmission.url.trim().is_empty() {
        let client = TransmissionClient::new(state.http.clone(), settings.transmission);
        client.list_torrents().await.unwrap_or_default()
    } else {
        vec![]
    };

    Ok(Json(DownloadsOverview {
        tasks,
        live_torrents,
    }))
}

#[utoipa::path(post, path = "/api/downloads/grab", request_body = GrabReleaseInput, responses((status = 200, body = GrabReleaseResponse)))]
async fn grab_release(
    State(state): State<AppState>,
    Json(input): Json<GrabReleaseInput>,
) -> AppResult<Json<GrabReleaseResponse>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let client = TransmissionClient::new(state.http.clone(), settings.transmission);

    let added = client
        .add_torrent(AddTorrentRequest {
            filename_or_magnet: input.download_url.clone(),
            download_dir: input.download_dir,
            labels: vec!["jellint".to_string()],
        })
        .await?;

    let task = state
        .db
        .record_download(
            &added.hash,
            client.kind(),
            input.media_id,
            input.season_number,
            input.episode_number,
            &input.raw_title,
            Some(&input.download_url),
        )
        .await?;

    Ok(Json(GrabReleaseResponse { added, task }))
}

#[utoipa::path(get, path = "/api/unmatched", responses((status = 200, body = [UnmatchedFile])))]
async fn list_unmatched(State(state): State<AppState>) -> AppResult<Json<Vec<UnmatchedFile>>> {
    Ok(Json(state.db.list_unmatched().await?))
}

#[utoipa::path(get, path = "/api/subtitles/search", responses((status = 200, body = [SubtitleCandidate])))]
async fn search_subtitles(
    State(state): State<AppState>,
    Query(params): Query<SubtitleSearchParams>,
) -> AppResult<Json<Vec<SubtitleCandidate>>> {
    let settings = state.db.get_app_settings(&state.config).await?;
    let query = SubtitleSearchQuery {
        tmdb_id: params.tmdb_id,
        title: params.title,
        season: params.season,
        episode: params.episode,
        languages: settings.subtitles.languages.clone(),
    };

    let mut results = Vec::new();
    let assrt = AssrtProvider::new(state.http.clone(), settings.subtitles.assrt_token);
    if let Ok(items) = assrt.search(&query).await {
        results.extend(items);
    }

    results.sort_by(|a, b| b.score.cmp(&a.score));
    Ok(Json(results))
}
