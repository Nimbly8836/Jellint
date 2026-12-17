import { useState } from "react"
import { useQuery } from "@tanstack/react-query"
import {
  Building2,
  Calendar,
  CheckCircle2,
  Clapperboard,
  Clock,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  Film,
  FolderOpen,
  Play,
  Sparkles,
  Star,
  Subtitles,
  Tv,
  User,
  Wand2,
} from "lucide-react"
import { Link, useNavigate } from "react-router-dom"

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { ScrollArea } from "@/components/ui/scroll-area"
import { Skeleton } from "@/components/ui/skeleton"
import { SeriesCompletionSection } from "@/components/series-completion"
import {
  api,
  jellyfinPlayUrl,
  mediaBackdropUrl,
  mediaPosterUrl,
  tmdbBackdropUrl,
  tmdbPosterUrl,
  tmdbProfileUrl,
  type EpisodeSubtitleItem,
  type MediaItem,
} from "@/lib/api"

export function MediaPosterImage({
  media,
  className = "h-full w-full object-cover",
}: {
  media: Pick<MediaItem, "id" | "title" | "media_type" | "poster_path"> & {
    tmdb_id?: number
  }
  className?: string
}) {
  const [stage, setStage] = useState<0 | 1 | 2>(0)
  const localUrl = mediaPosterUrl(media.id, media.tmdb_id ?? media.poster_path)
  const tmdbUrl = tmdbPosterUrl(media.poster_path)
  const src = stage === 0 ? localUrl : stage === 1 && tmdbUrl ? tmdbUrl : null

  if (!src) {
    return (
      <div className="flex h-full w-full flex-col items-center justify-center gap-2 bg-gradient-to-br from-muted/80 via-card to-background p-3 text-center">
        {media.media_type === "movie" ? (
          <Film className="size-8 text-muted-foreground/60" />
        ) : (
          <Tv className="size-8 text-muted-foreground/60" />
        )}
        <span className="line-clamp-3 text-xs font-medium text-muted-foreground">
          {media.title}
        </span>
      </div>
    )
  }

  return (
    <img
      src={src}
      alt={media.title}
      loading="lazy"
      className={className}
      onError={() => setStage((s) => (s === 0 && tmdbUrl ? 1 : 2))}
    />
  )
}

function statusPill(status: string) {
  switch (status) {
    case "embedded":
      return <Badge className="bg-success/15 text-success">内封中字</Badge>
    case "external":
      return <Badge className="bg-success/15 text-success">外挂中字</Badge>
    case "llm":
      return <Badge className="bg-chart-2/15 text-chart-2">LLM 双语</Badge>
    case "ignored":
      return (
        <Badge variant="outline" className="text-muted-foreground">
          无需字幕
        </Badge>
      )
    case "missing":
      return <Badge variant="destructive">缺中字</Badge>
    default:
      return <Badge variant="outline">未检测</Badge>
  }
}

export function SeerrMediaDetailDialog({
  media,
  onClose,
  onInspectFiles,
  onSearchSubtitles,
  onSearchEpisodeSubtitle,
  onAutoGrabMissingEpisodes,
  onTranslate,
  onPreviewRename,
  onToggleIgnore,
  translating,
  ignoring,
}: {
  media: MediaItem | null
  onClose: () => void
  onInspectFiles?: (item: MediaItem) => void
  onSearchSubtitles?: (item: MediaItem) => void
  onSearchEpisodeSubtitle?: (item: MediaItem, ep: EpisodeSubtitleItem) => void
  onAutoGrabMissingEpisodes?: (item: MediaItem, relativePaths: string[]) => void
  onTranslate?: (item: MediaItem) => void
  onPreviewRename?: (item: MediaItem) => void
  onToggleIgnore?: (item: MediaItem) => void
  translating?: boolean
  ignoring?: boolean
}) {
  const navigate = useNavigate()
  const [backdropFailed, setBackdropFailed] = useState(false)

  const settingsQuery = useQuery({
    queryKey: ["settings"],
    queryFn: api.getSettings,
    staleTime: 60_000,
    enabled: media !== null,
  })

  const detailQuery = useQuery({
    queryKey: ["tmdb-detail", media?.media_type, media?.tmdb_id],
    queryFn: () => api.discoverDetail(media!.media_type, media!.tmdb_id),
    enabled: media !== null && media.tmdb_id > 0,
    staleTime: 300_000,
  })

  const similarQuery = useQuery({
    queryKey: ["tmdb-similar", media?.media_type, media?.tmdb_id],
    queryFn: () =>
      api.discoverItemRecommendations(media!.media_type, media!.tmdb_id),
    enabled: media !== null && media.tmdb_id > 0,
    staleTime: 300_000,
  })

  const subEpisodesQuery = useQuery({
    queryKey: ["subtitle-episodes", media?.id],
    queryFn: () => api.getMediaSubtitleEpisodes(media!.id),
    enabled:
      media !== null &&
      media.media_type === "tv" &&
      Boolean(media.library_path) &&
      media.subtitle_status === "missing",
    staleTime: 30_000,
  })

  const detail = detailQuery.data
  const summary = detail?.summary
  const playUrl = media
    ? jellyfinPlayUrl(settingsQuery.data?.jellyfin.url, media.jellyfin_item_id)
    : null

  const backdropSrc = media
    ? tmdbBackdropUrl(summary?.backdrop_path) ??
      mediaBackdropUrl(media.id, media.tmdb_id ?? media.backdrop_path)
    : null

  const detailYear = summary?.release_date?.slice(0, 4)
  const overview = summary?.overview || media?.overview || "暂无剧情简介。"
  const directors = detail?.directors ?? []
  const writers = detail?.writers ?? []
  const studios = detail?.studios ?? []
  const cast = (detail?.cast ?? []).slice(0, 10)
  const similar = (similarQuery.data ?? []).slice(0, 8)

  return (
    <Dialog
      open={media !== null}
      onOpenChange={(open) => {
        if (!open) {
          setBackdropFailed(false)
          onClose()
        }
      }}
    >
      <DialogContent className="flex max-h-[90vh] flex-col gap-0 overflow-hidden p-0 sm:max-w-3xl">
        <DialogHeader className="sr-only">
          <DialogTitle>{media?.title ?? "媒体详情"}</DialogTitle>
          <DialogDescription>
            查看本地入库状态、字幕体检、演职员信息与快捷操作
          </DialogDescription>
        </DialogHeader>

        {media && (
          <>
            <ScrollArea className="min-h-0 flex-1">
              <div className="flex flex-col">
                {/* 16:9 Atmospheric Backdrop Header */}
                <div className="relative h-48 w-full overflow-hidden bg-muted sm:h-56">
                  {backdropSrc && !backdropFailed ? (
                    <img
                      src={backdropSrc}
                      alt={media.title}
                      className="h-full w-full object-cover"
                      onError={() => setBackdropFailed(true)}
                    />
                  ) : (
                    <div className="h-full w-full bg-gradient-to-br from-primary/20 via-card to-background" />
                  )}
                  <div className="absolute inset-0 bg-gradient-to-t from-card via-card/65 to-transparent" />

                  <div className="absolute right-4 bottom-3 left-4 flex items-end gap-4">
                    <div className="aspect-[2/3] w-24 shrink-0 overflow-hidden rounded-xl border border-border/80 bg-card shadow-lg sm:w-28">
                      <MediaPosterImage
                        media={{
                          id: media.id,
                          title: media.title,
                          media_type: media.media_type,
                          poster_path: summary?.poster_path ?? media.poster_path,
                        }}
                      />
                    </div>
                    <div className="flex min-w-0 flex-1 flex-col gap-1.5 pb-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <Badge className="bg-success/20 text-success">
                          <CheckCircle2 className="mr-1 size-3" />
                          已在库
                        </Badge>
                        <Badge variant="secondary">
                          {media.media_type === "movie" ? "电影" : "剧集"}
                        </Badge>
                        {media.is_anime && <Badge variant="outline">日漫</Badge>}
                        {statusPill(media.subtitle_status)}
                        {!media.naming_compliant && media.library_path && (
                          <Badge className="bg-warning/15 text-warning">待整理命名</Badge>
                        )}
                      </div>
                      <h2 className="truncate text-lg font-semibold tracking-tight sm:text-xl">
                        {media.title}
                      </h2>
                      {(summary?.original_title || media.original_title) &&
                        (summary?.original_title || media.original_title) !== media.title && (
                          <p className="truncate text-xs text-muted-foreground">
                            {summary?.original_title || media.original_title}
                          </p>
                        )}
                      <div className="flex flex-wrap items-center gap-3 text-xs text-muted-foreground tabular-nums">
                        {(detailYear || media.year) && (
                          <span className="flex items-center gap-1">
                            <Calendar className="size-3.5" />
                            {detailYear || media.year}
                          </span>
                        )}
                        {summary && summary.vote_average > 0 && (
                          <span className="flex items-center gap-1 font-medium text-warning">
                            <Star className="size-3.5 fill-current" />
                            {summary.vote_average.toFixed(1)}
                          </span>
                        )}
                        {detail?.runtime && (
                          <span className="flex items-center gap-1">
                            <Clock className="size-3.5" />
                            {detail.runtime} 分钟
                          </span>
                        )}
                        {detail?.number_of_seasons && (
                          <span>
                            {detail.number_of_seasons} 季
                            {detail.number_of_episodes
                              ? ` · ${detail.number_of_episodes} 集`
                              : ""}
                          </span>
                        )}
                      </div>
                    </div>
                  </div>
                </div>

                {/* Body Content */}
                <div className="flex flex-col gap-5 p-5">
                  {/* Local Library Status + Action Deck */}
                  <div className="flex flex-col gap-3 rounded-2xl border border-border/75 bg-background/50 p-3.5">
                    <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                      <span className="font-medium">
                        本地媒体库状态：{media.subtitle_summary || "已入库"}
                      </span>
                      {media.library_path && (
                        <span className="max-w-full truncate font-mono text-muted-foreground">
                          {media.library_path}
                        </span>
                      )}
                    </div>

                    {/* Missing-episode quick pills for TV shows */}
                    {subEpisodesQuery.data &&
                      subEpisodesQuery.data.missing_episodes.length > 0 && (
                        <div className="flex flex-col gap-2 rounded-xl border border-destructive/25 bg-destructive/8 p-2.5">
                          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                            <span className="font-medium text-foreground">
                              缺中字分集明细（
                              <span className="tabular-nums text-destructive">
                                {subEpisodesQuery.data.missing_episodes.length}
                              </span>{" "}
                              /{" "}
                              <span className="tabular-nums">
                                {subEpisodesQuery.data.total_episodes}
                              </span>{" "}
                              集，点击单集直接定向搜字幕）：
                            </span>
                            {onAutoGrabMissingEpisodes && (
                              <Button
                                size="sm"
                                variant="secondary"
                                className="h-7 rounded-lg px-2.5 text-xs"
                                onClick={() => {
                                  const paths =
                                    subEpisodesQuery.data!.missing_episodes.map(
                                      (e) => e.relative_path
                                    )
                                  onClose()
                                  onAutoGrabMissingEpisodes(media, paths)
                                }}
                              >
                                <Subtitles data-icon="inline-start" />
                                只自动补这 {subEpisodesQuery.data.missing_episodes.length} 集
                              </Button>
                            )}
                          </div>
                          <div className="flex flex-wrap gap-1.5">
                            {subEpisodesQuery.data.missing_episodes.map((ep) => (
                              <button
                                key={ep.relative_path}
                                type="button"
                                title={`点击定向搜索 ${ep.label} (${ep.filename})`}
                                onClick={() => {
                                  onClose()
                                  if (onSearchEpisodeSubtitle) {
                                    onSearchEpisodeSubtitle(media, ep)
                                  } else if (onSearchSubtitles) {
                                    onSearchSubtitles(media)
                                  }
                                }}
                                className="inline-flex items-center gap-1 rounded-lg border border-destructive/35 bg-background/80 px-2 py-0.5 font-mono text-[11px] font-medium text-foreground tabular-nums transition-colors hover:border-primary hover:bg-primary/10 hover:text-primary"
                              >
                                <span>{ep.label}</span>
                              </button>
                            ))}
                          </div>
                        </div>
                      )}

                    <div className="flex flex-wrap items-center gap-2">
                      {playUrl && (
                        <Button
                          size="sm"
                          render={
                            <a href={playUrl} target="_blank" rel="noreferrer" />
                          }
                        >
                          <Play data-icon="inline-start" />
                          在 Jellyfin 中播放
                        </Button>
                      )}
                      {onInspectFiles && media.library_path && (
                        <Button
                          size="sm"
                          variant="secondary"
                          onClick={() => {
                            onClose()
                            onInspectFiles(media)
                          }}
                        >
                          <FolderOpen data-icon="inline-start" />
                          文件与重复清理
                        </Button>
                      )}
                      {onSearchSubtitles && (
                        <Button
                          size="sm"
                          variant="outline"
                          onClick={() => {
                            onClose()
                            onSearchSubtitles(media)
                          }}
                        >
                          <Subtitles data-icon="inline-start" />
                          搜字幕
                        </Button>
                      )}
                      {onTranslate && media.library_path && (
                        <Button
                          size="sm"
                          variant="outline"
                          disabled={translating}
                          onClick={() => onTranslate(media)}
                        >
                          <Sparkles data-icon="inline-start" />
                          {media.media_type === "tv" ? "LLM 整季翻译" : "LLM 双语翻译"}
                        </Button>
                      )}
                      {onPreviewRename && media.library_path && (
                        <Button
                          size="sm"
                          variant="outline"
                          onClick={() => {
                            onClose()
                            onPreviewRename(media)
                          }}
                        >
                          <Wand2 data-icon="inline-start" />
                          整理命名
                        </Button>
                      )}
                      <Button
                        size="sm"
                        variant="outline"
                        render={
                          <Link
                            to={`/downloads?q=${encodeURIComponent(
                              media.original_title || media.title
                            )}&media_id=${media.id}`}
                          />
                        }
                      >
                        <Download data-icon="inline-start" />
                        挑种洗版
                      </Button>
                      {onToggleIgnore && (
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={ignoring}
                          onClick={() => onToggleIgnore(media)}
                        >
                          {media.subtitle_status === "ignored" ? (
                            <Eye data-icon="inline-start" />
                          ) : (
                            <EyeOff data-icon="inline-start" />
                          )}
                          {media.subtitle_status === "ignored"
                            ? "恢复缺字检测"
                            : "无需字幕"}
                        </Button>
                      )}
                    </div>
                  </div>

                  {/* Tagline & Genres */}
                  {(detail?.tagline || (detail?.genres && detail.genres.length > 0)) && (
                    <div className="flex flex-col gap-2">
                      {detail?.tagline && (
                        <p className="text-sm italic text-muted-foreground">
                          “{detail.tagline}”
                        </p>
                      )}
                      {detail?.genres && detail.genres.length > 0 && (
                        <div className="flex flex-wrap gap-1.5">
                          {detail.genres.map((g) => (
                            <Badge key={g} variant="secondary">
                              {g}
                            </Badge>
                          ))}
                        </div>
                      )}
                    </div>
                  )}

                  {/* Overview */}
                  <div className="flex flex-col gap-1.5">
                    <h3 className="text-xs font-semibold tracking-wider text-muted-foreground uppercase">
                      剧情简介
                    </h3>
                    {detailQuery.isLoading ? (
                      <div className="flex flex-col gap-1.5">
                        <Skeleton className="h-4 w-full" />
                        <Skeleton className="h-4 w-5/6" />
                      </div>
                    ) : (
                      <p className="text-sm leading-relaxed text-foreground/90">
                        {overview}
                      </p>
                    )}
                  </div>

                  {/* Directors / Writers / Studios */}
                  {(directors.length > 0 ||
                    writers.length > 0 ||
                    studios.length > 0) && (
                    <div className="flex flex-wrap gap-2 text-xs">
                      {directors.slice(0, 3).map((d) => (
                        <button
                          key={`dir-${d.id}-${d.role ?? ""}`}
                          type="button"
                          className="inline-flex items-center gap-1.5 rounded-lg border border-border/70 bg-background/60 px-2.5 py-1 hover:bg-muted/60"
                          title={`点击查看 ${d.name} 执导的作品`}
                          onClick={() => {
                            onClose()
                            navigate(`/discover?person=${d.id}&role=director`)
                          }}
                        >
                          <Clapperboard className="size-3.5 text-muted-foreground" />
                          <span className="text-muted-foreground">导演</span>
                          <span className="font-medium">{d.name}</span>
                        </button>
                      ))}
                      {writers.slice(0, 2).map((w) => (
                        <button
                          key={`wri-${w.id}-${w.role ?? ""}`}
                          type="button"
                          className="inline-flex items-center gap-1.5 rounded-lg border border-border/70 bg-background/60 px-2.5 py-1 hover:bg-muted/60"
                          title={`点击查看 ${w.name} 编剧/原作作品`}
                          onClick={() => {
                            onClose()
                            navigate(`/discover?person=${w.id}&role=writer`)
                          }}
                        >
                          <span className="text-muted-foreground">编剧</span>
                          <span className="font-medium">{w.name}</span>
                        </button>
                      ))}
                      {studios.slice(0, 3).map((co) => (
                        <button
                          key={`co-${co.id}`}
                          type="button"
                          className="inline-flex items-center gap-1.5 rounded-lg border border-border/70 bg-background/60 px-2.5 py-1 hover:bg-muted/60"
                          onClick={() => {
                            onClose()
                            navigate(
                              `/discover?company=${co.id}&company_name=${encodeURIComponent(co.name)}`
                            )
                          }}
                        >
                          <Building2 className="size-3.5 text-muted-foreground" />
                          <span>{co.name}</span>
                        </button>
                      ))}
                    </div>
                  )}

                  {/* Cast Portraits */}
                  {cast.length > 0 && (
                    <div className="flex flex-col gap-2">
                      <h3 className="text-xs font-semibold tracking-wider text-muted-foreground uppercase">
                        主要演员（点击查看相关作品）
                      </h3>
                      <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
                        {cast.map((p) => {
                          const avatar = tmdbProfileUrl(p.profile_path)
                          return (
                            <button
                              key={p.id}
                              type="button"
                              className="flex items-center gap-2 rounded-xl border border-border/70 bg-background/50 p-2 text-left transition-colors hover:bg-muted/50"
                              title={`点击查看 ${p.name} 出演/配音的作品`}
                              onClick={() => {
                                onClose()
                                navigate(`/discover?person=${p.id}&role=cast`)
                              }}
                            >
                              <div className="size-9 shrink-0 overflow-hidden rounded-full bg-muted">
                                {avatar ? (
                                  <img
                                    src={avatar}
                                    alt={p.name}
                                    loading="lazy"
                                    className="size-full object-cover"
                                  />
                                ) : (
                                  <div className="flex size-full items-center justify-center">
                                    <User className="size-4 text-muted-foreground" />
                                  </div>
                                )}
                              </div>
                              <div className="flex min-w-0 flex-1 flex-col">
                                <span className="truncate text-xs font-medium">
                                  {p.name}
                                </span>
                                {p.role && (
                                  <span className="truncate text-[11px] text-muted-foreground">
                                    {p.role}
                                  </span>
                                )}
                              </div>
                            </button>
                          )
                        })}
                      </div>
                    </div>
                  )}

                  {/* Same-Series / Franchise Completion */}
                  {media.tmdb_id > 0 && (
                    <SeriesCompletionSection
                      mediaType={media.media_type}
                      tmdbId={media.tmdb_id}
                      onSelectItem={(sim) => {
                        onClose()
                        navigate(`/discover?q=${encodeURIComponent(sim.title)}`)
                      }}
                    />
                  )}

                  {/* Similar / Recommended */}
                  {similar.length > 0 && (
                    <div className="flex flex-col gap-2">
                      <h3 className="text-xs font-semibold tracking-wider text-muted-foreground uppercase">
                        相似推荐
                      </h3>
                      <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
                        {similar.map((sim) => {
                          const pUrl = tmdbPosterUrl(sim.poster_path)
                          return (
                            <button
                              key={`${sim.media_type}-${sim.tmdb_id}`}
                              type="button"
                              className="group flex flex-col overflow-hidden rounded-xl border border-border/70 bg-background/50 text-left transition-colors hover:border-primary/50"
                              onClick={() => {
                                onClose()
                                navigate(
                                  `/discover?q=${encodeURIComponent(sim.title)}`
                                )
                              }}
                            >
                              <div className="aspect-[2/3] w-full overflow-hidden bg-muted">
                                {pUrl ? (
                                  <img
                                    src={pUrl}
                                    alt={sim.title}
                                    loading="lazy"
                                    className="h-full w-full object-cover transition-transform duration-300 group-hover:scale-105"
                                  />
                                ) : (
                                  <div className="flex h-full w-full items-center justify-center">
                                    <Film className="size-6 text-muted-foreground/60" />
                                  </div>
                                )}
                              </div>
                              <div className="flex flex-col gap-0.5 p-2">
                                <span className="truncate text-xs font-medium">
                                  {sim.title}
                                </span>
                                <span className="text-[11px] text-muted-foreground tabular-nums">
                                  {sim.release_date?.slice(0, 4) || "-"} · ★{" "}
                                  {sim.vote_average.toFixed(1)}
                                </span>
                              </div>
                            </button>
                          )
                        })}
                      </div>
                    </div>
                  )}
                </div>
              </div>
            </ScrollArea>

            <DialogFooter className="flex flex-wrap items-center justify-between gap-2 border-t border-border/70 bg-card/90 px-5 py-3">
              {media.tmdb_id > 0 ? (
                <Button
                  size="sm"
                  variant="ghost"
                  render={
                    <a
                      href={`https://www.themoviedb.org/${media.media_type}/${media.tmdb_id}`}
                      target="_blank"
                      rel="noreferrer"
                    />
                  }
                >
                  <ExternalLink data-icon="inline-start" />
                  TMDB #{media.tmdb_id}
                </Button>
              ) : (
                <span />
              )}
              <Button size="sm" onClick={onClose}>
                关闭
              </Button>
            </DialogFooter>
          </>
        )}
      </DialogContent>
    </Dialog>
  )
}
