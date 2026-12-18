export interface HealthResponse {
  status: string
  version: string
  arch?: string
  os?: string
  ffmpeg_bin?: string
  hwaccels?: string[]
  active_hwaccel?: string | null
  apple_videotoolbox?: boolean
}

export interface AuthStatusResponse {
  setup_required: boolean
  authenticated: boolean
  username: string | null
}

export interface AuthActionResponse {
  ok: boolean
  username: string | null
  message: string
}

export interface ConnectionTestResponse {
  ok: boolean
  message: string
}

export interface TmdbSettings {
  api_key: string
  language: string
}

export interface JellyfinSettings {
  url: string
  api_key: string
  auto_refresh: boolean
  path_prefix: string
  local_path_prefix: string
  excluded_library_ids: string[]
}

export interface JellyfinLibrary {
  id: string
  name: string
  collection_type: string | null
  locations: string[]
}

export interface TransmissionSettings {
  url: string
  username: string
  password: string
  download_dir: string
  remote_path_prefix: string
  local_path_prefix: string
}

export interface OrganizerSettings {
  movies_dir: string
  series_dir: string
  anime_dir: string
  prefer_hardlink: boolean
  min_video_size_mb: number
  skip_subtitles_for_anime: boolean
  movie_folder_template: string
  movie_file_template: string
  series_folder_template: string
  season_folder_template: string
  episode_file_template: string
}

export interface LlmModelProfile {
  name: string
  base_url: string
  api_key: string
  model: string
  enabled: boolean
}

export interface AssAppearanceConfig {
  chinese_font_name: string
  chinese_font_size: number
  chinese_primary_color: string
  chinese_outline_color: string
  chinese_bold: boolean
  chinese_outline: number
  chinese_shadow: number
  original_font_name: string
  original_font_size: number
  original_primary_color: string
  original_outline_color: string
  original_bold: boolean
  original_outline: number
  original_shadow: number
  bilingual_margin_v: number
  note_font_name: string
  note_font_size: number
  note_primary_color: string
  note_outline_color: string
  note_bold: boolean
  note_outline: number
  note_shadow: number
  note_margin_v: number
}

export const DEFAULT_ASS_APPEARANCE: AssAppearanceConfig = {
  chinese_font_name: "Noto Sans CJK SC",
  chinese_font_size: 60,
  chinese_primary_color: "#FFFFFF",
  chinese_outline_color: "#000000",
  chinese_bold: true,
  chinese_outline: 2,
  chinese_shadow: 2,
  original_font_name: "Arial",
  original_font_size: 44,
  original_primary_color: "#CBD5E1",
  original_outline_color: "#000000",
  original_bold: false,
  original_outline: 2,
  original_shadow: 1,
  bilingual_margin_v: 26,
  note_font_name: "Noto Sans CJK SC",
  note_font_size: 44,
  note_primary_color: "#FFE28A",
  note_outline_color: "#000000",
  note_bold: true,
  note_outline: 2,
  note_shadow: 2,
  note_margin_v: 28,
}

export interface SubtitleSettings {
  languages: string[]
  auto_download: boolean
  min_auto_score: number
  skip_if_embedded_chinese: boolean
  subdl_api_key: string
  opensubtitles_api_key: string
  assrt_token?: string
  subhd_enabled?: boolean
  subhd_proxy_url?: string
  subhd_cookie_dir?: string
  subhd_notice_url?: string
  subhd_notice_key?: string
  subhd_wechat2tg_verify_url?: string
  r3sub_proxy_url?: string
  r3sub_username?: string
  r3sub_password?: string
  zimuku_enabled?: boolean
  subtitlecat_enabled?: boolean
  local_sibling_enabled?: boolean
  convert_trad_to_simp: boolean
  llm_enabled: boolean
  llm_base_url: string
  llm_api_key: string
  llm_model: string
  llm_fallback_models: LlmModelProfile[]
  llm_routing_strategy: "failover" | "round_robin" | string
  llm_bilingual_ass: boolean
  llm_cultural_notes: boolean
  llm_context_lines?: number
  llm_target_language?: string
  llm_generate_traditional_opencc?: boolean
  llm_omit_hi_cues?: boolean
  llm_cue_guard_enabled?: boolean
  llm_cue_guard_url?: string
  llm_output_format?: "ass" | "srt" | string
  llm_ass_style?: AssAppearanceConfig
  llm_notify_webhook_url?: string
  llm_review_enabled: boolean
  llm_auto_accept_score: number
  llm_review_min_score: number
  llm_circuit_breaker_enabled: boolean
  llm_cooldown_seconds: number
  llm_min_interval_ms: number
  timing_validation_enabled: boolean
  timing_auto_shift: boolean
  timing_fail_closed?: boolean
}

export interface SubhdSessionStatus {
  has_cookie_file: boolean
  cookie_path: string
  using_proxy: boolean
  wechat2tg_verify_url: string
}

export interface CueGuardStatus {
  enabled: boolean
  mode: "disabled" | "embedded" | "external" | string
  model_ready: boolean
  model_dir: string
  model_size_bytes: number
  loaded_in_memory: boolean
  external_url: string
}

export interface CueGuardPrepareResponse {
  ok: boolean
  mode: string
  model_ready: boolean
  selftest_passed: boolean
  message: string
}

export interface UploadedSubtitleItem {
  original_filename: string
  detected_language: string
  season: number | null
  episode: number | null
  saved_path: string | null
  overwritten: boolean
  status: "saved" | "skipped" | "failed" | string
  message: string
}

export interface UploadSubtitlesResponse {
  saved_count: number
  skipped_count: number
  items: UploadedSubtitleItem[]
  message: string
}

export interface SeasonReplacePlanItem {
  archive_member: string
  season: number | null
  episode: number | null
  language: string
  target_video: string | null
  target_subtitle: string | null
  will_overwrite: boolean
  existing_sha256: string | null
  status: "ready" | "unmatched" | string
}

export interface SeasonReplacePreviewResponse {
  ready_count: number
  unmatched_count: number
  items: SeasonReplacePlanItem[]
  message: string
}

export interface SeasonReplaceApplyResponse {
  replaced_count: number
  rolled_back: boolean
  backed_up_count: number
  message: string
}

export interface AutopilotSettings {
  enabled: boolean
  interval_minutes: number
  auto_sync_jellyfin: boolean
  auto_retry_requests: boolean
  auto_cleanup_dup_subtitles: boolean
  auto_grab_subtitles: boolean
  auto_llm_translate_fallback: boolean
  auto_organize_library: boolean
}

export interface QualitySettings {
  resolution_priority: string[]
  anime_resolution_priority: string[]
  strict_resolution: boolean
  allow_unknown_resolution: boolean
  prefer_hdr: boolean
  min_seeders: number
}

export interface NotificationSettings {
  telegram_enabled: boolean
  telegram_bot_token: string
  telegram_chat_id: string
  telegram_api_base: string
  telegram_proxy_url: string
  notify_on_subtitle_download: boolean
  notify_on_llm_translate: boolean
  notify_on_subhd_verify: boolean
}

export const DEFAULT_NOTIFICATION_SETTINGS: NotificationSettings = {
  telegram_enabled: false,
  telegram_bot_token: "",
  telegram_chat_id: "",
  telegram_api_base: "https://api.telegram.org",
  telegram_proxy_url: "",
  notify_on_subtitle_download: true,
  notify_on_llm_translate: true,
  notify_on_subhd_verify: true,
}

export interface AppSettings {
  tmdb: TmdbSettings
  jellyfin: JellyfinSettings
  transmission: TransmissionSettings
  organizer: OrganizerSettings
  subtitles: SubtitleSettings
  autopilot: AutopilotSettings
  quality: QualitySettings
  notifications?: NotificationSettings
}

export interface TmdbSummary {
  tmdb_id: number
  media_type: "movie" | "tv" | string
  title: string
  original_title: string | null
  overview: string
  poster_path: string | null
  backdrop_path: string | null
  release_date: string | null
  vote_average: number
  is_anime: boolean
  in_library?: boolean
  library_status?: string | null
}

export interface RecommendedItem extends TmdbSummary {
  reason?: string | null
}

export interface RecommendationShelf {
  id: string
  title: string
  subtitle: string
  items: RecommendedItem[]
}

export interface TmdbGenre {
  id: number
  name: string
}

export interface TmdbStudio {
  id: number
  name: string
  logo_path: string | null
}

export interface TmdbPersonCredit {
  id: number
  name: string
  role: string | null
  department: string | null
  profile_path: string | null
}

export interface TmdbPersonSummary {
  id: number
  name: string
  known_for_department: string | null
  profile_path: string | null
}

export interface TmdbPersonCreditWork extends TmdbSummary {
  credit_role: string
  role_kind: "crew" | "cast" | string
  popularity: number
}

export interface TmdbPersonFilmography {
  id: number
  name: string
  known_for_department: string | null
  birthday: string | null
  place_of_birth: string | null
  biography: string
  profile_path: string | null
  works: TmdbPersonCreditWork[]
}

export interface TmdbSeasonSummary {
  season_number: number
  name: string
  episode_count: number
  air_date: string | null
  poster_path: string | null
}

export interface TmdbDetail {
  summary: TmdbSummary
  genres: string[]
  genre_items: TmdbGenre[]
  runtime: number | null
  tagline: string | null
  status: string | null
  vote_count: number
  countries: string[]
  studios: TmdbStudio[]
  directors: TmdbPersonCredit[]
  writers: TmdbPersonCredit[]
  cast: TmdbPersonCredit[]
  number_of_seasons: number | null
  number_of_episodes: number | null
  seasons: TmdbSeasonSummary[]
}

export interface DiscoverBrowseParams {
  media_type?: string
  sort_by?: string
  genre?: string
  company?: string
  language?: string
  year_from?: number
  year_to?: number
  min_rating?: number
  page?: number
}

export interface DiscoverRecommendationsResponse {
  seed: number
  seed_titles: string[]
  shelves: RecommendationShelf[]
}

export interface Indexer {
  id: number
  name: string
  kind: "torznab" | "rss" | string
  url: string
  api_key: string | null
  categories: string | null
  enabled: boolean
  priority: number
}

export interface CreateIndexerInput {
  name: string
  kind: "torznab" | "rss"
  url: string
  api_key?: string | null
  categories?: string | null
  enabled?: boolean
  priority?: number
}

export interface ParsedRelease {
  title: string
  year: number | null
  season: number | null
  episode: number | null
  episode_end: number | null
  is_season_pack: boolean
  resolution: string | null
  video_codec: string | null
  hdr: boolean
  release_group: string | null
  languages: string[]
}

export interface ReleaseCandidate {
  indexer_id: number
  indexer_name: string
  title: string
  download_url: string
  info_hash: string | null
  size_bytes: number | null
  seeders: number | null
  peers: number | null
  published_at: string | null
  parsed: ParsedRelease
  score: number
}

export interface MediaItem {
  id: number
  tmdb_id: number
  media_type: string
  title: string
  original_title: string | null
  year: number | null
  overview: string | null
  poster_path: string | null
  backdrop_path?: string | null
  is_anime: boolean
  monitored: boolean
  status: string
  jellyfin_item_id: string | null
  library_path: string | null
  subtitle_status: string
  subtitle_summary: string | null
  naming_compliant: boolean
  suggested_path: string | null
  collection_id?: number | null
  collection_name?: string | null
}

export interface JellyfinSyncResponse {
  total_synced: number
  movies: number
  series: number
  missing_subtitles: number
  needs_rename: number
}

export interface DiskFileEntry {
  relative_path: string
  size_bytes: number
  kind: "video" | "subtitle" | "other" | string
  is_primary: boolean
}

export interface EmbeddedSubtitleStream {
  index: number
  codec: string
  language: string | null
  title: string | null
}

export interface DuplicateVideoCandidate {
  relative_path: string
  size_bytes: number
  resolution_hint: string
  has_chinese_sub: boolean
  recommended_keep: boolean
  reason: string
}

export interface DuplicateVideoGroup {
  key: string
  label: string
  candidates: DuplicateVideoCandidate[]
  reclaimable_bytes: number
}

export interface MediaFilesResponse {
  media_id: number
  title: string
  media_type: string
  local_path: string
  inspect_dir: string
  exists: boolean
  suggested_path: string | null
  files: DiskFileEntry[]
  embedded_subtitles: EmbeddedSubtitleStream[]
  duplicate_groups: DuplicateVideoGroup[]
  reclaimable_bytes: number
  duplicate_subtitle_count: number
  duplicate_subtitle_bytes: number
  duplicate_subtitle_samples: string[]
}

export interface EpisodeSubtitleItem {
  season: number
  episode: number
  label: string
  relative_path: string
  filename: string
  has_chinese_sub: boolean
  has_llm_sub: boolean
}

export interface MediaSubtitleEpisodesResponse {
  media_id: number
  total_episodes: number
  covered_episodes: number
  missing_episodes: EpisodeSubtitleItem[]
  all_episodes: EpisodeSubtitleItem[]
  recommended_zh_query: string
  recommended_en_query: string
  effective_search_titles: string[]
}

export interface SubtitleIgnoreResponse {
  updated: number
  ignored: boolean
  message: string
}

export interface DedupeMediaSummary {
  media_id: number
  title: string
  duplicate_files: number
  reclaimable_bytes: number
  kept_files: number
}

export interface DedupeSubtitlesResponse {
  dry_run: boolean
  affected_media: number
  duplicate_files: number
  deleted_files: number
  reclaimed_bytes: number
  message: string
  details: DedupeMediaSummary[]
}

export interface LlmReviewVerdict {
  verdict: "approve" | "warn" | "reject" | string
  selected_index: number | null
  summary: string
  issues: string[]
  cleanup_paths: string[]
}

export interface CleanupFilesResponse {
  deleted: number
  skipped: number
  message: string
}

export interface DeleteMediaResponse {
  ok: boolean
  deleted_records: number
  deleted_files: number
  message: string
}

export interface RenameMoveItem {
  from: string
  to: string
}

export interface RenameMediaResponse {
  dry_run: boolean
  executed: boolean
  source_exists: boolean
  moves: RenameMoveItem[]
  message: string
}

export interface BatchRenameItemResult {
  media_id: number
  title: string
  ok: boolean
  source_exists: boolean
  moves: RenameMoveItem[]
  message: string
}

export interface BatchRenameMediaResponse {
  dry_run: boolean
  total: number
  succeeded: number
  failed: number
  items: BatchRenameItemResult[]
}

export interface MediaRequest {
  id: number
  media_id: number
  requested_by: string
  scope: string
  status: string
  note: string | null
  created_at: string
}

export interface DownloadTask {
  id: number
  torrent_hash: string
  downloader: string
  media_id: number | null
  season_number: number | null
  episode_number: number | null
  raw_title: string
  state: string
  progress: number
  error_message: string | null
  created_at: string
}

export interface TorrentInfo {
  hash: string
  name: string
  download_dir: string
  percent_done: number
  is_finished: boolean
  status: string
  total_size: number
  rate_download: number
  rate_upload: number
}

export interface DownloadsOverview {
  tasks: DownloadTask[]
  live_torrents: TorrentInfo[]
  transmission_error: string | null
}

export interface ActivityJob {
  id: number
  kind: "download" | "subtitle" | "organize" | "sync" | string
  title: string
  status: "running" | "completed" | "failed" | string
  progress: number
  summary: string | null
  error_message: string | null
  logs: string
  created_at: string
  updated_at: string
}

export interface TasksOverview {
  live_torrents: TorrentInfo[]
  transmission_error: string | null
  download_tasks: DownloadTask[]
  jobs: ActivityJob[]
}

export interface UnmatchedFile {
  id: number
  source_path: string
  file_size: number
  suggested_media_id: number | null
  suggested_season: number | null
  suggested_episode: number | null
  reason: string
  created_at: string
}

export interface UnmatchedAiSuggestResult {
  item: UnmatchedFile
  action: "match" | "extra" | "unknown" | string
  confidence: number
  used_llm: boolean
  destination_preview: string | null
}

export interface ResolveUnmatchedResponse {
  ok: boolean
  action: string
  destination: string | null
  link_mode: string | null
  message: string
}

export interface SubtitleCandidate {
  id: string
  provider: string
  language: string
  filename: string
  download_url: string
  score: number
  rejected?: boolean
  rejection_reason?: string | null
  rejection_source?: string | null
}

export interface RejectSubtitleResponse {
  ok: boolean
  count: number
  message: string
}

export interface TimingSegment {
  start_secs: number
  end_secs: number
  rate: number
  offset_secs: number
}

export interface TimingVerdict {
  accepted: boolean
  method: string
  score: number
  peak_z: number
  offset_secs: number
  rate: number
  segmented: boolean
  cut_point_secs: number | null
  corrected: boolean
  segments: TimingSegment[]
  window_offsets: number[]
  window_scores: number[]
  summary: string
}

export interface VerifySubtitleTimingResponse {
  relative_path: string
  applied: boolean
  verdict: TimingVerdict
  message: string
}

export interface SubtitlePreviewCue {
  index: number
  start: string
  end: string
  translated: string
  original: string | null
  note: string | null
  style: string | null
}

export interface SubtitlePreviewResponse {
  relative_path: string
  format: string
  is_bilingual: boolean
  is_llm: boolean
  total_cues: number
  note_count: number
  cues: SubtitlePreviewCue[]
  raw_sample: string
}

export interface DownloadSubtitleResponse {
  saved_path: string
  saved_count?: number
  bytes: number
  message: string
  timing?: TimingVerdict | null
}

export interface AutoGrabItemResult {
  media_id: number
  title: string
  status: "downloaded" | "skipped" | "failed" | string
  provider: string | null
  score: number | null
  saved_path: string | null
  message: string
}

export interface AutoGrabSubtitlesResponse {
  job_id?: number | null
  started_in_background?: boolean
  min_score: number
  processed: number
  downloaded: number
  skipped: number
  failed: number
  queued_llm_count?: number
  llm_queue_job_id?: number | null
  items: AutoGrabItemResult[]
}

export interface TranslateSubtitleResponse {
  saved_path: string
  cue_count: number
  message: string
}

export type DashboardScope =
  | "all"
  | "movie"
  | "anime_movie"
  | "tv"
  | "anime_tv"
  | "anime"

export interface DashboardScopeCounts {
  all: number
  movie: number
  anime_movie: number
  tv: number
  anime_tv: number
  missing_subtitles: number
  needs_rename: number
  requests_pending: number
  downloads_active: number
  jobs_running: number
}

export interface DashboardLabelCount {
  key: string
  label: string
  count: number
  bytes: number
}

export interface DashboardTopMedia {
  id: number
  title: string
  year: number | null
  media_type: string
  is_anime: boolean
  size_bytes: number
  video_files: number
  subtitle_status: string
}

export interface DashboardTreemapItem {
  key: string
  label: string
  sublabel: string
  filter_type: string
  filter_sub: string | null
  count: number
  bytes: number
  percent: number
}

export interface DashboardStatsResponse {
  scope: string
  sidebar: DashboardScopeCounts
  total_media: number
  movies_count: number
  anime_movies_count: number
  series_count: number
  anime_series_count: number
  total_storage_bytes: number
  total_video_files: number
  total_subtitle_files: number
  year_min: number | null
  year_max: number | null
  recent_year_count: number
  requests_total: number
  requests_pending: number
  downloads_active: number
  jobs_running: number
  indexers_enabled: number
  unmatched_count: number
  integrity_pct: number
  present_count: number
  naming_compliant_count: number
  metadata_complete_count: number
  subtitle_coverage_pct: number
  sub_external_count: number
  sub_embedded_count: number
  sub_llm_count: number
  sub_missing_count: number
  sub_unknown_count: number
  format_distribution: DashboardLabelCount[]
  year_distribution: DashboardLabelCount[]
  top_largest: DashboardTopMedia[]
  treemap: DashboardTreemapItem[]
  recent_jobs: ActivityJob[]
  recent_requests: MediaRequest[]
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(path, {
    credentials: "same-origin",
    headers: {
      "Content-Type": "application/json",
      ...(init?.headers ?? {}),
    },
    ...init,
  })
  if (!res.ok) {
    if (
      res.status === 401 &&
      !path.startsWith("/api/auth/login") &&
      !path.startsWith("/api/auth/setup")
    ) {
      window.dispatchEvent(new CustomEvent("jellint:unauthorized"))
    }
    let message = `HTTP ${res.status}`
    try {
      const data = (await res.json()) as { error?: string }
      if (data.error) message = data.error
    } catch {
      // ignore non-json error bodies
    }
    throw new Error(message)
  }
  return (await res.json()) as T
}

async function requestFormData<T>(path: string, body: FormData): Promise<T> {
  const res = await fetch(path, {
    method: "POST",
    credentials: "same-origin",
    body,
  })
  if (!res.ok) {
    if (res.status === 401) {
      window.dispatchEvent(new CustomEvent("jellint:unauthorized"))
    }
    let message = `HTTP ${res.status}`
    try {
      const data = (await res.json()) as { error?: string }
      if (data.error) message = data.error
    } catch {
      // ignore non-json error bodies
    }
    throw new Error(message)
  }
  return (await res.json()) as T
}

export const api = {
  health: () => request<HealthResponse>("/api/health"),
  authStatus: () => request<AuthStatusResponse>("/api/auth/status"),
  authSetup: (username: string, password: string) =>
    request<AuthActionResponse>("/api/auth/setup", {
      method: "POST",
      body: JSON.stringify({ username, password }),
    }),
  authLogin: (username: string, password: string) =>
    request<AuthActionResponse>("/api/auth/login", {
      method: "POST",
      body: JSON.stringify({ username, password }),
    }),
  authLogout: () =>
    request<AuthActionResponse>("/api/auth/logout", {
      method: "POST",
    }),
  authChangePassword: (current_password: string, new_password: string) =>
    request<AuthActionResponse>("/api/auth/change-password", {
      method: "POST",
      body: JSON.stringify({ current_password, new_password }),
    }),
  dashboardStats: (scope: DashboardScope = "all", refresh = false) =>
    request<DashboardStatsResponse>(
      `/api/dashboard/stats?scope=${encodeURIComponent(scope)}${
        refresh ? "&refresh=true" : ""
      }`
    ),
  getSettings: () => request<AppSettings>("/api/settings"),
  saveSettings: (settings: AppSettings) =>
    request<AppSettings>("/api/settings", {
      method: "PUT",
      body: JSON.stringify(settings),
    }),
  testConnection: (
    service: "tmdb" | "jellyfin" | "transmission" | "llm" | "telegram",
    settings?: AppSettings
  ) =>
    request<ConnectionTestResponse>(`/api/settings/test/${service}`, {
      method: "POST",
      body: settings ? JSON.stringify(settings) : undefined,
    }),
  discoverTrending: (mediaType = "all", page = 1) =>
    request<TmdbSummary[]>(
      `/api/discover/trending?media_type=${encodeURIComponent(mediaType)}&page=${page}`
    ),
  discoverBrowse: (params: DiscoverBrowseParams) => {
    const qs = new URLSearchParams()
    if (params.media_type) qs.set("media_type", params.media_type)
    if (params.sort_by && params.sort_by !== "trending") qs.set("sort_by", params.sort_by)
    if (params.genre && params.genre !== "all") qs.set("genre", params.genre)
    if (params.company) qs.set("company", params.company)
    if (params.language && params.language !== "all") qs.set("language", params.language)
    if (params.year_from) qs.set("year_from", String(params.year_from))
    if (params.year_to) qs.set("year_to", String(params.year_to))
    if (params.min_rating && params.min_rating > 0) qs.set("min_rating", String(params.min_rating))
    qs.set("page", String(params.page ?? 1))
    return request<TmdbSummary[]>(`/api/discover/browse?${qs.toString()}`)
  },
  discoverSearch: (q: string, page = 1) =>
    request<TmdbSummary[]>(
      `/api/discover/search?q=${encodeURIComponent(q)}&page=${page}`
    ),
  discoverDetail: (mediaType: string, tmdbId: number) =>
    request<TmdbDetail>(
      `/api/discover/${encodeURIComponent(mediaType)}/${tmdbId}`
    ),
  discoverPeopleSearch: (q: string) =>
    request<TmdbPersonSummary[]>(
      `/api/discover/people/search?q=${encodeURIComponent(q)}`
    ),
  discoverPerson: (personId: number) =>
    request<TmdbPersonFilmography>(`/api/discover/person/${personId}`),
  discoverRecommendations: (seed = 0) =>
    request<DiscoverRecommendationsResponse>(
      `/api/discover/recommendations?seed=${seed}`
    ),
  discoverItemRecommendations: (mediaType: string, tmdbId: number) =>
    request<TmdbSummary[]>(
      `/api/discover/${encodeURIComponent(mediaType)}/${tmdbId}/recommendations`
    ),
  listIndexers: () => request<Indexer[]>("/api/indexers"),
  createIndexer: (input: CreateIndexerInput) =>
    request<Indexer>("/api/indexers", {
      method: "POST",
      body: JSON.stringify(input),
    }),
  deleteIndexer: (id: number) =>
    request<boolean>(`/api/indexers/${id}`, { method: "DELETE" }),
  searchReleases: (q: string) =>
    request<ReleaseCandidate[]>(`/api/search/releases?q=${encodeURIComponent(q)}`),
  listMedia: () => request<MediaItem[]>("/api/media"),
  deleteMedia: (id: number, deleteFiles = false) =>
    request<DeleteMediaResponse>(
      `/api/media/${id}?delete_files=${deleteFiles ? "true" : "false"}`,
      { method: "DELETE" }
    ),
  batchDeleteMedia: (ids: number[], deleteFiles = false) =>
    request<DeleteMediaResponse>("/api/media/batch-delete", {
      method: "POST",
      body: JSON.stringify({ ids, delete_files: deleteFiles }),
    }),
  getMediaFiles: (id: number) => request<MediaFilesResponse>(`/api/media/${id}/files`),
  getMediaSubtitleEpisodes: (id: number) =>
    request<MediaSubtitleEpisodesResponse>(`/api/media/${id}/subtitle-episodes`),
  reviewMediaFiles: (id: number) =>
    request<LlmReviewVerdict>(`/api/media/${id}/review`, { method: "POST" }),
  cleanupMediaFiles: (
    id: number,
    relative_paths: string[],
    options?: {
      allow_duplicate_videos?: boolean
      migrate_subs_to?: Record<string, string>
      remove_sibling_subs?: boolean
    }
  ) =>
    request<CleanupFilesResponse>(`/api/media/${id}/cleanup`, {
      method: "POST",
      body: JSON.stringify({
        relative_paths,
        allow_duplicate_videos: options?.allow_duplicate_videos ?? false,
        migrate_subs_to: options?.migrate_subs_to ?? {},
        remove_sibling_subs: options?.remove_sibling_subs ?? false,
      }),
    }),
  setSubtitleIgnore: (id: number, ignored: boolean, reason?: string) =>
    request<SubtitleIgnoreResponse>(`/api/media/${id}/subtitle-ignore`, {
      method: "POST",
      body: JSON.stringify({ ignored, reason }),
    }),
  batchSetSubtitleIgnore: (ids: number[], ignored: boolean, reason?: string) =>
    request<SubtitleIgnoreResponse>("/api/media/batch-subtitle-ignore", {
      method: "POST",
      body: JSON.stringify({ ids, ignored, reason }),
    }),
  dedupeMediaSubtitles: (id: number, dry_run = false) =>
    request<DedupeSubtitlesResponse>(`/api/media/${id}/subtitles/dedupe`, {
      method: "POST",
      body: JSON.stringify({ dry_run }),
    }),
  dedupeAllSubtitles: (dry_run = true) =>
    request<DedupeSubtitlesResponse>("/api/subtitles/dedupe-all", {
      method: "POST",
      body: JSON.stringify({ dry_run }),
    }),
  verifySubtitleTiming: (id: number, relative_path: string, apply = false) =>
    request<VerifySubtitleTimingResponse>(`/api/media/${id}/subtitles/verify`, {
      method: "POST",
      body: JSON.stringify({ relative_path, apply }),
    }),
  previewSubtitle: (id: number, relative_path: string) =>
    request<SubtitlePreviewResponse>(
      `/api/media/${id}/subtitles/preview?relative_path=${encodeURIComponent(relative_path)}`
    ),
  listJellyfinLibraries: () => request<JellyfinLibrary[]>("/api/jellyfin/libraries"),
  syncJellyfin: () =>
    request<JellyfinSyncResponse>("/api/jellyfin/sync", {
      method: "POST",
    }),
  renameMedia: (id: number, dry_run: boolean, target_path?: string) =>
    request<RenameMediaResponse>(`/api/media/${id}/rename`, {
      method: "POST",
      body: JSON.stringify({ dry_run, target_path }),
    }),
  batchRenameMedia: (ids: number[], dry_run: boolean) =>
    request<BatchRenameMediaResponse>("/api/media/batch-rename", {
      method: "POST",
      body: JSON.stringify({ ids, dry_run }),
    }),
  listRequests: () => request<MediaRequest[]>("/api/requests"),
  createRequest: (payload: {
    tmdb_id: number
    media_type: string
    title: string
    original_title?: string | null
    year?: number | null
    overview?: string | null
    poster_path?: string | null
    backdrop_path?: string | null
    is_anime?: boolean
    scope?: string
  }) =>
    request<MediaRequest>("/api/requests", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  createBatchRequests: (payload: {
    items: Array<{
      tmdb_id: number
      media_type: string
      title: string
      original_title?: string | null
      year?: number | null
      overview?: string | null
      poster_path?: string | null
      backdrop_path?: string | null
      is_anime?: boolean
      scope?: string
    }>
    skip_existing?: boolean
    series_name?: string
  }) =>
    request<BatchCreateRequestsResponse>("/api/requests/batch", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  discoverMediaSeries: (mediaType: string, tmdbId: number) =>
    request<MediaSeriesResponse>(
      `/api/discover/${encodeURIComponent(mediaType)}/${tmdbId}/series`
    ),
  discoverCollection: (collectionId: number) =>
    request<MediaSeriesResponse>(`/api/discover/collection/${collectionId}`),
  retryRequestSearch: (id: number) =>
    request<MediaRequest>(`/api/requests/${id}/search`, {
      method: "POST",
    }),
  deleteRequest: (id: number) =>
    request<{ ok: boolean; deleted: number }>(`/api/requests/${id}`, {
      method: "DELETE",
    }),
  listDownloads: () => request<DownloadsOverview>("/api/downloads"),
  retryOrganizeDownload: (id: number) =>
    request<{
      ok: boolean
      state: string
      organized_count: number
      destination?: string | null
      message: string
    }>(`/api/downloads/${id}/organize`, {
      method: "POST",
    }),
  getTasks: () => request<TasksOverview>("/api/tasks"),
  clearFinishedJobs: () =>
    request<number>("/api/tasks/jobs", { method: "DELETE" }),
  cancelJob: (id: number) =>
    request<{ ok: boolean; job_id?: number | null; message: string }>(
      `/api/tasks/jobs/${id}/cancel`,
      { method: "POST" }
    ),
  deleteJob: (id: number) =>
    request<{ ok: boolean; job_id?: number | null; message: string }>(
      `/api/tasks/jobs/${id}`,
      { method: "DELETE" }
    ),
  retryJob: (id: number) =>
    request<{ ok: boolean; job_id?: number | null; message: string }>(
      `/api/tasks/jobs/${id}/retry`,
      { method: "POST" }
    ),
  runAutopilot: () =>
    request<{ job_id?: number | null; message: string }>("/api/autopilot/run", {
      method: "POST",
    }),
  grabRelease: (payload: {
    download_url: string
    raw_title: string
    media_id?: number
    season_number?: number
    episode_number?: number
  }) =>
    request("/api/downloads/grab", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  listUnmatched: () => request<UnmatchedFile[]>("/api/unmatched"),
  aiSuggestUnmatched: (id: number) =>
    request<UnmatchedAiSuggestResult>(`/api/unmatched/${id}/ai-suggest`, {
      method: "POST",
    }),
  aiSuggestAllUnmatched: () =>
    request<UnmatchedAiSuggestResult[]>("/api/unmatched/ai-suggest-all", {
      method: "POST",
    }),
  resolveUnmatched: (
    id: number,
    payload: {
      action: "organize" | "ignore"
      media_id?: number
      season?: number
      episode?: number
    }
  ) =>
    request<ResolveUnmatchedResponse>(`/api/unmatched/${id}/resolve`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  searchSubtitles: (
    title: string,
    tmdbId?: number,
    lang: "zh" | "en" | "all" = "zh",
    season?: number,
    episode?: number,
    mediaType?: string,
    mediaId?: number,
    relativePath?: string,
    providers?: string[],
    keyword?: string
  ) => {
    const qs = new URLSearchParams()
    qs.set("title", title)
    if (tmdbId) qs.set("tmdb_id", String(tmdbId))
    if (mediaId) qs.set("media_id", String(mediaId))
    if (mediaType) qs.set("media_type", mediaType)
    if (relativePath) qs.set("relative_path", relativePath)
    qs.set("lang", lang)
    if (season !== undefined) qs.set("season", String(season))
    if (episode !== undefined) qs.set("episode", String(episode))
    if (providers && providers.length > 0) qs.set("providers", providers.join(","))
    if (keyword && keyword.trim()) qs.set("keyword", keyword.trim())
    return request<SubtitleCandidate[]>(`/api/subtitles/search?${qs.toString()}`)
  },
  rejectSubtitle: (payload: {
    media_id: number
    provider: string
    candidate_id: string
    download_url: string
    filename: string
    relative_path?: string
    episode?: number
    reason?: string
  }) =>
    request<RejectSubtitleResponse>("/api/subtitles/reject", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  clearSubtitleRejections: (
    mediaId: number,
    relativePath?: string,
    episode?: number,
    candidateKey?: string
  ) => {
    const qs = new URLSearchParams()
    if (relativePath) qs.set("relative_path", relativePath)
    if (episode !== undefined) qs.set("episode", String(episode))
    if (candidateKey) qs.set("candidate_key", candidateKey)
    const q = qs.toString()
    return request<RejectSubtitleResponse>(
      `/api/subtitles/rejections/${mediaId}${q ? `?${q}` : ""}`,
      { method: "DELETE" }
    )
  },
  getSubhdStatus: () => request<SubhdSessionStatus>("/api/subtitles/subhd/status"),
  saveSubhdCookies: (cookies: string) =>
    request<SubhdSessionStatus>("/api/subtitles/subhd/cookies", {
      method: "POST",
      body: JSON.stringify({ cookies }),
    }),
  getCueGuardStatus: () => request<CueGuardStatus>("/api/subtitles/cue-guard/status"),
  prepareCueGuard: () =>
    request<CueGuardPrepareResponse>("/api/subtitles/cue-guard/prepare", {
      method: "POST",
    }),
  uploadSubtitles: (
    mediaId: number,
    files: File[],
    overrides?: Array<{
      filename: string
      language?: string
      season?: number | null
      episode?: number | null
    }>
  ) => {
    const fd = new FormData()
    if (overrides && overrides.length > 0) {
      fd.append("overrides", JSON.stringify(overrides))
    }
    for (const file of files) {
      fd.append("file", file, file.name)
    }
    return requestFormData<UploadSubtitlesResponse>(
      `/api/media/${mediaId}/subtitles/upload`,
      fd
    )
  },
  previewSeasonReplace: (mediaId: number, archive: File) => {
    const fd = new FormData()
    fd.append("file", archive, archive.name)
    return requestFormData<SeasonReplacePreviewResponse>(
      `/api/media/${mediaId}/subtitles/season-replace/preview`,
      fd
    )
  },
  applySeasonReplace: (mediaId: number, archive: File) => {
    const fd = new FormData()
    fd.append("file", archive, archive.name)
    return requestFormData<SeasonReplaceApplyResponse>(
      `/api/media/${mediaId}/subtitles/season-replace/apply`,
      fd
    )
  },
  downloadSubtitle: (payload: {
    media_id: number
    provider: string
    candidate_id: string
    download_url: string
    filename: string
    language: string
    episode?: number
    relative_path?: string
    auto_translate?: boolean
  }) =>
    request<DownloadSubtitleResponse>("/api/subtitles/download", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  autoGrabSubtitles: (payload?: {
    ids?: number[]
    relative_paths?: string[]
    min_score?: number
    limit?: number
    background?: boolean
    fallback_llm?: boolean
  }) =>
    request<AutoGrabSubtitlesResponse>("/api/subtitles/auto-grab", {
      method: "POST",
      body: JSON.stringify(payload ?? {}),
    }),
  translateSubtitle: (media_id: number, relative_path?: string) =>
    request<TranslateSubtitleResponse>("/api/subtitles/translate", {
      method: "POST",
      body: JSON.stringify(
        relative_path ? { media_id, relative_path } : { media_id }
      ),
    }),
  auditLibraryIdentity: (payload?: { ids?: number[]; limit?: number }) =>
    request<IdentityAuditReport>("/api/library/audit-identity", {
      method: "POST",
      body: JSON.stringify(payload ?? {}),
    }),
  fixLibraryIdentity: (payload: {
    media_id: number
    action: "rebind_tmdb" | "move_to_season" | "archive_abnormal_seasons" | string
    target_tmdb_id?: number | null
    target_season?: number | null
    write_nfo?: boolean
  }) =>
    request<FixIdentityResponse>("/api/library/fix-identity", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  planLibraryCollections: () =>
    request<CollectionPlanResponse>("/api/library/collections/plan", {
      method: "POST",
    }),
  syncLibraryCollections: (collectionKeys?: string[]) =>
    request<SyncCollectionsResponse>("/api/library/collections/sync-jellyfin", {
      method: "POST",
      body: JSON.stringify({ collection_keys: collectionKeys ?? [] }),
    }),
  previewSplitFranchisePack: (mediaId: number) =>
    request<SplitPackPreviewResponse>("/api/library/split-pack/preview", {
      method: "POST",
      body: JSON.stringify({ media_id: mediaId }),
    }),
  executeSplitFranchisePack: (mediaId: number, items: SplitPackPlanItem[]) =>
    request<SplitPackExecuteResponse>("/api/library/split-pack/execute", {
      method: "POST",
      body: JSON.stringify({ media_id: mediaId, items }),
    }),
  getLlmUsage: () => request<LlmUsageStatsResponse>("/api/llm/usage"),
  clearLlmUsage: () =>
    request<{ deleted: number }>("/api/llm/usage", { method: "DELETE" }),
}

export interface LlmModelUsageSummary {
  model: string
  label: string
  base_url: string
  configured: boolean
  status: "ready" | "cooling_down" | string
  cooldown_remaining_secs: number | null
  cooldown_reason: string | null
  today_calls: number
  all_calls: number
  ok_calls: number
  rate_limited_calls: number
  error_calls: number
  prompt_tokens: number
  completion_tokens: number
  total_tokens: number
  avg_latency_ms: number
}

export interface LlmHourlyBucket {
  hour_label: string
  calls: number
  ok_calls: number
  rate_limited_calls: number
  total_tokens: number
}

export interface LlmUsageEvent {
  id: number
  purpose: "translate" | "review" | string
  model: string
  base_url: string
  media_title: string | null
  prompt_tokens: number
  completion_tokens: number
  total_tokens: number
  estimated: boolean
  latency_ms: number
  status: "ok" | "rate_limited" | "error" | string
  error_message: string | null
  created_at: string
}

export interface LlmUsageStatsResponse {
  routing_strategy: "failover" | "round_robin" | string
  configured_models: number
  today_calls: number
  today_ok: number
  today_rate_limited: number
  today_errors: number
  today_prompt_tokens: number
  today_completion_tokens: number
  today_total_tokens: number
  all_calls: number
  all_ok: number
  all_rate_limited: number
  all_errors: number
  all_prompt_tokens: number
  all_completion_tokens: number
  all_total_tokens: number
  avg_latency_ms: number
  models: LlmModelUsageSummary[]
  hourly: LlmHourlyBucket[]
  recent: LlmUsageEvent[]
}

export interface IdentityAuditIssue {
  media_id: number
  current_title: string
  current_original_title: string | null
  current_year: number | null
  current_tmdb_id: number
  library_path: string
  issue_kind: "wrong_title" | "wrong_adaptation" | "episode_count_mismatch" | "wrong_season_at_root" | "franchise_pack" | string
  confidence: "high" | "medium" | string
  reason: string
  evidence_files: string[]
  local_episode_count: number
  tmdb_episode_count: number | null
  suggested_action: "rebind_tmdb" | "move_to_season" | string
  suggested_tmdb_id: number | null
  suggested_title: string | null
  suggested_original_title: string | null
  suggested_year: number | null
  suggested_tmdb_episodes: number | null
  suggested_season: number | null
}

export interface IdentityAuditReport {
  scanned: number
  issues: IdentityAuditIssue[]
}

export interface FixIdentityResponse {
  ok: boolean
  media_id: number
  action: string
  nfo_path: string | null
  moved_files: number
  message: string
}

export interface CollectionMemberSummary {
  media_id: number
  tmdb_id: number
  media_type: string
  title: string
  year: number | null
  jellyfin_item_id: string | null
  poster_path: string | null
}

export interface PlannedCollection {
  key: string
  name: string
  source: "tmdb" | "franchise" | "hybrid" | string
  tmdb_collection_id: number | null
  lead_media_id: number
  movie_count: number
  tv_count: number
  year_min: number | null
  year_max: number | null
  jellyfin_ready_count: number
  members: CollectionMemberSummary[]
}

export interface CollectionPlanResponse {
  total_media_scanned: number
  tmdb_enriched: number
  collections: PlannedCollection[]
}

export interface SeriesEntry extends TmdbSummary {
  group: "collection" | "franchise" | string
  request_status: string | null
  is_unreleased: boolean
  media_id: number | null
}

export interface MediaSeriesResponse {
  series_name: string
  tmdb_collection_id: number | null
  overview: string | null
  poster_path: string | null
  backdrop_path: string | null
  franchise_stem: string | null
  collection_items: SeriesEntry[]
  franchise_items: SeriesEntry[]
  total_count: number
  in_library_count: number
  missing_released_count: number
}

export interface BatchCreateRequestsResponse {
  created_count: number
  skipped_in_library: number
  skipped_requested: number
  requests: MediaRequest[]
}

export interface SyncCollectionsResponse {
  ok: boolean
  synced_collections: number
  created_collections: number
  added_items: number
  message: string
}

export interface SplitPackPlanItem {
  source_subdir: string
  action: "move_movie" | "move_tv_season" | "archive_extra" | string
  detected_kind: "movie" | "tv" | "extra" | string
  detected_title: string
  detected_year: number | null
  video_count: number
  matched_tmdb_id: number | null
  matched_title: string | null
  matched_original_title: string | null
  matched_year: number | null
  target_season: number | null
  target_dir: string
  note: string
}

export interface SplitPackPreviewResponse {
  media_id: number
  source_path: string
  items: SplitPackPlanItem[]
}

export interface SplitPackExecuteResponse {
  ok: boolean
  media_id: number
  moved_works: number
  archived_extras: number
  created_dirs: string[]
  message: string
}

export function tmdbPosterUrl(path: string | null | undefined): string | null {
  if (!path) return null
  return `https://image.tmdb.org/t/p/w342${path}`
}

export function tmdbBackdropUrl(path: string | null | undefined): string | null {
  if (!path) return null
  return `https://image.tmdb.org/t/p/w780${path}`
}

export function tmdbProfileUrl(path: string | null | undefined): string | null {
  if (!path) return null
  return `https://image.tmdb.org/t/p/w185${path}`
}

export function mediaPosterUrl(
  mediaId: number,
  cacheKey?: string | number | null
): string {
  const v = cacheKey != null && String(cacheKey).trim() ? `?v=${encodeURIComponent(String(cacheKey))}` : ""
  return `/api/media/${mediaId}/image/poster${v}`
}

export function mediaBackdropUrl(
  mediaId: number,
  cacheKey?: string | number | null
): string {
  const v = cacheKey != null && String(cacheKey).trim() ? `?v=${encodeURIComponent(String(cacheKey))}` : ""
  return `/api/media/${mediaId}/image/backdrop${v}`
}

export function jellyfinPlayUrl(
  jellyfinUrl: string | null | undefined,
  jellyfinItemId: string | null | undefined
): string | null {
  const base = jellyfinUrl?.trim().replace(/\/+$/, "")
  const itemId = jellyfinItemId?.trim()
  if (!base || !itemId) return null
  return `${base}/web/index.html#!/details?id=${encodeURIComponent(itemId)}`
}

export function canonicalSubtitleRejectionKey(
  provider: string,
  id: string,
  downloadUrl: string
): string {
  const prov = provider.trim().toLowerCase()
  const trimmedId = id.trim()
  if (trimmedId && !trimmedId.startsWith("http")) {
    return `${prov}:${trimmedId}`
  }
  const baseUrl = (downloadUrl.split("?")[0] ?? downloadUrl).trim()
  return `${prov}:${baseUrl}`
}

export function formatBytes(bytes: number | null | undefined): string {
  if (!bytes || bytes <= 0) return "-"
  const units = ["B", "KB", "MB", "GB", "TB"]
  let value = bytes
  let idx = 0
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024
    idx += 1
  }
  return `${value.toFixed(value >= 100 ? 0 : 1)} ${units[idx]}`
}
