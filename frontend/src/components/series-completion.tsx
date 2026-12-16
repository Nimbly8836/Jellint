import { useEffect, useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  Check,
  CheckCircle2,
  Clock,
  Download,
  Film,
  Layers,
  Loader2,
  Plus,
  Sparkles,
  Tv,
} from "lucide-react"
import { Link } from "react-router-dom"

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
import {
  api,
  tmdbPosterUrl,
  type MediaSeriesResponse,
  type SeriesEntry,
  type TmdbSummary,
} from "@/lib/api"
import { cn } from "@/lib/utils"

function entryKey(entry: Pick<SeriesEntry, "media_type" | "tmdb_id">) {
  return `${entry.media_type}:${entry.tmdb_id}`
}

function isRequestable(entry: SeriesEntry) {
  return !entry.in_library && !entry.is_unreleased && !entry.request_status
}

function toRequestPayload(entry: SeriesEntry) {
  const yearNum = entry.release_date?.slice(0, 4)
  const parsedYear = yearNum && /^\d{4}$/.test(yearNum) ? Number(yearNum) : null
  return {
    tmdb_id: entry.tmdb_id,
    media_type: entry.media_type,
    title: entry.title,
    original_title: entry.original_title,
    year: parsedYear,
    overview: entry.overview || null,
    poster_path: entry.poster_path,
    backdrop_path: entry.backdrop_path,
    is_anime: entry.is_anime,
    scope: "all",
  }
}

function requestStatusLabel(status: string) {
  switch (status) {
    case "downloading":
      return "下载中"
    case "completed":
      return "已推种"
    case "searching":
    case "pending":
    case "submitted":
      return "搜种中"
    default:
      return "已请求"
  }
}

function SeriesEntryCard({
  entry,
  isCurrent,
  selected,
  onToggleSelect,
  onQuickRequest,
  onSelectItem,
  quickPending,
}: {
  entry: SeriesEntry
  isCurrent: boolean
  selected: boolean
  onToggleSelect: (entry: SeriesEntry) => void
  onQuickRequest: (entry: SeriesEntry) => void
  onSelectItem?: (summary: TmdbSummary) => void
  quickPending: boolean
}) {
  const poster = tmdbPosterUrl(entry.poster_path)
  const year = entry.release_date?.slice(0, 4)
  const canRequest = isRequestable(entry)

  return (
    <div
      className={cn(
        "group relative flex flex-col overflow-hidden rounded-xl border bg-background/55 transition-all",
        isCurrent
          ? "border-primary/70 ring-1 ring-primary/40"
          : selected && canRequest
            ? "border-primary/55 bg-primary/5"
            : "border-border/75 hover:border-border"
      )}
    >
      {/* Poster */}
      <div className="relative aspect-[2/3] w-full overflow-hidden bg-muted">
        <button
          type="button"
          className="block size-full text-left"
          onClick={() => {
            if (canRequest) {
              onToggleSelect(entry)
            } else if (onSelectItem) {
              onSelectItem(entry)
            }
          }}
          title={
            canRequest
              ? `点击勾选/取消「${entry.title}」`
              : `查看「${entry.title}」`
          }
        >
          {poster ? (
            <img
              src={poster}
              alt={entry.title}
              loading="lazy"
              className="size-full object-cover transition-transform duration-300 group-hover:scale-105"
            />
          ) : (
            <div className="flex size-full flex-col items-center justify-center gap-1.5 p-2 text-center text-muted-foreground">
              {entry.media_type === "tv" ? (
                <Tv className="size-5 opacity-60" />
              ) : (
                <Film className="size-5 opacity-60" />
              )}
              <span className="line-clamp-2 text-[10px]">{entry.title}</span>
            </div>
          )}
        </button>

        {/* Top-left media type + current pill */}
        <div className="pointer-events-none absolute top-1.5 left-1.5 flex items-center gap-1">
          <span className="rounded-md bg-background/80 px-1.5 py-0.5 text-[10px] font-medium text-foreground backdrop-blur-sm">
            {entry.media_type === "tv" ? "剧集" : "电影"}
          </span>
          {isCurrent && (
            <span className="rounded-md bg-primary/90 px-1.5 py-0.5 text-[10px] font-medium text-primary-foreground">
              当前
            </span>
          )}
        </div>

        {/* Top-right selection checkbox or status icon */}
        <div className="absolute top-1.5 right-1.5">
          {entry.in_library ? (
            <span
              className="flex size-6 items-center justify-center rounded-full bg-success/90 text-primary-foreground shadow-xs"
              title="已在本地媒体库"
            >
              <Check className="size-3.5" />
            </span>
          ) : entry.request_status ? (
            <span
              className="flex size-6 items-center justify-center rounded-full bg-info/90 text-primary-foreground shadow-xs"
              title={requestStatusLabel(entry.request_status)}
            >
              <Download className="size-3.5" />
            </span>
          ) : canRequest ? (
            <button
              type="button"
              onClick={() => onToggleSelect(entry)}
              className={cn(
                "flex size-6 items-center justify-center rounded-full border backdrop-blur-sm transition-colors",
                selected
                  ? "border-primary bg-primary text-primary-foreground shadow-xs"
                  : "border-border/80 bg-background/75 text-transparent hover:border-primary/70"
              )}
              aria-label={`选择 ${entry.title}`}
            >
              <Check className="size-3.5" />
            </button>
          ) : null}
        </div>

        {/* Bottom status overlay */}
        <div className="pointer-events-none absolute inset-x-0 bottom-0 bg-gradient-to-t from-background/95 via-background/60 to-transparent px-2 pt-5 pb-1.5">
          <div className="flex items-center justify-between gap-1 text-[10px] tabular-nums">
            <span className="text-muted-foreground">{year || "待定"}</span>
            {entry.in_library ? (
              <span className="font-medium text-success">已在库</span>
            ) : entry.request_status ? (
              <span className="font-medium text-info">
                {requestStatusLabel(entry.request_status)}
              </span>
            ) : entry.is_unreleased ? (
              <span className="text-muted-foreground">未上映</span>
            ) : (
              <span className="font-medium text-warning">缺失</span>
            )}
          </div>
        </div>
      </div>

      {/* Title & Quick action */}
      <div className="flex flex-1 flex-col justify-between gap-1.5 p-2">
        <button
          type="button"
          className="line-clamp-2 text-left text-xs leading-snug font-medium text-foreground transition-colors hover:text-primary"
          onClick={() => onSelectItem?.(entry)}
          title={entry.title}
        >
          {entry.title}
        </button>

        {canRequest ? (
          <Button
            size="sm"
            variant="outline"
            className="h-7 w-full rounded-lg px-2 text-[11px]"
            disabled={quickPending}
            onClick={() => onQuickRequest(entry)}
          >
            <Plus data-icon="inline-start" />
            单部抓取
          </Button>
        ) : entry.is_unreleased ? (
          <div className="flex h-7 items-center justify-center gap-1 rounded-lg bg-muted/40 text-[11px] text-muted-foreground">
            <Clock className="size-3" />
            尚未上映
          </div>
        ) : entry.in_library ? (
          <div className="flex h-7 items-center justify-center gap-1 rounded-lg bg-success/10 text-[11px] font-medium text-success">
            <CheckCircle2 className="size-3" />
            已入库
          </div>
        ) : (
          <div className="flex h-7 items-center justify-center gap-1 rounded-lg bg-info/10 text-[11px] font-medium text-info">
            <Download className="size-3" />
            {requestStatusLabel(entry.request_status || "searching")}
          </div>
        )}
      </div>
    </div>
  )
}

function SeriesCompletionBody({
  series,
  currentMediaType,
  currentTmdbId,
  onSelectItem,
  compact = false,
}: {
  series: MediaSeriesResponse
  currentMediaType?: string
  currentTmdbId?: number
  onSelectItem?: (summary: TmdbSummary) => void
  compact?: boolean
}) {
  const queryClient = useQueryClient()
  const [selectedKeys, setSelectedKeys] = useState<Set<string>>(new Set())
  const [quickLoadingKey, setQuickLoadingKey] = useState<string | null>(null)
  const [feedback, setFeedback] = useState<{
    tone: "success" | "error"
    text: string
  } | null>(null)

  const hasCollection = series.collection_items.length > 0
  const hasFranchise = series.franchise_items.length > 0

  // Default selection: pre-select all missing released items in the primary group
  // (official collection if present, otherwise franchise items).
  useEffect(() => {
    const primary =
      series.collection_items.length > 0
        ? series.collection_items
        : series.franchise_items
    const initial = new Set<string>()
    for (const item of primary) {
      if (isRequestable(item)) {
        initial.add(entryKey(item))
      }
    }
    setSelectedKeys(initial)
    setFeedback(null)
  }, [series])

  const allEntries = useMemo(
    () => [...series.collection_items, ...series.franchise_items],
    [series]
  )

  const selectedRequestableEntries = useMemo(
    () =>
      allEntries.filter(
        (e) => isRequestable(e) && selectedKeys.has(entryKey(e))
      ),
    [allEntries, selectedKeys]
  )

  const invalidateAll = () => {
    queryClient.invalidateQueries({ queryKey: ["tmdb-series"] })
    queryClient.invalidateQueries({ queryKey: ["tmdb-collection"] })
    queryClient.invalidateQueries({ queryKey: ["requests"] })
    queryClient.invalidateQueries({ queryKey: ["media"] })
    queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
  }

  const batchMutation = useMutation({
    mutationFn: (entries: SeriesEntry[]) =>
      api.createBatchRequests({
        items: entries.map(toRequestPayload),
        skip_existing: true,
        series_name: series.series_name,
      }),
    onSuccess: (res) => {
      invalidateAll()
      if (res.created_count > 0) {
        const skipped = res.skipped_in_library + res.skipped_requested
        setFeedback({
          tone: "success",
          text: `已提交 ${res.created_count} 部作品自动搜种${
            skipped > 0 ? `（自动跳过 ${skipped} 部已在库/已请求）` : ""
          }`,
        })
      } else {
        setFeedback({
          tone: "success",
          text: "所选作品均已在库或已提交搜种，无需重复抓取。",
        })
      }
    },
    onError: (err: Error) => {
      setFeedback({ tone: "error", text: `批量补全失败：${err.message}` })
    },
  })

  const singleMutation = useMutation({
    mutationFn: async (entry: SeriesEntry) => {
      setQuickLoadingKey(entryKey(entry))
      return api.createBatchRequests({
        items: [toRequestPayload(entry)],
        skip_existing: true,
        series_name: series.series_name,
      })
    },
    onSuccess: (res, entry) => {
      invalidateAll()
      setFeedback({
        tone: "success",
        text:
          res.created_count > 0
            ? `已将《${entry.title}》加入自动搜种队列`
            : `《${entry.title}》已在库或已在搜种队列中`,
      })
    },
    onError: (err: Error) => {
      setFeedback({ tone: "error", text: `发起抓取失败：${err.message}` })
    },
    onSettled: () => setQuickLoadingKey(null),
  })

  const toggleSelect = (entry: SeriesEntry) => {
    if (!isRequestable(entry)) return
    const key = entryKey(entry)
    setSelectedKeys((prev) => {
      const next = new Set(prev)
      if (next.has(key)) next.delete(key)
      else next.add(key)
      return next
    })
  }

  const selectAllInGroup = (entries: SeriesEntry[]) => {
    const requestable = entries.filter(isRequestable)
    const allChecked =
      requestable.length > 0 &&
      requestable.every((e) => selectedKeys.has(entryKey(e)))
    setSelectedKeys((prev) => {
      const next = new Set(prev)
      for (const e of requestable) {
        const k = entryKey(e)
        if (allChecked) next.delete(k)
        else next.add(k)
      }
      return next
    })
  }

  const pct =
    series.total_count > 0
      ? Math.round((series.in_library_count / series.total_count) * 100)
      : 0

  const franchiseMissingCount = series.franchise_items.filter(isRequestable).length
  const collectionMissingCount = series.collection_items.filter(isRequestable).length

  return (
    <div className="flex flex-col gap-3 rounded-2xl border border-border/75 bg-background/45 p-3.5">
      {/* Header + Progress + Primary One-Click Action */}
      <div className="flex flex-wrap items-center justify-between gap-2.5">
        <div className="flex min-w-0 flex-1 flex-col gap-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
              <Layers className="size-3.5 text-primary" />
              {series.series_name}
            </span>
            <Badge
              variant="secondary"
              className="text-[11px] tabular-nums"
            >
              已在库 {series.in_library_count} / {series.total_count}
            </Badge>
            {series.missing_released_count > 0 ? (
              <Badge className="bg-warning/15 text-[11px] text-warning tabular-nums">
                缺 {series.missing_released_count} 部可补全
              </Badge>
            ) : (
              <Badge className="bg-success/15 text-[11px] text-success">
                系列已全齐
              </Badge>
            )}
          </div>
          {/* Slim completion bar */}
          <div className="flex items-center gap-2">
            <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
              <div
                className="h-full rounded-full bg-primary transition-all duration-300"
                style={{ width: `${pct}%` }}
              />
            </div>
            <span className="text-[10px] text-muted-foreground tabular-nums">
              {pct}%
            </span>
          </div>
        </div>

        {series.missing_released_count > 0 && (
          <Button
            size="sm"
            className="rounded-xl"
            disabled={
              batchMutation.isPending || selectedRequestableEntries.length === 0
            }
            onClick={() => batchMutation.mutate(selectedRequestableEntries)}
          >
            {batchMutation.isPending ? (
              <Loader2 data-icon="inline-start" className="animate-spin" />
            ) : (
              <Sparkles data-icon="inline-start" />
            )}
            {batchMutation.isPending
              ? "正在加入队列..."
              : selectedRequestableEntries.length > 0
                ? `一键补全所选 (${selectedRequestableEntries.length} 部)`
                : "请勾选待补全作品"}
          </Button>
        )}
      </div>

      {feedback && (
        <div
          className={cn(
            "flex flex-wrap items-center justify-between gap-2 rounded-xl border px-3 py-2 text-xs",
            feedback.tone === "success"
              ? "border-success/35 bg-success/10 text-success"
              : "border-destructive/35 bg-destructive/10 text-destructive"
          )}
        >
          <span>{feedback.text}</span>
          {feedback.tone === "success" && (
            <Link
              to="/downloads"
              className="font-medium underline underline-offset-2"
            >
              前往请求与下载查看进度 →
            </Link>
          )}
        </div>
      )}

      {/* Group 1: Official TMDB Movie Collection */}
      {hasCollection && (
        <div className="flex flex-col gap-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-[11px] font-medium text-muted-foreground">
              TMDB 官方同系列合集（{series.collection_items.length} 部 · 按上映时间排序）
            </span>
            {collectionMissingCount > 0 && (
              <button
                type="button"
                className="text-[11px] font-medium text-primary hover:underline"
                onClick={() => selectAllInGroup(series.collection_items)}
              >
                {series.collection_items
                  .filter(isRequestable)
                  .every((e) => selectedKeys.has(entryKey(e)))
                  ? "取消全选"
                  : `全选缺失 (${collectionMissingCount})`}
              </button>
            )}
          </div>
          <div
            className={cn(
              "grid gap-2.5",
              compact
                ? "grid-cols-2 sm:grid-cols-4"
                : "grid-cols-2 sm:grid-cols-4 md:grid-cols-5"
            )}
          >
            {series.collection_items.map((entry) => (
              <SeriesEntryCard
                key={entryKey(entry)}
                entry={entry}
                isCurrent={
                  entry.media_type === currentMediaType &&
                  entry.tmdb_id === currentTmdbId
                }
                selected={selectedKeys.has(entryKey(entry))}
                onToggleSelect={toggleSelect}
                onQuickRequest={(e) => singleMutation.mutate(e)}
                onSelectItem={onSelectItem}
                quickPending={
                  singleMutation.isPending && quickLoadingKey === entryKey(entry)
                }
              />
            ))}
          </div>
        </div>
      )}

      {/* Group 2: Cross-format Franchise TV / Reboot / Spin-off */}
      {hasFranchise && (
        <div className="flex flex-col gap-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-[11px] font-medium text-muted-foreground">
              {hasCollection
                ? `同 IP 延伸作品（剧集 / 重制 / 衍生 · ${series.franchise_items.length} 部）`
                : `同系列全部作品（${series.franchise_items.length} 部 · 按播出时间排序）`}
            </span>
            {franchiseMissingCount > 0 && (
              <button
                type="button"
                className="text-[11px] font-medium text-primary hover:underline"
                onClick={() => selectAllInGroup(series.franchise_items)}
              >
                {series.franchise_items
                  .filter(isRequestable)
                  .every((e) => selectedKeys.has(entryKey(e)))
                  ? "取消全选"
                  : `全选缺失 (${franchiseMissingCount})`}
              </button>
            )}
          </div>
          <div
            className={cn(
              "grid gap-2.5",
              compact
                ? "grid-cols-2 sm:grid-cols-4"
                : "grid-cols-2 sm:grid-cols-4 md:grid-cols-5"
            )}
          >
            {series.franchise_items.map((entry) => (
              <SeriesEntryCard
                key={entryKey(entry)}
                entry={entry}
                isCurrent={
                  entry.media_type === currentMediaType &&
                  entry.tmdb_id === currentTmdbId
                }
                selected={selectedKeys.has(entryKey(entry))}
                onToggleSelect={toggleSelect}
                onQuickRequest={(e) => singleMutation.mutate(e)}
                onSelectItem={onSelectItem}
                quickPending={
                  singleMutation.isPending && quickLoadingKey === entryKey(entry)
                }
              />
            ))}
          </div>
        </div>
      )}
    </div>
  )
}

/**
 * Inline panel embedded inside media detail dialogs (Library & Discover).
 * Automatically hides itself for standalone movies/shows with no series.
 */
export function SeriesCompletionSection({
  mediaType,
  tmdbId,
  onSelectItem,
}: {
  mediaType: string
  tmdbId: number
  onSelectItem?: (summary: TmdbSummary) => void
}) {
  const seriesQuery = useQuery({
    queryKey: ["tmdb-series", mediaType, tmdbId],
    queryFn: () => api.discoverMediaSeries(mediaType, tmdbId),
    enabled: tmdbId > 0 && (mediaType === "movie" || mediaType === "tv"),
    staleTime: 180_000,
    retry: 0,
  })

  if (seriesQuery.isLoading) {
    return (
      <div className="flex flex-col gap-2 rounded-2xl border border-border/70 bg-background/45 p-3.5">
        <Skeleton className="h-4 w-44" />
        <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
          {Array.from({ length: 4 }).map((_, i) => (
            <Skeleton key={i} className="aspect-[2/3] rounded-xl" />
          ))}
        </div>
      </div>
    )
  }

  const series = seriesQuery.data
  if (!series || series.total_count <= 1) {
    return null
  }

  return (
    <SeriesCompletionBody
      series={series}
      currentMediaType={mediaType}
      currentTmdbId={tmdbId}
      onSelectItem={onSelectItem}
      compact
    />
  )
}

/**
 * Standalone modal triggered from Library -> Collections ("补全系列").
 */
export function SeriesCompletionDialog({
  target,
  onClose,
}: {
  target: {
    name: string
    tmdbCollectionId?: number | null
    mediaType?: string
    tmdbId?: number
  } | null
  onClose: () => void
}) {
  const query = useQuery({
    queryKey: [
      "tmdb-collection",
      target?.tmdbCollectionId ?? null,
      target?.mediaType ?? null,
      target?.tmdbId ?? null,
    ],
    queryFn: () => {
      if (target?.tmdbCollectionId && target.tmdbCollectionId > 0) {
        return api.discoverCollection(target.tmdbCollectionId)
      }
      if (target?.mediaType && target.tmdbId && target.tmdbId > 0) {
        return api.discoverMediaSeries(target.mediaType, target.tmdbId)
      }
      throw new Error("缺少 TMDB 标识，无法查询系列作品")
    },
    enabled: target !== null,
    staleTime: 120_000,
    retry: 0,
  })

  return (
    <Dialog
      open={target !== null}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <DialogContent className="flex max-h-[88dvh] max-w-4xl flex-col overflow-hidden">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <Layers className="size-5 text-primary" />
            系列查漏补缺：{target?.name}
          </DialogTitle>
          <DialogDescription>
            自动比对 TMDB 官方系列与同 IP 延伸作品，一键批量发起缺失作品的自动搜种与入库。
          </DialogDescription>
        </DialogHeader>

        <ScrollArea className="min-h-0 flex-1 pr-2">
          {query.isLoading ? (
            <div className="flex flex-col gap-3 py-2">
              <Skeleton className="h-12 w-full rounded-2xl" />
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
                {Array.from({ length: 8 }).map((_, i) => (
                  <Skeleton key={i} className="aspect-[2/3] rounded-xl" />
                ))}
              </div>
            </div>
          ) : query.isError ? (
            <div className="rounded-2xl border border-destructive/35 bg-destructive/10 p-4 text-sm text-destructive">
              查询系列失败：{(query.error as Error).message}
            </div>
          ) : query.data && query.data.total_count > 0 ? (
            <SeriesCompletionBody series={query.data} />
          ) : (
            <div className="flex flex-col items-center justify-center gap-2 rounded-2xl border border-border/70 bg-muted/20 py-10 text-center">
              <Layers className="size-8 text-muted-foreground" />
              <p className="text-sm font-medium">未在 TMDB 找到该系列的更多作品</p>
            </div>
          )}
        </ScrollArea>

        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            关闭
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
