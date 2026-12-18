import { useEffect, useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Link, useSearchParams } from "react-router-dom"
import {
  Activity,
  AlertTriangle,
  Ban,
  CheckCircle2,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  FolderOpen,
  FolderSync,
  Layers,
  LayoutGrid,
  Library,
  List,
  Play,
  RefreshCw,
  RotateCcw,
  Search,
  ShieldCheck,
  Sparkles,
  Subtitles,
  Trash2,
  Upload,
  Wand2,
  X,
} from "lucide-react"

import { cn } from "@/lib/utils"

import {
  PageHeader,
  SegmentedFilterBar,
  UnderlineTabsBar,
} from "@/components/page-chrome"
import {
  MediaPosterImage,
  SeerrMediaDetailDialog,
} from "@/components/seerr-media-detail"

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { Checkbox } from "@/components/ui/checkbox"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@/components/ui/empty"
import { Input } from "@/components/ui/input"
import { ScrollArea } from "@/components/ui/scroll-area"
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { Tabs, TabsContent } from "@/components/ui/tabs"
import { SeriesCompletionDialog } from "@/components/series-completion"
import {
  api,
  canonicalSubtitleRejectionKey,
  formatBytes,
  jellyfinPlayUrl,
  type AutoGrabSubtitlesResponse,
  type BatchRenameMediaResponse,
  type CollectionPlanResponse,
  type DedupeSubtitlesResponse,
  type DiskFileEntry,
  type DuplicateVideoGroup,
  type IdentityAuditIssue,
  type IdentityAuditReport,
  type LlmReviewVerdict,
  type MediaItem,
  type RenameMediaResponse,
  type SeasonReplacePreviewResponse,
  type SplitPackPlanItem,
  type SplitPackPreviewResponse,
  type UnmatchedAiSuggestResult,
  type VerifySubtitleTimingResponse,
} from "@/lib/api"

type LibraryFilter =
  | "all"
  | "missing_sub"
  | "needs_rename"
  | "movie"
  | "anime_movie"
  | "tv"
  | "anime_tv"
  | "anime"

function subtitleBadge(status: string) {
  switch (status) {
    case "embedded":
      return <Badge variant="secondary">内封中字</Badge>
    case "external":
      return <Badge variant="secondary">外挂中字</Badge>
    case "llm":
      return <Badge variant="outline">LLM 双语</Badge>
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

function parseEpisodeFromRelPath(relPath: string): {
  season?: number
  episode?: number
  label: string
} {
  const normalized = relPath.replace(/\\/g, "/")
  const base = normalized.split("/").pop() ?? normalized
  const sxe = base.match(/S(\d{1,2})\s*E(\d{1,4})/i)
  if (sxe) {
    const season = Number(sxe[1])
    const episode = Number(sxe[2])
    return {
      season,
      episode,
      label: `S${String(season).padStart(2, "0")}E${String(episode).padStart(2, "0")}`,
    }
  }
  const oneX = base.match(/(?:^|[^0-9a-z])(\d{1,2})x(\d{1,4})(?:[^0-9a-z]|$)/i)
  if (oneX) {
    const season = Number(oneX[1])
    const episode = Number(oneX[2])
    return {
      season,
      episode,
      label: `S${String(season).padStart(2, "0")}E${String(episode).padStart(2, "0")}`,
    }
  }
  const seasonDir = normalized.match(/(?:Season|S)[\s._-]*(\d{1,2})\//i)
  const epOnly = base.match(/(?:^|[^0-9a-z])(?:EP?|第)[\s._-]*(\d{1,4})(?:[^0-9a-z]|$)/i)
  if (epOnly) {
    const season = seasonDir ? Number(seasonDir[1]) : 1
    const episode = Number(epOnly[1])
    return {
      season,
      episode,
      label: `S${String(season).padStart(2, "0")}E${String(episode).padStart(2, "0")}`,
    }
  }
  return { label: base }
}

function DuplicateVersionsPanel({
  groups,
  reclaimableBytes,
  busy,
  onCleanup,
}: {
  groups: DuplicateVideoGroup[]
  reclaimableBytes: number
  busy: boolean
  onCleanup: (payload: {
    paths: string[]
    migrateSubsTo: Record<string, string>
    removeSiblingSubs: boolean
  }) => void
}) {
  const defaultSelected = useMemo(() => {
    const out: Record<string, boolean> = {}
    for (const g of groups) {
      for (const c of g.candidates) {
        if (!c.recommended_keep) {
          out[c.relative_path] = true
        }
      }
    }
    return out
  }, [groups])

  const [selectedMap, setSelectedMap] = useState<Record<string, boolean>>(defaultSelected)
  const [migrateSubs, setMigrateSubs] = useState(true)
  const [removeSiblings, setRemoveSiblings] = useState(true)

  useEffect(() => {
    setSelectedMap(defaultSelected)
  }, [defaultSelected])

  const { selectedPaths, selectedBytes, migrateSubsTo, unsafeGroups } = useMemo(() => {
    const paths: string[] = []
    let bytes = 0
    const migrate: Record<string, string> = {}
    const unsafe: string[] = []

    for (const g of groups) {
      const surviving = g.candidates.filter((c) => !selectedMap[c.relative_path])
      const toDelete = g.candidates.filter((c) => selectedMap[c.relative_path])
      if (toDelete.length > 0 && surviving.length === 0) {
        unsafe.push(g.label)
      }
      const primaryKeeper = surviving[0]
      for (const d of toDelete) {
        paths.push(d.relative_path)
        bytes += d.size_bytes
        if (migrateSubs && primaryKeeper && d.has_chinese_sub && !primaryKeeper.has_chinese_sub) {
          migrate[d.relative_path] = primaryKeeper.relative_path
        }
      }
    }
    return {
      selectedPaths: paths,
      selectedBytes: bytes,
      migrateSubsTo: migrate,
      unsafeGroups: unsafe,
    }
  }, [groups, selectedMap, migrateSubs])

  const migrateCount = Object.keys(migrateSubsTo).length

  return (
    <Card className="border-warning/40 bg-warning/5">
      <CardHeader className="pb-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <AlertTriangle className="size-4 text-warning" />
            <CardTitle className="text-sm">
              检测到 {groups.length} 组重复视频版本
            </CardTitle>
            <Badge variant="outline" className="tabular-nums">
              建议清理可释放 {formatBytes(reclaimableBytes)}
            </Badge>
          </div>
          <Button
            size="sm"
            variant="destructive"
            disabled={busy || selectedPaths.length === 0 || unsafeGroups.length > 0}
            onClick={() =>
              onCleanup({
                paths: selectedPaths,
                migrateSubsTo,
                removeSiblingSubs: removeSiblings,
              })
            }
          >
            <Trash2 data-icon="inline-start" />
            {busy
              ? "清理中..."
              : `清理所选重复版 (${selectedPaths.length} 个 · ${formatBytes(selectedBytes)})`}
          </Button>
        </div>
        <CardDescription className="text-xs">
          系统已自动按分辨率、片源与码率标记「推荐保留」版本，勾选需要删除的重复副本（每组强制保留至少 1 个版本，绝不误删全部）。
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-4 text-xs">
          <label className="flex cursor-pointer items-center gap-2">
            <Checkbox
              checked={migrateSubs}
              onCheckedChange={(v) => setMigrateSubs(Boolean(v))}
            />
            <span>
              删除前自动将旧版中文字幕迁移给保留版本
              {migrateCount > 0 && (
                <span className="ml-1 font-medium text-success tabular-nums">
                  （本次将自动迁移 {migrateCount} 集字幕）
                </span>
              )}
            </span>
          </label>
          <label className="flex cursor-pointer items-center gap-2">
            <Checkbox
              checked={removeSiblings}
              onCheckedChange={(v) => setRemoveSiblings(Boolean(v))}
            />
            <span>同步清理已删副本的残留字幕/NFO</span>
          </label>
        </div>

        {unsafeGroups.length > 0 && (
          <p className="text-xs text-destructive">
            安全拦截：分集 {unsafeGroups.join("、")} 不能全部勾选删除，请每组至少取消勾选 1 个保留版本。
          </p>
        )}

        <ScrollArea className="max-h-60 rounded-xl border border-border/70 bg-background/60 p-2">
          <div className="flex flex-col gap-2">
            {groups.map((g) => (
              <div
                key={g.key}
                className="flex flex-col gap-1.5 rounded-lg border border-border/70 bg-card/70 p-2"
              >
                <div className="flex items-center justify-between gap-2 text-xs font-medium">
                  <span>{g.label}</span>
                  <span className="text-muted-foreground tabular-nums">
                    {g.candidates.length} 个版本 · 可释放 {formatBytes(g.reclaimable_bytes)}
                  </span>
                </div>
                <div className="flex flex-col gap-1">
                  {g.candidates.map((c) => {
                    const checked = Boolean(selectedMap[c.relative_path])
                    return (
                      <label
                        key={c.relative_path}
                        className="flex cursor-pointer flex-wrap items-center justify-between gap-2 rounded-md border border-border/60 bg-background/70 px-2.5 py-1.5 text-xs hover:bg-muted/40"
                      >
                        <div className="flex min-w-0 flex-1 items-center gap-2">
                          <Checkbox
                            checked={checked}
                            onCheckedChange={(v) =>
                              setSelectedMap((prev) => ({
                                ...prev,
                                [c.relative_path]: Boolean(v),
                              }))
                            }
                          />
                          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                            <span className="break-all font-mono">{c.relative_path}</span>
                            <div className="flex flex-wrap items-center gap-1.5">
                              {c.recommended_keep ? (
                                <Badge className="bg-success/15 text-success">
                                  推荐保留
                                </Badge>
                              ) : (
                                <Badge variant="secondary">建议删除</Badge>
                              )}
                              <Badge variant="outline">{c.resolution_hint}</Badge>
                              <Badge variant={c.has_chinese_sub ? "secondary" : "outline"}>
                                {c.has_chinese_sub ? "有中字" : "缺中字"}
                              </Badge>
                              <span className="text-muted-foreground">{c.reason}</span>
                            </div>
                          </div>
                        </div>
                        <span className="shrink-0 font-mono text-muted-foreground tabular-nums">
                          {formatBytes(c.size_bytes)}
                        </span>
                      </label>
                    )
                  })}
                </div>
              </div>
            ))}
          </div>
        </ScrollArea>
      </CardContent>
    </Card>
  )
}

function CategorizedFilesList({
  files,
  exists,
  verifyingPath,
  onVerifySubtitle,
  onPreviewSubtitle,
  onSearchEpisodeSub,
  onTranslateEpisode,
  translatingEpisode,
}: {
  files: DiskFileEntry[]
  exists: boolean
  verifyingPath?: string | null
  onVerifySubtitle?: (relativePath: string) => void
  onPreviewSubtitle?: (relativePath: string) => void
  onSearchEpisodeSub?: (relativePath: string) => void
  onTranslateEpisode?: (relativePath: string) => void
  translatingEpisode?: boolean
}) {
  const groups = useMemo(() => {
    const videos = files.filter((f) => f.kind === "video")
    const subtitles = files.filter((f) => f.kind === "subtitle")
    const others = files.filter((f) => f.kind !== "video" && f.kind !== "subtitle")
    return [
      {
        key: "video",
        label: "视频文件",
        badge: "视频",
        items: videos,
        defaultOpen: videos.length <= 10,
      },
      {
        key: "subtitle",
        label: "外挂字幕",
        badge: "字幕",
        items: subtitles,
        defaultOpen: subtitles.length <= 3,
      },
      {
        key: "other",
        label: "海报 / NFO / 其他文件",
        badge: "其他",
        items: others,
        defaultOpen: false,
      },
    ].filter((g) => g.items.length > 0)
  }, [files])

  const [openMap, setOpenMap] = useState<Record<string, boolean>>({})

  if (files.length === 0) {
    return (
      <p className="rounded-lg border p-3 text-xs text-muted-foreground">
        {exists
          ? "目录下暂无文件。"
          : "本机找不到该路径（请检查挂载或路径前缀映射）。"}
      </p>
    )
  }

  return (
    <div className="flex flex-col gap-2">
      {groups.map((group) => {
        const isOpen =
          group.key in openMap ? openMap[group.key] : group.defaultOpen
        const totalSize = group.items.reduce((acc, f) => acc + f.size_bytes, 0)
        return (
          <div key={group.key} className="rounded-lg border">
            <button
              type="button"
              className="flex w-full items-center justify-between gap-2 px-3 py-2 text-left text-xs font-medium hover:bg-muted/50"
              onClick={() =>
                setOpenMap((prev) => ({ ...prev, [group.key]: !isOpen }))
              }
            >
              <div className="flex items-center gap-2">
                {isOpen ? (
                  <ChevronDown className="size-4 text-muted-foreground" />
                ) : (
                  <ChevronRight className="size-4 text-muted-foreground" />
                )}
                <span>{group.label}</span>
                <Badge variant="secondary">{group.items.length} 个</Badge>
              </div>
              <span className="text-muted-foreground">
                {formatBytes(totalSize)}
              </span>
            </button>

            {isOpen && (
              <ScrollArea className="max-h-56 border-t p-2">
                <div className="flex flex-col gap-1.5">
                  {group.items.map((f) => (
                    <div
                      key={f.relative_path}
                      className="flex flex-wrap items-center justify-between gap-2 rounded-md border bg-background px-2.5 py-1.5 text-xs"
                    >
                      <div className="flex min-w-0 flex-1 items-center gap-1.5">
                        {f.is_primary && <Badge>当前指向</Badge>}
                        <span className="break-all font-mono">
                          {f.relative_path}
                        </span>
                      </div>
                      <div className="flex shrink-0 items-center gap-1.5">
                        {group.key === "video" && onSearchEpisodeSub && (
                          <Button
                            size="sm"
                            variant="outline"
                            onClick={() => onSearchEpisodeSub(f.relative_path)}
                          >
                            <Subtitles data-icon="inline-start" />
                            搜本集字幕
                          </Button>
                        )}
                        {group.key === "video" && onTranslateEpisode && (
                          <Button
                            size="sm"
                            variant="secondary"
                            disabled={translatingEpisode}
                            onClick={() => onTranslateEpisode(f.relative_path)}
                          >
                            <Sparkles data-icon="inline-start" />
                            LLM 翻译
                          </Button>
                        )}
                        {group.key === "subtitle" &&
                          onPreviewSubtitle &&
                          /\.(ass|ssa|srt|vtt)$/i.test(f.relative_path) && (
                            <Button
                              size="sm"
                              variant="secondary"
                              onClick={() => onPreviewSubtitle(f.relative_path)}
                            >
                              <Eye data-icon="inline-start" />
                              预览
                            </Button>
                          )}
                        {group.key === "subtitle" &&
                          onVerifySubtitle &&
                          /\.(ass|ssa|srt)$/i.test(f.relative_path) && (
                            <Button
                              size="sm"
                              variant="outline"
                              disabled={verifyingPath !== null && verifyingPath !== undefined}
                              onClick={() => onVerifySubtitle(f.relative_path)}
                            >
                              <Wand2 data-icon="inline-start" />
                              {verifyingPath === f.relative_path ? "验轴中..." : "验轴"}
                            </Button>
                          )}
                        <span className="text-muted-foreground">
                          {formatBytes(f.size_bytes)}
                        </span>
                      </div>
                    </div>
                  ))}
                </div>
              </ScrollArea>
            )}
          </div>
        )
      })}
    </div>
  )
}

export function LibraryPage() {
  const [searchParams] = useSearchParams()
  const [activeTab, setActiveTab] = useState("media")
  const [filter, setFilter] = useState<LibraryFilter>(() => {
    const f = searchParams.get("filter")
    if (
      f === "missing_sub" ||
      f === "needs_rename" ||
      f === "movie" ||
      f === "anime_movie" ||
      f === "tv" ||
      f === "anime_tv" ||
      f === "anime"
    ) {
      return f
    }
    return "all"
  })
  const [keyword, setKeyword] = useState(() => searchParams.get("q") ?? "")
  const [page, setPage] = useState(1)

  useEffect(() => {
    const f = searchParams.get("filter")
    const q = searchParams.get("q")
    if (
      f === "missing_sub" ||
      f === "needs_rename" ||
      f === "movie" ||
      f === "anime_movie" ||
      f === "tv" ||
      f === "anime_tv" ||
      f === "anime"
    ) {
      setFilter(f)
    } else if (!f) {
      setFilter("all")
    }
    setKeyword(q ?? "")
    setPage(1)
  }, [searchParams])
  const [pageSize, setPageSize] = useState(20)
  const [identityReport, setIdentityReport] = useState<IdentityAuditReport | null>(null)
  const [fixingIdentityId, setFixingIdentityId] = useState<number | null>(null)
  const [collectionsPlan, setCollectionsPlan] = useState<CollectionPlanResponse | null>(null)
  const [syncingCollectionKey, setSyncingCollectionKey] = useState<string | null>(null)
  const [seriesCompleteTarget, setSeriesCompleteTarget] = useState<{
    name: string
    tmdbCollectionId?: number | null
    mediaType?: string
    tmdbId?: number
  } | null>(null)
  const [splitPackPreview, setSplitPackPreview] = useState<SplitPackPreviewResponse | null>(null)
  const [selectedSplitSubdirs, setSelectedSplitSubdirs] = useState<string[]>([])
  const [foldSeries, setFoldSeries] = useState<boolean>(() => {
    try {
      return localStorage.getItem("jellint-library-fold-series") !== "false"
    } catch {
      return true
    }
  })
  const [activeCollection, setActiveCollection] = useState<string | null>(null)
  const [viewMode, setViewMode] = useState<"poster" | "table">(() => {
    try {
      return localStorage.getItem("jellint-library-view") === "table"
        ? "table"
        : "poster"
    } catch {
      return "poster"
    }
  })
  const [sortBy, setSortBy] = useState<
    "recent" | "year_desc" | "title" | "missing_first" | "rename_first"
  >("recent")
  const [detailMediaId, setDetailMediaId] = useState<number | null>(null)
  const [selectedIds, setSelectedIds] = useState<number[]>([])

  function handleViewModeChange(next: "poster" | "table") {
    setViewMode(next)
    try {
      localStorage.setItem("jellint-library-view", next)
    } catch {
      // ignore storage errors
    }
  }

  const [subInput, setSubInput] = useState("")
  const [subQuery, setSubQuery] = useState("")
  const [subKeywordInput, setSubKeywordInput] = useState("")
  const [subKeyword, setSubKeyword] = useState("")
  const [subProviders, setSubProviders] = useState<string[]>([])
  const [subLang, setSubLang] = useState<"zh" | "en" | "all">("zh")
  const [subTarget, setSubTarget] = useState<MediaItem | null>(null)
  const [subEpisodeTarget, setSubEpisodeTarget] = useState<{
    season?: number
    episode?: number
    relativePath: string
    label: string
  } | null>(null)
  const [stagedUploadFiles, setStagedUploadFiles] = useState<
    Array<{
      file: File
      language: string
      season: string
      episode: string
    }>
  >([])
  const [isDragActive, setIsDragActive] = useState(false)
  const [seasonReplacePreview, setSeasonReplacePreview] =
    useState<SeasonReplacePreviewResponse | null>(null)
  const [seasonReplaceArchive, setSeasonReplaceArchive] = useState<File | null>(null)
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null)
  const [renameTarget, setRenameTarget] = useState<MediaItem | null>(null)
  const [renamePreview, setRenamePreview] = useState<RenameMediaResponse | null>(null)
  const [batchPreview, setBatchPreview] = useState<BatchRenameMediaResponse | null>(null)
  const [autoGrabResult, setAutoGrabResult] = useState<AutoGrabSubtitlesResponse | null>(null)
  const [inspectMediaId, setInspectMediaId] = useState<number | null>(null)
  const [fileReview, setFileReview] = useState<LlmReviewVerdict | null>(null)
  const [timingCheck, setTimingCheck] = useState<VerifySubtitleTimingResponse | null>(null)
  const [verifyingSubPath, setVerifyingSubPath] = useState<string | null>(null)
  const [previewSubPath, setPreviewSubPath] = useState<string | null>(null)
  const [previewSearch, setPreviewSearch] = useState("")
  const [previewNotesOnly, setPreviewNotesOnly] = useState(false)
  const [previewView, setPreviewView] = useState<"compare" | "raw">("compare")
  const [previewPage, setPreviewPage] = useState(1)
  const [submittedTranslateIds, setSubmittedTranslateIds] = useState<number[]>([])
  const [deleteTargets, setDeleteTargets] = useState<MediaItem[] | null>(null)
  const [deleteFilesOnDisk, setDeleteFilesOnDisk] = useState(false)
  const [dedupePreview, setDedupePreview] = useState<DedupeSubtitlesResponse | null>(null)
  const queryClient = useQueryClient()

  const runningTasksQuery = useQuery({
    queryKey: ["tasks-running"],
    queryFn: api.getTasks,
    refetchInterval: 5_000,
  })

  const runningTranslateTitles = useMemo(() => {
    const set = new Set<string>()
    for (const job of runningTasksQuery.data?.jobs ?? []) {
      if (job.status === "running" && job.title.startsWith("LLM 双语翻译：")) {
        set.add(job.title.replace("LLM 双语翻译：", ""))
      }
    }
    return set
  }, [runningTasksQuery.data?.jobs])

  const inspectFilesQuery = useQuery({
    queryKey: ["media-files", inspectMediaId],
    queryFn: () => api.getMediaFiles(inspectMediaId!),
    enabled: inspectMediaId !== null,
  })

  const previewSubtitleQuery = useQuery({
    queryKey: ["subtitle-preview", inspectMediaId, previewSubPath],
    queryFn: () => api.previewSubtitle(inspectMediaId!, previewSubPath!),
    enabled: inspectMediaId !== null && previewSubPath !== null,
  })

  const filteredPreviewCues = useMemo(() => {
    const all = previewSubtitleQuery.data?.cues ?? []
    const kw = previewSearch.trim().toLowerCase()
    return all.filter((c) => {
      if (previewNotesOnly && !c.note) return false
      if (!kw) return true
      return (
        c.translated.toLowerCase().includes(kw) ||
        (c.original ?? "").toLowerCase().includes(kw) ||
        (c.note ?? "").toLowerCase().includes(kw) ||
        c.start.toLowerCase().includes(kw)
      )
    })
  }, [previewSubtitleQuery.data?.cues, previewSearch, previewNotesOnly])

  const previewPageSize = 50
  const previewTotalPages = Math.max(1, Math.ceil(filteredPreviewCues.length / previewPageSize))
  const safePreviewPage = Math.min(previewPage, previewTotalPages)
  const pagedPreviewCues = useMemo(() => {
    const start = (safePreviewPage - 1) * previewPageSize
    return filteredPreviewCues.slice(start, start + previewPageSize)
  }, [filteredPreviewCues, safePreviewPage])

  const reviewFilesMutation = useMutation({
    mutationFn: (id: number) => api.reviewMediaFiles(id),
    onSuccess: (res) => setFileReview(res),
    onError: (err) => setBanner({ ok: false, text: `LLM 目录体检失败：${err.message}` }),
  })

  const cleanupFilesMutation = useMutation({
    mutationFn: ({
      id,
      paths,
      options,
    }: {
      id: number
      paths: string[]
      options?: {
        allow_duplicate_videos?: boolean
        migrate_subs_to?: Record<string, string>
        remove_sibling_subs?: boolean
      }
    }) => api.cleanupMediaFiles(id, paths, options),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media-files", inspectMediaId] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setFileReview(null)
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `清理文件失败：${err.message}` }),
  })

  const setIgnoreSubMutation = useMutation({
    mutationFn: ({ id, ignored }: { id: number; ignored: boolean }) =>
      api.setSubtitleIgnore(id, ignored),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `设置失败：${err.message}` }),
  })

  const batchIgnoreSubMutation = useMutation({
    mutationFn: ({ ids, ignored }: { ids: number[]; ignored: boolean }) =>
      api.batchSetSubtitleIgnore(ids, ignored),
    onSuccess: (res) => {
      setSelectedIds([])
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `批量设置失败：${err.message}` }),
  })

  const dedupeMediaSubsMutation = useMutation({
    mutationFn: (id: number) => api.dedupeMediaSubtitles(id, false),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media-files", inspectMediaId] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `字幕去重失败：${err.message}` }),
  })

  const dedupeAllSubsMutation = useMutation({
    mutationFn: (dryRun: boolean) => api.dedupeAllSubtitles(dryRun),
    onSuccess: (res, dryRun) => {
      if (dryRun) {
        setDedupePreview(res)
      } else {
        setDedupePreview(null)
        queryClient.invalidateQueries({ queryKey: ["media"] })
        queryClient.invalidateQueries({ queryKey: ["media-files"] })
        queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
        queryClient.invalidateQueries({ queryKey: ["tasks"] })
        setBanner({ ok: true, text: res.message })
      }
    },
    onError: (err) => setBanner({ ok: false, text: `全库字幕去重失败：${err.message}` }),
  })

  const auditIdentityMutation = useMutation({
    mutationFn: () => api.auditLibraryIdentity(),
    onSuccess: (res) => setIdentityReport(res),
    onError: (err) => setBanner({ ok: false, text: `错片/错季体检失败：${err.message}` }),
  })

  const fixIdentityMutation = useMutation({
    mutationFn: (issue: IdentityAuditIssue) => {
      setFixingIdentityId(issue.media_id)
      return api.fixLibraryIdentity({
        media_id: issue.media_id,
        action: issue.suggested_action,
        target_tmdb_id: issue.suggested_tmdb_id,
        target_season: issue.suggested_season,
        write_nfo: true,
      })
    },
    onSuccess: (res) => {
      setIdentityReport((prev) =>
        prev
          ? { ...prev, issues: prev.issues.filter((i) => i.media_id !== res.media_id) }
          : prev
      )
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["media-files"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `修正媒体身份失败：${err.message}` }),
    onSettled: () => setFixingIdentityId(null),
  })

  const planCollectionsMutation = useMutation({
    mutationFn: () => api.planLibraryCollections(),
    onSuccess: (res) => {
      setCollectionsPlan(res)
      queryClient.invalidateQueries({ queryKey: ["media"] })
    },
    onError: (err) => setBanner({ ok: false, text: `分析系列合集失败：${err.message}` }),
  })

  const syncCollectionsMutation = useMutation({
    mutationFn: (keys?: string[]) => {
      setSyncingCollectionKey(keys && keys.length === 1 ? keys[0] : "__all__")
      return api.syncLibraryCollections(keys)
    },
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `同步 Jellyfin 合集失败：${err.message}` }),
    onSettled: () => setSyncingCollectionKey(null),
  })

  const previewSplitPackMutation = useMutation({
    mutationFn: (mediaId: number) => api.previewSplitFranchisePack(mediaId),
    onSuccess: (res) => {
      setIdentityReport(null)
      setSplitPackPreview(res)
      setSelectedSplitSubdirs(res.items.map((i) => i.source_subdir))
    },
    onError: (err) => setBanner({ ok: false, text: `生成合集包拆分预览失败：${err.message}` }),
  })

  const executeSplitPackMutation = useMutation({
    mutationFn: ({ mediaId, items }: { mediaId: number; items: SplitPackPlanItem[] }) =>
      api.executeSplitFranchisePack(mediaId, items),
    onSuccess: (res) => {
      setSplitPackPreview(null)
      setSelectedSplitSubdirs([])
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["media-files"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `执行合集包拆分失败：${err.message}` }),
  })

  const verifyTimingMutation = useMutation({
    mutationFn: ({
      id,
      relativePath,
      apply,
    }: {
      id: number
      relativePath: string
      apply: boolean
    }) => {
      setVerifyingSubPath(relativePath)
      return api.verifySubtitleTiming(id, relativePath, apply)
    },
    onSuccess: (res) => {
      setTimingCheck(res)
      if (res.applied) {
        setBanner({ ok: true, text: res.message })
      }
    },
    onError: (err) => setBanner({ ok: false, text: `时间轴校验失败：${err.message}` }),
    onSettled: () => setVerifyingSubPath(null),
  })

  const mediaQuery = useQuery({
    queryKey: ["media"],
    queryFn: api.listMedia,
  })
  const settingsQuery = useQuery({
    queryKey: ["settings"],
    queryFn: api.getSettings,
    staleTime: 60_000,
  })
  const unmatchedQuery = useQuery({
    queryKey: ["unmatched"],
    queryFn: api.listUnmatched,
  })
  const [unmatchedDrafts, setUnmatchedDrafts] = useState<
    Record<number, { mediaId: string; season: string; episode: string }>
  >({})
  const [unmatchedAiMeta, setUnmatchedAiMeta] = useState<
    Record<number, UnmatchedAiSuggestResult>
  >({})

  const aiSuggestUnmatchedMutation = useMutation({
    mutationFn: (id: number) => api.aiSuggestUnmatched(id),
    onSuccess: (res) => {
      setUnmatchedAiMeta((prev) => ({ ...prev, [res.item.id]: res }))
      setUnmatchedDrafts((prev) => ({
        ...prev,
        [res.item.id]: {
          mediaId:
            res.item.suggested_media_id !== null
              ? String(res.item.suggested_media_id)
              : prev[res.item.id]?.mediaId ?? "",
          season:
            res.item.suggested_season !== null
              ? String(res.item.suggested_season)
              : prev[res.item.id]?.season ?? "0",
          episode:
            res.item.suggested_episode !== null
              ? String(res.item.suggested_episode)
              : prev[res.item.id]?.episode ?? "",
        },
      }))
      queryClient.invalidateQueries({ queryKey: ["unmatched"] })
      setBanner({
        ok: true,
        text: res.item.reason || "已完成智能识别，请核对季/集号后点击确认入库",
      })
    },
    onError: (err) => {
      setBanner({
        ok: false,
        text: `LLM 智能识别失败：${err instanceof Error ? err.message : String(err)}`,
      })
    },
  })

  const aiSuggestAllUnmatchedMutation = useMutation({
    mutationFn: () => api.aiSuggestAllUnmatched(),
    onSuccess: (list) => {
      setUnmatchedAiMeta((prev) => {
        const next = { ...prev }
        for (const r of list) next[r.item.id] = r
        return next
      })
      setUnmatchedDrafts((prev) => {
        const next = { ...prev }
        for (const r of list) {
          next[r.item.id] = {
            mediaId:
              r.item.suggested_media_id !== null
                ? String(r.item.suggested_media_id)
                : prev[r.item.id]?.mediaId ?? "",
            season:
              r.item.suggested_season !== null
                ? String(r.item.suggested_season)
                : prev[r.item.id]?.season ?? "0",
            episode:
              r.item.suggested_episode !== null
                ? String(r.item.suggested_episode)
                : prev[r.item.id]?.episode ?? "",
          }
        }
        return next
      })
      queryClient.invalidateQueries({ queryKey: ["unmatched"] })
      const matchedN = list.filter((r) => r.action === "match").length
      const extraN = list.filter((r) => r.action === "extra").length
      setBanner({
        ok: true,
        text: `LLM 批量识别完成：${matchedN} 个已匹配季/集，${extraN} 个建议忽略特典；核对后点「确认硬链入库」即可。`,
      })
    },
    onError: (err) => {
      setBanner({
        ok: false,
        text: `LLM 批量识别失败：${err instanceof Error ? err.message : String(err)}`,
      })
    },
  })

  const resolveUnmatchedMutation = useMutation({
    mutationFn: (vars: {
      id: number
      action: "organize" | "ignore"
      media_id?: number
      season?: number
      episode?: number
    }) =>
      api.resolveUnmatched(vars.id, {
        action: vars.action,
        media_id: vars.media_id,
        season: vars.season,
        episode: vars.episode,
      }),
    onSuccess: (res, vars) => {
      setUnmatchedDrafts((prev) => {
        const next = { ...prev }
        delete next[vars.id]
        return next
      })
      setUnmatchedAiMeta((prev) => {
        const next = { ...prev }
        delete next[vars.id]
        return next
      })
      queryClient.invalidateQueries({ queryKey: ["unmatched"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => {
      setBanner({
        ok: false,
        text: `确认处理失败：${err instanceof Error ? err.message : String(err)}`,
      })
    },
  })
  const [hideRejectedSubs, setHideRejectedSubs] = useState(false)
  const [subSeasonModeExplicit, setSubSeasonModeExplicit] = useState(false)

  const subTargetEpisodesQuery = useQuery({
    queryKey: ["subtitle-episodes", subTarget?.id],
    queryFn: () => api.getMediaSubtitleEpisodes(subTarget!.id),
    enabled: subTarget !== null,
    staleTime: 20_000,
  })

  // Auto-target the first missing episode when opening a TV series that only lacks specific episodes
  useEffect(() => {
    if (!subTarget || subTarget.media_type !== "tv") return
    if (subSeasonModeExplicit || subEpisodeTarget !== null) return
    const epData = subTargetEpisodesQuery.data
    if (!epData || epData.media_id !== subTarget.id) return
    const missing = epData.missing_episodes
    if (
      missing.length >= 1 &&
      missing.length <= 6 &&
      (epData.covered_episodes > 0 || epData.total_episodes <= 6)
    ) {
      const first = missing[0]
      setSubEpisodeTarget({
        season: first.season,
        episode: first.episode,
        relativePath: first.relative_path,
        label: first.label,
      })
    }
  }, [
    subTarget,
    subSeasonModeExplicit,
    subEpisodeTarget,
    subTargetEpisodesQuery.data,
  ])

  // Sync recommended clean search title when TMDB multilingual resolution arrives or subLang flips
  useEffect(() => {
    if (!subTarget) return
    const epData = subTargetEpisodesQuery.data
    if (!epData || epData.media_id !== subTarget.id) return
    const rec =
      subLang === "en"
        ? epData.recommended_en_query
        : epData.recommended_zh_query
    if (!rec) return
    // Only auto-replace if user hasn't manually typed a different custom search string
    const rawCandidates = [
      subTarget.title,
      subTarget.original_title ?? "",
      epData.recommended_zh_query,
      epData.recommended_en_query,
    ].map((s) => s.replace(/\s*(?:\(\d{4}\)|（\d{4}）|\[tmdbid-\d+\])\s*$/i, "").trim())
    if (
      rawCandidates.some(
        (c) =>
          c.toLowerCase() === subInput.trim().toLowerCase() ||
          subInput.trim() === subTarget.title ||
          subInput.trim() === (subTarget.original_title ?? "")
      ) &&
      subQuery !== rec
    ) {
      setSubInput(rec)
      setSubQuery(rec)
    }
  }, [subLang, subTarget, subTargetEpisodesQuery.data])

  const subtitlesQuery = useQuery({
    queryKey: [
      "subtitle-search",
      subQuery,
      subTarget?.id,
      subTarget?.tmdb_id,
      subTarget?.media_type,
      subLang,
      subEpisodeTarget?.season,
      subEpisodeTarget?.episode,
      subEpisodeTarget?.relativePath,
      subProviders.join(","),
      subKeyword,
    ],
    queryFn: () =>
      api.searchSubtitles(
        subQuery,
        subTarget?.tmdb_id,
        subLang,
        subEpisodeTarget?.season,
        subEpisodeTarget?.episode,
        subTarget?.media_type,
        subTarget?.id,
        subEpisodeTarget?.relativePath,
        subProviders.length > 0 ? subProviders : undefined,
        subKeyword || undefined
      ),
    enabled: subQuery.trim().length > 0,
  })

  const downloadSubMutation = useMutation({
    mutationFn: (payload: {
      media_id: number
      provider: string
      candidate_id: string
      download_url: string
      filename: string
      language: string
      episode?: number
      relative_path?: string
      auto_translate?: boolean
    }) => api.downloadSubtitle(payload),
    onSuccess: (res, vars) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["media-files"] })
      queryClient.invalidateQueries({ queryKey: ["subtitle-episodes"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      if (vars.auto_translate) {
        queryClient.invalidateQueries({ queryKey: ["tasks"] })
        queryClient.invalidateQueries({ queryKey: ["tasks-running"] })
      }
      // If we just downloaded a targeted missing episode, automatically advance to the next missing episode!
      const missingList = subTargetEpisodesQuery.data?.missing_episodes ?? []
      if (vars.relative_path && missingList.length > 1) {
        const remaining = missingList.filter(
          (e) => e.relative_path !== vars.relative_path
        )
        if (remaining.length > 0) {
          const next = remaining[0]
          setSubEpisodeTarget({
            season: next.season,
            episode: next.episode,
            relativePath: next.relative_path,
            label: next.label,
          })
          setBanner({
            ok: true,
            text: `${res.message}（已自动切换到下一集缺字分集 ${next.label}，剩余 ${remaining.length} 集）`,
          })
          return
        }
      }
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => {
      // Refresh candidate list immediately so timing-rejected subtitles show their blacklist badge
      queryClient.invalidateQueries({ queryKey: ["subtitle-search"] })
      setBanner({ ok: false, text: `下载字幕失败：${err.message}` })
    },
  })

  const rejectSubMutation = useMutation({
    mutationFn: (payload: {
      media_id: number
      provider: string
      candidate_id: string
      download_url: string
      filename: string
      relative_path?: string
      episode?: number
    }) => api.rejectSubtitle(payload),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["subtitle-search"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `拉黑字幕失败：${err.message}` }),
  })

  const clearSubRejectionsMutation = useMutation({
    mutationFn: (vars: {
      mediaId: number
      relativePath?: string
      episode?: number
      candidateKey?: string
    }) =>
      api.clearSubtitleRejections(
        vars.mediaId,
        vars.relativePath,
        vars.episode,
        vars.candidateKey
      ),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["subtitle-search"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `重置黑名单失败：${err.message}` }),
  })

  const uploadSubtitlesMutation = useMutation({
    mutationFn: (vars: {
      mediaId: number
      items: Array<{
        file: File
        language: string
        season: string
        episode: string
      }>
    }) =>
      api.uploadSubtitles(
        vars.mediaId,
        vars.items.map((it) => it.file),
        vars.items.map((it) => ({
          filename: it.file.name,
          language: it.language || undefined,
          season: it.season.trim() ? Number(it.season) : null,
          episode: it.episode.trim() ? Number(it.episode) : null,
        }))
      ),
    onSuccess: (res, vars) => {
      setStagedUploadFiles([])
      queryClient.invalidateQueries({ queryKey: ["media-files", vars.mediaId] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setBanner({ ok: res.saved_count > 0, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `上传字幕失败：${err.message}` }),
  })

  const previewSeasonReplaceMutation = useMutation({
    mutationFn: (vars: { mediaId: number; archive: File }) =>
      api.previewSeasonReplace(vars.mediaId, vars.archive),
    onSuccess: (res, vars) => {
      setSeasonReplaceArchive(vars.archive)
      setSeasonReplacePreview(res)
    },
    onError: (err) => setBanner({ ok: false, text: `整季包预览失败：${err.message}` }),
  })

  const applySeasonReplaceMutation = useMutation({
    mutationFn: (vars: { mediaId: number; archive: File }) =>
      api.applySeasonReplace(vars.mediaId, vars.archive),
    onSuccess: (res, vars) => {
      setSeasonReplacePreview(null)
      setSeasonReplaceArchive(null)
      setStagedUploadFiles([])
      queryClient.invalidateQueries({ queryKey: ["media-files", vars.mediaId] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setBanner({ ok: !res.rolled_back && res.replaced_count > 0, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `整季安全替换失败：${err.message}` }),
  })

  const translateSubMutation = useMutation({
    mutationFn: ({
      mediaId,
      relativePath,
    }: {
      mediaId: number
      relativePath?: string
    }) => api.translateSubtitle(mediaId, relativePath),
    onSuccess: (res, vars) => {
      if (!vars.relativePath) {
        setSubmittedTranslateIds((prev) =>
          prev.includes(vars.mediaId) ? prev : [...prev, vars.mediaId]
        )
      }
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      queryClient.invalidateQueries({ queryKey: ["tasks-running"] })
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `LLM 翻译失败：${err.message}` }),
  })

  const llmConfigured = Boolean(
    settingsQuery.data?.subtitles.llm_base_url?.trim() &&
      settingsQuery.data?.subtitles.llm_model?.trim()
  )

  const autoGrabSubMutation = useMutation({
    mutationFn: (opts?: { ids?: number[]; relative_paths?: string[] }) =>
      api.autoGrabSubtitles(
        opts?.ids && opts.ids.length > 0
          ? {
              ids: opts.ids,
              relative_paths: opts.relative_paths,
              background: true,
            }
          : { limit: 15, background: true }
      ),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      queryClient.invalidateQueries({ queryKey: ["tasks-running"] })
      if (res.started_in_background) {
        const llmTip = llmConfigured
          ? "，未命中中文字幕的影片/分集将自动转入英字 → LLM 双语翻译兜底队列"
          : "（在设置中配置 LLM 后，缺源将自动开启翻译兜底）"
        setBanner({
          ok: true,
          text: `已启动后台自动补全字幕任务（#${res.job_id ?? "-"}，阈值 ≥${res.min_score} 分）${llmTip}，请前往「任务中心」查看进度。`,
        })
      } else {
        setAutoGrabResult(res)
        setBanner({
          ok: res.failed === 0,
          text: `自动补全字幕完成（阈值 ≥${res.min_score} 分）：成功下载 ${res.downloaded} 部，未达标/跳过 ${res.skipped} 部，失败 ${res.failed} 部${
            res.queued_llm_count ? `，已入队 LLM 兜底翻译 ${res.queued_llm_count} 部` : ""
          }。`,
        })
      }
    },
    onError: (err) => setBanner({ ok: false, text: `自动补全字幕失败：${err.message}` }),
  })

  const syncMutation = useMutation({
    mutationFn: api.syncJellyfin,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["discover"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setBanner({
        ok: true,
        text: `已从 Jellyfin 同步 ${res.total_synced} 部作品（电影 ${res.movies} / 剧集 ${res.series}），其中缺中字 ${res.missing_subtitles} 部、建议规范命名 ${res.needs_rename} 部。`,
      })
    },
    onError: (err) => setBanner({ ok: false, text: `Jellyfin 同步失败：${err.message}` }),
  })

  const deleteMediaMutation = useMutation({
    mutationFn: async ({
      targets,
      deleteFiles,
    }: {
      targets: MediaItem[]
      deleteFiles: boolean
    }) => {
      if (targets.length === 1) {
        return api.deleteMedia(targets[0].id, deleteFiles)
      }
      return api.batchDeleteMedia(
        targets.map((t) => t.id),
        deleteFiles
      )
    },
    onSuccess: (res, vars) => {
      const removedIds = new Set(vars.targets.map((t) => t.id))
      setSelectedIds((prev) => prev.filter((id) => !removedIds.has(id)))
      if (inspectMediaId !== null && removedIds.has(inspectMediaId)) {
        setInspectMediaId(null)
      }
      setDeleteTargets(null)
      setDeleteFilesOnDisk(false)
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      queryClient.invalidateQueries({ queryKey: ["requests"] })
      queryClient.invalidateQueries({ queryKey: ["discover"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) =>
      setBanner({ ok: false, text: `删除媒体失败：${err.message}` }),
  })

  const previewRenameMutation = useMutation({
    mutationFn: (item: MediaItem) => api.renameMedia(item.id, true),
    onSuccess: (res, item) => {
      setRenameTarget(item)
      setRenamePreview(res)
    },
    onError: (err) => setBanner({ ok: false, text: `生成重命名预览失败：${err.message}` }),
  })

  const applyRenameMutation = useMutation({
    mutationFn: (item: MediaItem) => api.renameMedia(item.id, false),
    onSuccess: (res, item) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setSelectedIds((prev) => prev.filter((id) => id !== item.id))
      setRenameTarget(null)
      setRenamePreview(null)
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `重命名失败：${err.message}` }),
  })

  const batchPreviewMutation = useMutation({
    mutationFn: (ids: number[]) => api.batchRenameMedia(ids, true),
    onSuccess: (res) => setBatchPreview(res),
    onError: (err) => setBanner({ ok: false, text: `批量预览失败：${err.message}` }),
  })

  const batchApplyMutation = useMutation({
    mutationFn: (ids: number[]) => api.batchRenameMedia(ids, false),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      // Keep the dialog open and switch it into the execution result report!
      setBatchPreview(res)
      setSelectedIds([])
      setBanner({
        ok: res.failed === 0,
        text: `批量重命名完成：成功 ${res.succeeded} 条，失败/跳过 ${res.failed} 条，已通知 Jellyfin 后台扫描。`,
      })
    },
    onError: (err) => setBanner({ ok: false, text: `批量重命名失败：${err.message}` }),
  })

  const allMedia = mediaQuery.data ?? []
  const detailMedia = useMemo(
    () => (detailMediaId !== null ? allMedia.find((m) => m.id === detailMediaId) ?? null : null),
    [allMedia, detailMediaId]
  )

  useEffect(() => {
    if (allMedia.length === 0) return
    const inspectParam = searchParams.get("inspect")
    const subMediaParam = searchParams.get("sub_media")
    const detailParam = searchParams.get("detail")
    if (inspectParam && Number(inspectParam) > 0) {
      setInspectMediaId(Number(inspectParam))
      setActiveTab("media")
    } else if (subMediaParam && Number(subMediaParam) > 0) {
      const target = allMedia.find((m) => m.id === Number(subMediaParam))
      if (target) {
        setSubTarget(target)
        setSubSeasonModeExplicit(false)
        setSubEpisodeTarget(null)
        const term = target.title
          .replace(/\s*(?:\(\d{4}\)|（\d{4}）|\[tmdbid-\d+\])\s*$/i, "")
          .trim()
        setSubInput(term)
        setSubQuery(term)
        setActiveTab("subtitles")
      }
    } else if (detailParam && Number(detailParam) > 0) {
      setDetailMediaId(Number(detailParam))
      setActiveTab("media")
    }
  }, [searchParams, allMedia])

  const missingSubCount = allMedia.filter((m) => m.subtitle_status === "missing").length
  const needsRenameCount = allMedia.filter(
    (m) => m.library_path && !m.naming_compliant
  ).length

  const filteredMedia = useMemo(() => {
    const q = keyword.trim().toLowerCase()
    const list = allMedia.filter((m) => {
      if (activeCollection && m.collection_name !== activeCollection) return false
      if (filter === "missing_sub" && m.subtitle_status !== "missing") return false
      if (filter === "needs_rename" && (!m.library_path || m.naming_compliant)) return false
      if (filter === "movie" && (m.media_type !== "movie" || m.is_anime)) return false
      if (filter === "anime_movie" && (m.media_type !== "movie" || !m.is_anime)) return false
      if (filter === "tv" && (m.media_type !== "tv" || m.is_anime)) return false
      if (filter === "anime_tv" && (m.media_type !== "tv" || !m.is_anime)) return false
      if (filter === "anime" && !m.is_anime) return false
      if (q) {
        const hay = `${m.title} ${m.original_title ?? ""} ${m.collection_name ?? ""} ${m.library_path ?? ""}`.toLowerCase()
        if (!hay.includes(q)) return false
      }
      return true
    })
    return [...list].sort((a, b) => {
      if (activeCollection) {
        return (a.year ?? 9999) - (b.year ?? 9999) || a.media_type.localeCompare(b.media_type)
      }
      if (sortBy === "year_desc") return (b.year ?? 0) - (a.year ?? 0) || b.id - a.id
      if (sortBy === "title") return a.title.localeCompare(b.title, "zh-CN")
      if (sortBy === "missing_first") {
        const am = a.subtitle_status === "missing" ? 0 : 1
        const bm = b.subtitle_status === "missing" ? 0 : 1
        return am - bm || b.id - a.id
      }
      if (sortBy === "rename_first") {
        const ar = a.library_path && !a.naming_compliant ? 0 : 1
        const br = b.library_path && !b.naming_compliant ? 0 : 1
        return ar - br || b.id - a.id
      }
      return b.id - a.id
    })
  }, [allMedia, filter, keyword, sortBy, activeCollection])

  type PosterGridEntry =
    | { kind: "single"; item: MediaItem }
    | { kind: "collection"; name: string; items: MediaItem[]; lead: MediaItem }

  const posterEntries = useMemo<PosterGridEntry[]>(() => {
    if (viewMode !== "poster" || !foldSeries || activeCollection !== null) {
      return filteredMedia.map((item) => ({ kind: "single", item }))
    }
    const byCol = new Map<string, MediaItem[]>()
    for (const m of filteredMedia) {
      const cname = m.collection_name?.trim()
      if (!cname) continue
      const arr = byCol.get(cname) ?? []
      arr.push(m)
      byCol.set(cname, arr)
    }
    const emittedCols = new Set<string>()
    const entries: PosterGridEntry[] = []
    for (const m of filteredMedia) {
      const cname = m.collection_name?.trim()
      const group = cname ? byCol.get(cname) : undefined
      if (cname && group && group.length >= 2) {
        if (emittedCols.has(cname)) continue
        emittedCols.add(cname)
        const sortedGroup = [...group].sort(
          (a, b) => (a.year ?? 9999) - (b.year ?? 9999) || a.id - b.id
        )
        entries.push({
          kind: "collection",
          name: cname,
          items: sortedGroup,
          lead: sortedGroup[0],
        })
      } else {
        entries.push({ kind: "single", item: m })
      }
    }
    return entries
  }, [filteredMedia, viewMode, foldSeries, activeCollection])

  const foldedCollectionCount = useMemo(
    () => posterEntries.filter((e) => e.kind === "collection").length,
    [posterEntries]
  )

  const totalDisplayCount = viewMode === "poster" ? posterEntries.length : filteredMedia.length
  const totalPages = Math.max(1, Math.ceil(totalDisplayCount / pageSize))
  const safePage = Math.min(page, totalPages)
  const pageItems = useMemo(() => {
    const start = (safePage - 1) * pageSize
    return filteredMedia.slice(start, start + pageSize)
  }, [filteredMedia, safePage, pageSize])
  const pagePosterEntries = useMemo(() => {
    const start = (safePage - 1) * pageSize
    return posterEntries.slice(start, start + pageSize)
  }, [posterEntries, safePage, pageSize])

  const selectedSet = useMemo(() => new Set(selectedIds), [selectedIds])
  const allPageSelected =
    pageItems.length > 0 && pageItems.every((item) => selectedSet.has(item.id))

  const renameableFilteredIds = useMemo(
    () =>
      filteredMedia
        .filter((m) => Boolean(m.library_path) && !m.naming_compliant)
        .map((m) => m.id),
    [filteredMedia]
  )

  function toggleOne(id: number, checked: boolean) {
    setSelectedIds((prev) =>
      checked ? (prev.includes(id) ? prev : [...prev, id]) : prev.filter((x) => x !== id)
    )
  }

  function toggleCurrentPage(checked: boolean) {
    const pageIdList = pageItems.map((m) => m.id)
    setSelectedIds((prev) => {
      if (checked) {
        const next = new Set(prev)
        for (const id of pageIdList) next.add(id)
        return Array.from(next)
      }
      const remove = new Set(pageIdList)
      return prev.filter((id) => !remove.has(id))
    })
  }

  function handleFilterChange(next: LibraryFilter) {
    setFilter(next)
    setPage(1)
  }

  function handleSubSearch(e: React.FormEvent) {
    e.preventDefault()
    setSubQuery(subInput)
    setSubKeyword(subKeywordInput.trim())
  }

  function guessUploadMeta(file: File): {
    file: File
    language: string
    season: string
    episode: string
  } {
    const lower = file.name.toLowerCase()
    const tokens = lower.split(/[^a-z0-9-]+/).filter(Boolean)
    const has = (list: string[]) => list.some((t) => tokens.includes(t))
    let language = "zh-Hans"
    if (has(["zh-hant", "cht", "tc", "big5"]) || lower.includes("繁")) {
      language = "zh-Hant"
    } else if (has(["zh-hans", "chs", "sc", "gb", "bilingual"]) || lower.includes("简") || lower.includes("双语")) {
      language = "zh-Hans"
    } else if (has(["ja", "jpn", "jp"]) || lower.includes("日")) {
      language = "ja"
    } else if (has(["ko", "kor", "kr"]) || lower.includes("韩")) {
      language = "ko"
    } else if (has(["en", "eng", "english"])) {
      language = "en"
    }

    const sxe = file.name.match(/[sS](\d{1,2})[eE](\d{1,3})/)
    const bracket = file.name.match(/[\[\(【\s_-](\d{1,3})(?:v\d)?[\]\)】\s._-]/)
    const season = sxe ? String(Number(sxe[1])) : ""
    const episode = sxe
      ? String(Number(sxe[2]))
      : bracket && Number(bracket[1]) > 0 && Number(bracket[1]) <= 300
        ? String(Number(bracket[1]))
        : ""
    return { file, language, season, episode }
  }

  function appendUploadFiles(fileList: FileList | File[]) {
    const incoming = Array.from(fileList).filter((f) =>
      /\.(ass|ssa|srt|vtt|zip|rar|7z)$/i.test(f.name)
    )
    if (incoming.length === 0) return
    setStagedUploadFiles((prev) => {
      const existingNames = new Set(prev.map((x) => x.file.name))
      const added = incoming
        .filter((f) => !existingNames.has(f.name))
        .map(guessUploadMeta)
      return [...prev, ...added]
    })
  }

  function cleanDefaultSearchTerm(item: MediaItem) {
    const raw =
      subLang === "en" && item.original_title && /[A-Za-z]{3,}/.test(item.original_title)
        ? item.original_title
        : item.title
    return raw
      .replace(/\s*(?:\(\d{4}\)|（\d{4}）|\[tmdbid-\d+\])\s*$/i, "")
      .trim()
  }

  function jumpToSubtitleSearch(item: MediaItem) {
    setSubTarget(item)
    setSubSeasonModeExplicit(false)
    setSubEpisodeTarget(null)
    const searchTerm = cleanDefaultSearchTerm(item)
    setSubInput(searchTerm)
    setSubQuery(searchTerm)
    setActiveTab("subtitles")
  }

  function jumpToEpisodeSubtitleSearch(item: MediaItem, relativePath: string) {
    const parsed = parseEpisodeFromRelPath(relativePath)
    setSubTarget(item)
    setSubSeasonModeExplicit(false)
    setSubEpisodeTarget({
      season: parsed.season,
      episode: parsed.episode,
      relativePath,
      label: parsed.label,
    })
    const searchTerm = cleanDefaultSearchTerm(item)
    setSubInput(searchTerm)
    setSubQuery(searchTerm)
    setInspectMediaId(null)
    setActiveTab("subtitles")
  }

  return (
    <Tabs value={activeTab} onValueChange={setActiveTab} className="flex flex-col gap-4">
      <PageHeader
        icon={Library}
        iconTone="bg-chart-6/15 text-chart-6 ring-chart-6/30"
        title="媒体库整理与字幕"
        description="Jellyfin 媒体体检、批量硬链命名、离线字幕验轴与 LLM 双语翻译"
        actions={
          <>
            <Button
              size="sm"
              variant="outline"
              className="rounded-xl bg-card/80"
              disabled={auditIdentityMutation.isPending}
              onClick={() => auditIdentityMutation.mutate()}
            >
              <ShieldCheck data-icon="inline-start" />
              {auditIdentityMutation.isPending ? "扫描错片/错季..." : "错片/错季体检"}
            </Button>
            <Button
              size="sm"
              variant="outline"
              className="rounded-xl bg-card/80"
              disabled={planCollectionsMutation.isPending}
              onClick={() => planCollectionsMutation.mutate()}
            >
              <Library data-icon="inline-start" />
              {planCollectionsMutation.isPending ? "整理系列中..." : "系列合集"}
            </Button>
            <Button
              size="sm"
              variant="outline"
              className="rounded-xl bg-card/80"
              disabled={dedupeAllSubsMutation.isPending}
              onClick={() => dedupeAllSubsMutation.mutate(true)}
            >
              <Layers data-icon="inline-start" />
              {dedupeAllSubsMutation.isPending ? "扫描重复字幕..." : "清理重复字幕"}
            </Button>
            <Button
              size="sm"
              variant="secondary"
              className="rounded-xl"
              disabled={autoGrabSubMutation.isPending}
              title={
                llmConfigured
                  ? "优先搜索并验轴下载中文字幕；未命中时自动触发英字 → LLM 双语翻译兜底"
                  : "优先搜索并验轴下载中文字幕（在设置中配置 LLM 后缺源自动兜底翻译）"
              }
              onClick={() => autoGrabSubMutation.mutate({})}
            >
              {llmConfigured ? (
                <Sparkles data-icon="inline-start" />
              ) : (
                <Subtitles data-icon="inline-start" />
              )}
              {autoGrabSubMutation.isPending ? "正在补全..." : "自动补全缺失字幕"}
            </Button>
            <Button
              size="sm"
              className="rounded-xl"
              disabled={syncMutation.isPending}
              onClick={() => syncMutation.mutate()}
            >
              <RefreshCw data-icon="inline-start" />
              {syncMutation.isPending ? "同步中..." : "同步 Jellyfin"}
            </Button>
          </>
        }
      />

      <UnderlineTabsBar
        value={activeTab}
        onValueChange={setActiveTab}
        items={[
          { value: "media", label: "已有媒体库", count: allMedia.length },
          {
            value: "unmatched",
            label: "待确认",
            count: unmatchedQuery.data?.length ?? 0,
          },
          { value: "subtitles", label: "字幕搜索" },
        ]}
      />

      {banner && (
        <Alert variant={banner.ok ? "default" : "destructive"} className="rounded-2xl">
          <CheckCircle2 className="size-4" />
          <AlertTitle>{banner.ok ? "同步 / 整理状态" : "操作提示"}</AlertTitle>
          <AlertDescription>{banner.text}</AlertDescription>
        </Alert>
      )}

        <TabsContent value="media" className="mt-0 flex flex-col gap-3.5">
          <SegmentedFilterBar
            value={filter}
            onValueChange={(v) => handleFilterChange(v as LibraryFilter)}
            items={[
              { value: "all", label: "全部", count: allMedia.length },
              {
                value: "missing_sub",
                label: "缺中字",
                count: missingSubCount,
                tone: "warning",
              },
              {
                value: "needs_rename",
                label: "待整理",
                count: needsRenameCount,
                tone: "warning",
              },
              { value: "movie", label: "电影" },
              { value: "anime_movie", label: "动画电影" },
              { value: "tv", label: "剧集" },
              { value: "anime_tv", label: "日漫番剧" },
            ]}
            rightSlot={
              <Input
                placeholder="筛选片名、原名或路径..."
                value={keyword}
                className="h-8 w-full rounded-xl bg-card/75 text-xs sm:w-64"
                onChange={(e) => {
                  setKeyword(e.target.value)
                  setPage(1)
                }}
              />
            }
          />

          <Card className="bg-card/70">
            <CardContent className="flex flex-wrap items-center justify-between gap-3 py-1">
              <div className="flex flex-wrap items-center gap-2 text-sm">
                <Layers className="size-4 text-muted-foreground" />
                <span>
                  已选 <strong>{selectedIds.length}</strong> 项
                </span>
                {renameableFilteredIds.length > 0 && (
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => setSelectedIds(renameableFilteredIds)}
                  >
                    全选当前筛选待整理 ({renameableFilteredIds.length})
                  </Button>
                )}
                {selectedIds.length > 0 && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => setSelectedIds([])}
                  >
                    <X data-icon="inline-start" />
                    清空
                  </Button>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={selectedIds.length === 0 || autoGrabSubMutation.isPending}
                  title={
                    llmConfigured
                      ? "先搜中文字幕，未命中自动转入 LLM 双语翻译兜底"
                      : "批量搜索并验轴下载中文字幕"
                  }
                  onClick={() => autoGrabSubMutation.mutate({ ids: selectedIds })}
                >
                  {llmConfigured ? (
                    <Sparkles data-icon="inline-start" />
                  ) : (
                    <Subtitles data-icon="inline-start" />
                  )}
                  {autoGrabSubMutation.isPending
                    ? "补全中..."
                    : `批量补全字幕 (${selectedIds.length})`}
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={selectedIds.length === 0 || batchIgnoreSubMutation.isPending}
                  onClick={() =>
                    batchIgnoreSubMutation.mutate({ ids: selectedIds, ignored: true })
                  }
                >
                  <EyeOff data-icon="inline-start" />
                  标记无需字幕 ({selectedIds.length})
                </Button>
                <Button
                  size="sm"
                  disabled={selectedIds.length === 0 || batchPreviewMutation.isPending}
                  onClick={() => batchPreviewMutation.mutate(selectedIds)}
                >
                  <Wand2 data-icon="inline-start" />
                  {batchPreviewMutation.isPending
                    ? "正在生成批量预览..."
                    : `批量预览并整理 (${selectedIds.length})`}
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={selectedIds.length === 0 || deleteMediaMutation.isPending}
                  onClick={() => {
                    const targets = allMedia.filter((m) => selectedSet.has(m.id))
                    if (targets.length > 0) {
                      setDeleteFilesOnDisk(false)
                      setDeleteTargets(targets)
                    }
                  }}
                >
                  <Trash2 data-icon="inline-start" />
                  批量删除 ({selectedIds.length})
                </Button>
              </div>
            </CardContent>
          </Card>

          <Card>
            <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
              <div className="flex flex-col gap-1">
                <CardTitle>Jellyfin 媒体体检清单</CardTitle>
                <CardDescription>
                  共匹配 {filteredMedia.length} 部，当前显示第 {safePage} / {totalPages} 页
                </CardDescription>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <div className="inline-flex items-center rounded-xl border border-border/75 bg-background/60 p-0.5">
                  <Button
                    size="sm"
                    variant={viewMode === "poster" ? "secondary" : "ghost"}
                    className="h-7 rounded-lg px-2.5 text-xs"
                    onClick={() => handleViewModeChange("poster")}
                  >
                    <LayoutGrid data-icon="inline-start" />
                    海报墙
                  </Button>
                  <Button
                    size="sm"
                    variant={viewMode === "table" ? "secondary" : "ghost"}
                    className="h-7 rounded-lg px-2.5 text-xs"
                    onClick={() => handleViewModeChange("table")}
                  >
                    <List data-icon="inline-start" />
                    清单
                  </Button>
                </div>

                {viewMode === "poster" && (
                  <Button
                    size="sm"
                    variant={foldSeries ? "secondary" : "outline"}
                    className="rounded-xl"
                    title="将同系列电影与剧集折叠为合集卡片，保持海报墙清爽"
                    onClick={() => {
                      const next = !foldSeries
                      setFoldSeries(next)
                      setPage(1)
                      try {
                        localStorage.setItem("jellint-library-fold-series", String(next))
                      } catch {
                        // ignore storage errors
                      }
                    }}
                  >
                    <Layers data-icon="inline-start" />
                    {foldSeries
                      ? `按系列折叠${foldedCollectionCount > 0 ? ` (${foldedCollectionCount})` : ""}`
                      : "平铺展开"}
                  </Button>
                )}

                <Select
                  value={sortBy}
                  onValueChange={(v) => {
                    if (v) {
                      setSortBy(
                        v as
                          | "recent"
                          | "year_desc"
                          | "title"
                          | "missing_first"
                          | "rename_first"
                      )
                      setPage(1)
                    }
                  }}
                >
                  <SelectTrigger size="sm" className="w-28 rounded-xl">
                    <SelectValue>
                      {sortBy === "year_desc"
                        ? "年份倒序"
                        : sortBy === "title"
                          ? "片名 A-Z"
                          : sortBy === "missing_first"
                            ? "缺中字优先"
                            : sortBy === "rename_first"
                              ? "待整理优先"
                              : "最新入库"}
                    </SelectValue>
                  </SelectTrigger>
                  <SelectContent>
                    <SelectGroup>
                      <SelectItem value="recent">最新入库</SelectItem>
                      <SelectItem value="year_desc">年份倒序</SelectItem>
                      <SelectItem value="title">片名 A-Z</SelectItem>
                      <SelectItem value="missing_first">缺中字优先</SelectItem>
                      <SelectItem value="rename_first">待整理优先</SelectItem>
                    </SelectGroup>
                  </SelectContent>
                </Select>

                <span className="text-xs text-muted-foreground">每页</span>
                <Select
                  value={String(pageSize)}
                  onValueChange={(v) => {
                    if (v) {
                      setPageSize(Number(v))
                      setPage(1)
                    }
                  }}
                >
                  <SelectTrigger size="sm" className="w-20 rounded-xl">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectGroup>
                      <SelectItem value="20">20</SelectItem>
                      <SelectItem value="50">50</SelectItem>
                      <SelectItem value="100">100</SelectItem>
                    </SelectGroup>
                  </SelectContent>
                </Select>
              </div>
            </CardHeader>

            <CardContent className="flex flex-col gap-4">
              {activeCollection && (
                <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-primary/30 bg-primary/10 px-3.5 py-2 text-xs">
                  <div className="flex items-center gap-2">
                    <Layers className="size-4 text-primary" />
                    <span className="font-semibold text-foreground">
                      正在浏览系列：{activeCollection}
                    </span>
                    <Badge variant="secondary" className="tabular-nums">
                      共 {filteredMedia.length} 部（按年份排序）
                    </Badge>
                  </div>
                  <div className="flex items-center gap-1.5">
                    {filteredMedia.length > 0 && (
                      <Button
                        size="sm"
                        className="rounded-lg"
                        onClick={() => {
                          const first = filteredMedia[0]
                          const colId =
                            filteredMedia.find((m) => m.collection_id && m.collection_id > 0)
                              ?.collection_id ?? null
                          setSeriesCompleteTarget({
                            name: activeCollection,
                            tmdbCollectionId: colId,
                            mediaType: first.media_type,
                            tmdbId: first.tmdb_id,
                          })
                        }}
                      >
                        <Sparkles data-icon="inline-start" />
                        补全缺失系列
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="outline"
                      className="rounded-lg"
                      onClick={() => {
                        setActiveCollection(null)
                        setPage(1)
                      }}
                    >
                      <ChevronLeft data-icon="inline-start" />
                      返回全部媒体
                    </Button>
                  </div>
                </div>
              )}
              {pageItems.length > 0 ? (
                <>
                  {viewMode === "poster" ? (
                    /* Seerr-style Poster Wall View (with optional Franchise Series Folding) */
                    <div className="flex flex-col gap-3">
                      <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
                        <label className="flex cursor-pointer items-center gap-2">
                          <Checkbox
                            checked={allPageSelected}
                            onCheckedChange={(checked) =>
                              toggleCurrentPage(Boolean(checked))
                            }
                            aria-label="全选当前页"
                          />
                          <span>全选本页 ({pageItems.length} 部)</span>
                        </label>
                        <span>
                          {foldSeries && !activeCollection && foldedCollectionCount > 0
                            ? `已折叠 ${foldedCollectionCount} 个系列合集 · 点击合集卡片展开查看`
                            : "点击海报查看 Seerr 风格完整详情、演职员与快捷操作"}
                        </span>
                      </div>

                      <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
                        {pagePosterEntries.map((entry) => {
                          if (entry.kind === "collection") {
                            const years = entry.items
                              .map((x) => x.year)
                              .filter((y): y is number => typeof y === "number")
                            const yMin = years.length > 0 ? Math.min(...years) : null
                            const yMax = years.length > 0 ? Math.max(...years) : null
                            const yearSpan =
                              yMin && yMax
                                ? yMin === yMax
                                  ? `${yMin}`
                                  : `${yMin}–${yMax}`
                                : null
                            const moviesN = entry.items.filter((x) => x.media_type === "movie").length
                            const tvN = entry.items.filter((x) => x.media_type === "tv").length
                            return (
                              <Card
                                key={`col-${entry.name}`}
                                className="group relative cursor-pointer gap-0 overflow-hidden p-0 ring-1 ring-primary/40 transition-colors duration-200 hover:ring-primary"
                                onClick={() => {
                                  setActiveCollection(entry.name)
                                  setPage(1)
                                }}
                              >
                                <div className="relative aspect-[2/3] w-full overflow-hidden bg-muted">
                                  <MediaPosterImage
                                    media={entry.lead}
                                    className="size-full object-cover transition-[filter] duration-200 group-hover:brightness-105"
                                  />
                                  <div className="pointer-events-none absolute inset-x-0 bottom-0 h-28 bg-gradient-to-t from-background via-background/55 to-transparent" />
                                  <div className="absolute top-2 left-2 flex items-center gap-1.5">
                                    <Badge className="gap-1 bg-primary text-primary-foreground shadow-sm">
                                      <Layers className="size-3" />
                                      <span className="tabular-nums">
                                        系列 · {entry.items.length} 部
                                      </span>
                                    </Badge>
                                  </div>
                                  {yearSpan && (
                                    <div className="absolute right-2 bottom-2 rounded-full border border-border/60 bg-background/85 px-2 py-0.5 text-[11px] font-medium tabular-nums">
                                      {yearSpan}
                                    </div>
                                  )}
                                </div>
                                <div className="flex flex-col gap-1.5 p-2.5">
                                  <span
                                    title={entry.name}
                                    className="truncate text-sm font-semibold"
                                  >
                                    {entry.name}
                                  </span>
                                  <span className="truncate text-[11px] text-muted-foreground tabular-nums">
                                    {[
                                      moviesN > 0 ? `${moviesN} 部电影` : null,
                                      tvN > 0 ? `${tvN} 部剧集` : null,
                                    ]
                                      .filter(Boolean)
                                      .join(" · ") || `${entry.items.length} 部作品`}
                                  </span>
                                  <div className="flex items-center justify-between pt-0.5 text-[11px] text-primary">
                                    <span>点击展开系列作品</span>
                                    <ChevronRight className="size-3.5" />
                                  </div>
                                </div>
                              </Card>
                            )
                          }
                          const m = entry.item
                          const isSelected = selectedSet.has(m.id)
                          const playUrl = jellyfinPlayUrl(
                            settingsQuery.data?.jellyfin.url,
                            m.jellyfin_item_id
                          )
                          return (
                            <Card
                              key={m.id}
                              className={`group gap-0 overflow-hidden p-0 transition-colors duration-200 hover:ring-primary/60 ${
                                isSelected ? "ring-2 ring-primary" : ""
                              }`}
                            >
                              <div
                                className="relative aspect-[2/3] w-full cursor-pointer overflow-hidden bg-muted"
                                onClick={() => setDetailMediaId(m.id)}
                              >
                                <MediaPosterImage
                                  media={m}
                                  className="size-full object-cover transition-[filter] duration-200 group-hover:brightness-105"
                                />
                                <div className="pointer-events-none absolute inset-x-0 bottom-0 h-20 bg-gradient-to-t from-background/90 via-background/35 to-transparent" />

                                <div
                                  className="absolute top-2 left-2 flex items-center gap-1.5"
                                  onClick={(e) => e.stopPropagation()}
                                >
                                  <div className="flex size-6 items-center justify-center rounded-md bg-background/85">
                                    <Checkbox
                                      checked={isSelected}
                                      onCheckedChange={(checked) =>
                                        toggleOne(m.id, Boolean(checked))
                                      }
                                      aria-label={`选择 ${m.title}`}
                                    />
                                  </div>
                                  <Badge
                                    variant="secondary"
                                    className="bg-background/80"
                                  >
                                    {m.media_type === "movie" ? "电影" : "剧集"}
                                  </Badge>
                                  {m.is_anime && (
                                    <Badge variant="default" className="text-[10px]">
                                      日漫
                                    </Badge>
                                  )}
                                </div>

                                <div className="absolute top-2 right-2 flex flex-col items-end gap-1">
                                  {subtitleBadge(m.subtitle_status)}
                                  {m.library_path && !m.naming_compliant && (
                                    <Badge className="bg-warning/20 text-[10px] text-warning">
                                      待整理
                                    </Badge>
                                  )}
                                </div>

                                {m.year && (
                                  <div className="absolute right-2 bottom-2 rounded-full border border-border/60 bg-background/80 px-2 py-0.5 text-[11px] font-medium tabular-nums">
                                    {m.year}
                                  </div>
                                )}
                              </div>

                              <div className="flex flex-col gap-2 p-2.5">
                                <button
                                  type="button"
                                  className="flex flex-col gap-0.5 text-left"
                                  onClick={() => setDetailMediaId(m.id)}
                                >
                                  <span className="truncate text-sm font-medium hover:text-primary">
                                    {m.title}
                                  </span>
                                  <span className="truncate text-[11px] text-muted-foreground">
                                    {m.subtitle_summary ?? "已在库"}
                                  </span>
                                </button>

                                <div className="flex items-center gap-1">
                                  {playUrl && (
                                    <Button
                                      size="icon-sm"
                                      variant="secondary"
                                      className="size-7 rounded-lg"
                                      title="在 Jellyfin 中播放"
                                      render={
                                        <a
                                          href={playUrl}
                                          target="_blank"
                                          rel="noreferrer"
                                        />
                                      }
                                    >
                                      <Play />
                                    </Button>
                                  )}
                                  {m.library_path && (
                                    <Button
                                      size="sm"
                                      variant="outline"
                                      className="h-7 flex-1 rounded-lg px-2 text-xs"
                                      onClick={() => setInspectMediaId(m.id)}
                                    >
                                      <FolderOpen data-icon="inline-start" />
                                      文件
                                    </Button>
                                  )}
                                  <Button
                                    size="sm"
                                    variant="outline"
                                    className="h-7 flex-1 rounded-lg px-2 text-xs"
                                    onClick={() => jumpToSubtitleSearch(m)}
                                  >
                                    <Subtitles data-icon="inline-start" />
                                    字幕
                                  </Button>
                                </div>
                              </div>
                            </Card>
                          )
                        })}
                      </div>
                    </div>
                  ) : (
                    <>
                  {/* Mobile Card List (< md): zero horizontal scrolling */}
                  <div className="flex flex-col gap-3 md:hidden">
                    <div className="flex items-center gap-2 border-b pb-2 text-xs text-muted-foreground">
                      <Checkbox
                        checked={allPageSelected}
                        onCheckedChange={(checked) =>
                          toggleCurrentPage(Boolean(checked))
                        }
                        aria-label="全选当前页"
                      />
                      <span>全选本页 ({pageItems.length} 项)</span>
                    </div>
                    {pageItems.map((m) => (
                      <div
                        key={m.id}
                        className="flex flex-col gap-2.5 rounded-lg border p-3"
                      >
                        <div className="flex items-start gap-2.5">
                          <Checkbox
                            className="mt-0.5"
                            checked={selectedSet.has(m.id)}
                            onCheckedChange={(checked) =>
                              toggleOne(m.id, Boolean(checked))
                            }
                            aria-label={`选择 ${m.title}`}
                          />
                          <div className="flex min-w-0 flex-1 flex-col gap-1">
                            <span className="text-sm font-medium leading-snug">
                              {m.title} {m.year ? `(${m.year})` : ""}
                            </span>
                            <div className="flex flex-wrap items-center gap-1">
                              <Badge variant="secondary">
                                {m.media_type === "movie" ? "电影" : "剧集"}
                              </Badge>
                              {m.is_anime && <Badge>日漫</Badge>}
                              {subtitleBadge(m.subtitle_status)}
                              {m.naming_compliant ? (
                                <Badge variant="secondary">已规范</Badge>
                              ) : m.library_path ? (
                                <Badge variant="outline">待整理</Badge>
                              ) : null}
                            </div>
                            {m.subtitle_summary && (
                              <span className="text-xs text-muted-foreground">
                                {m.subtitle_summary}
                              </span>
                            )}
                          </div>
                        </div>

                        <div className="flex flex-wrap gap-2 pl-6">
                          {m.library_path && (
                            <Button
                              size="sm"
                              variant="outline"
                              onClick={() => setInspectMediaId(m.id)}
                            >
                              <FolderOpen data-icon="inline-start" />
                              查看文件
                            </Button>
                          )}
                          <Button
                            size="sm"
                            variant="outline"
                            onClick={() => jumpToSubtitleSearch(m)}
                          >
                            <Subtitles data-icon="inline-start" />
                            搜字幕
                          </Button>
                          {m.library_path && !m.naming_compliant && (
                            <Button
                              size="sm"
                              variant="secondary"
                              disabled={previewRenameMutation.isPending}
                              onClick={() => previewRenameMutation.mutate(m)}
                            >
                              <Wand2 data-icon="inline-start" />
                              {m.media_type === "tv" ? "整理剧集" : "预览整理"}
                            </Button>
                          )}
                          <Button
                            size="sm"
                            variant="ghost"
                            aria-label={`删除 ${m.title}`}
                            onClick={() => {
                              setDeleteFilesOnDisk(false)
                              setDeleteTargets([m])
                            }}
                          >
                            <Trash2 data-icon="inline-start" />
                            删除
                          </Button>
                        </div>
                      </div>
                    ))}
                  </div>

                  {/* Desktop Table (>= md) */}
                  <div className="hidden md:block">
                    <Table>
                      <TableHeader>
                        <TableRow>
                          <TableHead className="w-10">
                            <Checkbox
                              checked={allPageSelected}
                              onCheckedChange={(checked) =>
                                toggleCurrentPage(Boolean(checked))
                              }
                              aria-label="全选当前页"
                            />
                          </TableHead>
                          <TableHead>片名与当前路径</TableHead>
                          <TableHead>分类</TableHead>
                          <TableHead>字幕体检</TableHead>
                          <TableHead>命名规范</TableHead>
                          <TableHead className="text-right">操作</TableHead>
                        </TableRow>
                      </TableHeader>
                      <TableBody>
                        {pageItems.map((m) => (
                          <TableRow key={m.id}>
                            <TableCell>
                              <Checkbox
                                checked={selectedSet.has(m.id)}
                                onCheckedChange={(checked) =>
                                  toggleOne(m.id, Boolean(checked))
                                }
                                aria-label={`选择 ${m.title}`}
                              />
                            </TableCell>
                            <TableCell className="max-w-sm">
                              <div className="flex items-center gap-2.5">
                                <button
                                  type="button"
                                  className="aspect-[2/3] w-9 shrink-0 overflow-hidden rounded-md border border-border/70 bg-muted"
                                  onClick={() => setDetailMediaId(m.id)}
                                  title="查看完整 Seerr 详情"
                                >
                                  <MediaPosterImage media={m} />
                                </button>
                                <button
                                  type="button"
                                  className="flex min-w-0 flex-1 flex-col gap-0.5 text-left hover:underline"
                                  onClick={() => setDetailMediaId(m.id)}
                                >
                                  <span className="truncate font-medium">
                                    {m.title} {m.year ? `(${m.year})` : ""}
                                  </span>
                                  {m.library_path && (
                                    <span
                                      title={m.library_path}
                                      className="truncate font-mono text-xs text-muted-foreground"
                                    >
                                      {m.library_path}
                                    </span>
                                  )}
                                </button>
                              </div>
                            </TableCell>
                            <TableCell>
                              <div className="flex gap-1">
                                <Badge variant="secondary">
                                  {m.media_type === "movie" ? "电影" : "剧集"}
                                </Badge>
                                {m.is_anime && <Badge>日漫</Badge>}
                              </div>
                            </TableCell>
                            <TableCell>
                              <div className="flex flex-col gap-1">
                                <div>{subtitleBadge(m.subtitle_status)}</div>
                                {m.subtitle_summary && (
                                  <span className="text-xs text-muted-foreground">
                                    {m.subtitle_summary}
                                  </span>
                                )}
                              </div>
                            </TableCell>
                            <TableCell>
                              {m.naming_compliant ? (
                                <Badge variant="secondary">已规范</Badge>
                              ) : m.library_path ? (
                                <Badge variant="outline">建议补充 tmdbid</Badge>
                              ) : (
                                <Badge variant="outline">未入库</Badge>
                              )}
                            </TableCell>
                            <TableCell className="text-right">
                              <div className="flex justify-end gap-1.5">
                                {m.library_path && (
                                  <Button
                                    size="sm"
                                    variant="ghost"
                                    onClick={() => setInspectMediaId(m.id)}
                                  >
                                    <FolderOpen data-icon="inline-start" />
                                    文件
                                  </Button>
                                )}
                                <Button
                                  size="sm"
                                  variant="outline"
                                  onClick={() => jumpToSubtitleSearch(m)}
                                >
                                  <Subtitles data-icon="inline-start" />
                                  搜字幕
                                </Button>
                                {m.library_path && !m.naming_compliant && (
                                  <Button
                                    size="sm"
                                    variant="secondary"
                                    disabled={previewRenameMutation.isPending}
                                    onClick={() => previewRenameMutation.mutate(m)}
                                  >
                                    <Wand2 data-icon="inline-start" />
                                    {m.media_type === "tv" ? "整理剧集文件" : "预览整理"}
                                  </Button>
                                )}
                                <Button
                                  size="icon-sm"
                                  variant="ghost"
                                  aria-label={`删除 ${m.title}`}
                                  title="删除该媒体记录（可选清理磁盘空目录）"
                                  onClick={() => {
                                    setDeleteFilesOnDisk(false)
                                    setDeleteTargets([m])
                                  }}
                                >
                                  <Trash2 />
                                </Button>
                              </div>
                            </TableCell>
                          </TableRow>
                        ))}
                      </TableBody>
                    </Table>
                  </div>
                    </>
                  )}

                  <div className="flex flex-wrap items-center justify-between gap-2 border-t pt-3">
                    <span className="text-xs text-muted-foreground">
                      第 {(safePage - 1) * pageSize + 1} -{" "}
                      {Math.min(safePage * pageSize, filteredMedia.length)} 条，共{" "}
                      {filteredMedia.length} 条
                    </span>
                    <div className="flex items-center gap-2">
                      <Button
                        size="sm"
                        variant="outline"
                        disabled={safePage <= 1}
                        onClick={() => setPage((p) => Math.max(1, p - 1))}
                      >
                        <ChevronLeft data-icon="inline-start" />
                        上一页
                      </Button>
                      <span className="text-xs text-muted-foreground">
                        {safePage} / {totalPages}
                      </span>
                      <Button
                        size="sm"
                        variant="outline"
                        disabled={safePage >= totalPages}
                        onClick={() => setPage((p) => Math.min(totalPages, p + 1))}
                      >
                        下一页
                        <ChevronRight data-icon="inline-end" />
                      </Button>
                    </div>
                  </div>
                </>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>当前筛选下暂无媒体</EmptyTitle>
                    <EmptyDescription>
                      调整筛选条件，或点击右上角「从 Jellyfin 同步已有库」导入数据。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="unmatched" className="pt-2">
          <Card>
            <CardHeader className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
              <div className="flex flex-col gap-1">
                <CardTitle>待人工确认队列</CardTitle>
                <CardDescription>
                  未能自动确定集数的特别篇 / OVA / 异名文件会暂留此处；可点「LLM 一键识别全部」结合 TMDB Specials 自动匹配季/集，核对后零空间硬链入库（不改动源做种文件）。
                </CardDescription>
              </div>
              {unmatchedQuery.data && unmatchedQuery.data.length > 0 && (
                <Button
                  size="sm"
                  variant="default"
                  className="shrink-0 rounded-xl"
                  disabled={
                    aiSuggestAllUnmatchedMutation.isPending ||
                    aiSuggestUnmatchedMutation.isPending
                  }
                  onClick={() => aiSuggestAllUnmatchedMutation.mutate()}
                >
                  <Sparkles data-icon="inline-start" />
                  {aiSuggestAllUnmatchedMutation.isPending
                    ? "LLM 正在识别..."
                    : `LLM 一键识别全部 (${unmatchedQuery.data.length})`}
                </Button>
              )}
            </CardHeader>
            <CardContent>
              {unmatchedQuery.data && unmatchedQuery.data.length > 0 ? (
                <div className="flex flex-col gap-3">
                  {unmatchedQuery.data.map((file) => {
                    const fileName =
                      file.source_path.split(/[/\\]/).pop() ?? file.source_path
                    const draft = unmatchedDrafts[file.id] ?? {
                      mediaId:
                        file.suggested_media_id !== null
                          ? String(file.suggested_media_id)
                          : "",
                      season:
                        file.suggested_season !== null
                          ? String(file.suggested_season)
                          : "0",
                      episode:
                        file.suggested_episode !== null
                          ? String(file.suggested_episode)
                          : "",
                    }
                    const aiMeta = unmatchedAiMeta[file.id]
                    const selectedMedia = allMedia.find(
                      (m) => String(m.id) === draft.mediaId
                    )
                    const isTv = (selectedMedia?.media_type ?? "tv") === "tv"
                    const parsedMediaId = Number(draft.mediaId)
                    const parsedSeason =
                      draft.season.trim() === "" ? 0 : Number(draft.season)
                    const parsedEpisode =
                      draft.episode.trim() === "" ? NaN : Number(draft.episode)
                    const canOrganize =
                      Number.isFinite(parsedMediaId) &&
                      parsedMediaId > 0 &&
                      (!isTv ||
                        (Number.isFinite(parsedSeason) &&
                          parsedSeason >= 0 &&
                          Number.isFinite(parsedEpisode) &&
                          parsedEpisode > 0))
                    const isRowBusy =
                      (aiSuggestUnmatchedMutation.isPending &&
                        aiSuggestUnmatchedMutation.variables === file.id) ||
                      (resolveUnmatchedMutation.isPending &&
                        resolveUnmatchedMutation.variables?.id === file.id) ||
                      aiSuggestAllUnmatchedMutation.isPending
                    const humanReason =
                      file.reason === "could not parse episode number from filename"
                        ? "未能从文件名解析出正片集号（常见于 .5 特别篇 / OVA，可点「LLM 识别」结合 TMDB Specials 自动匹配）"
                        : file.reason

                    return (
                      <div
                        key={file.id}
                        className="flex flex-col gap-3 rounded-xl border border-border/70 bg-background/45 p-3.5"
                      >
                        <div className="flex flex-wrap items-start justify-between gap-2">
                          <div className="flex min-w-0 flex-1 flex-col gap-1">
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="break-all text-sm font-medium text-foreground">
                                {fileName}
                              </span>
                              <Badge
                                variant="secondary"
                                className="tabular-nums text-[11px]"
                              >
                                {formatBytes(file.file_size)}
                              </Badge>
                              {aiMeta?.action === "match" && (
                                <Badge className="bg-success/15 text-success tabular-nums text-[11px]">
                                  {aiMeta.used_llm ? "AI 识别" : "TMDB 匹配"} ·{" "}
                                  {Math.round(aiMeta.confidence * 100)}%
                                </Badge>
                              )}
                              {aiMeta?.action === "extra" && (
                                <Badge className="bg-warning/15 text-warning text-[11px]">
                                  AI 识别为特典 / 建议忽略
                                </Badge>
                              )}
                            </div>
                            <span className="text-xs text-muted-foreground">
                              {humanReason}
                            </span>
                            <span
                              title={file.source_path}
                              className="truncate font-mono text-[11px] text-muted-foreground/80"
                            >
                              {file.source_path}
                            </span>
                            {aiMeta?.destination_preview && (
                              <span
                                title={aiMeta.destination_preview}
                                className="truncate font-mono text-[11px] text-primary"
                              >
                                预计硬链目标：{aiMeta.destination_preview}
                              </span>
                            )}
                          </div>
                        </div>

                        <div className="flex flex-wrap items-center gap-2 border-t border-border/60 pt-2.5">
                          <select
                            aria-label="选择归属作品"
                            value={draft.mediaId}
                            disabled={isRowBusy}
                            onChange={(e) =>
                              setUnmatchedDrafts((prev) => ({
                                ...prev,
                                [file.id]: { ...draft, mediaId: e.target.value },
                              }))
                            }
                            className="h-8 min-w-44 max-w-64 rounded-lg border border-input bg-background px-2.5 text-xs text-foreground outline-none focus:border-ring"
                          >
                            <option value="">选择归属媒体...</option>
                            {allMedia.map((m) => (
                              <option key={m.id} value={String(m.id)}>
                                {m.title}
                                {m.year ? ` (${m.year})` : ""} ·{" "}
                                {m.media_type === "tv" ? "剧集" : "电影"}
                              </option>
                            ))}
                          </select>

                          {isTv && (
                            <>
                              <label className="flex items-center gap-1 text-xs text-muted-foreground">
                                <span>季</span>
                                <Input
                                  type="number"
                                  min={0}
                                  max={99}
                                  value={draft.season}
                                  disabled={isRowBusy}
                                  onChange={(e) =>
                                    setUnmatchedDrafts((prev) => ({
                                      ...prev,
                                      [file.id]: {
                                        ...draft,
                                        season: e.target.value,
                                      },
                                    }))
                                  }
                                  title="0 代表 Specials / 特别篇（Season00）"
                                  className="h-8 w-16 text-center text-xs tabular-nums"
                                />
                              </label>
                              <label className="flex items-center gap-1 text-xs text-muted-foreground">
                                <span>集</span>
                                <Input
                                  type="number"
                                  min={1}
                                  max={9999}
                                  placeholder="集号"
                                  value={draft.episode}
                                  disabled={isRowBusy}
                                  onChange={(e) =>
                                    setUnmatchedDrafts((prev) => ({
                                      ...prev,
                                      [file.id]: {
                                        ...draft,
                                        episode: e.target.value,
                                      },
                                    }))
                                  }
                                  className="h-8 w-20 text-center text-xs tabular-nums"
                                />
                              </label>
                            </>
                          )}

                          <div className="ml-auto flex flex-wrap items-center gap-1.5">
                            <Button
                              size="sm"
                              variant="outline"
                              className="h-8 rounded-lg text-xs"
                              disabled={isRowBusy}
                              onClick={() =>
                                aiSuggestUnmatchedMutation.mutate(file.id)
                              }
                            >
                              <Sparkles data-icon="inline-start" />
                              LLM 识别
                            </Button>
                            <Button
                              size="sm"
                              variant="default"
                              className="h-8 rounded-lg text-xs"
                              disabled={isRowBusy || !canOrganize}
                              onClick={() =>
                                resolveUnmatchedMutation.mutate({
                                  id: file.id,
                                  action: "organize",
                                  media_id: parsedMediaId,
                                  season: isTv ? parsedSeason : undefined,
                                  episode: isTv ? parsedEpisode : undefined,
                                })
                              }
                            >
                              <CheckCircle2 data-icon="inline-start" />
                              确认硬链入库
                            </Button>
                            <Button
                              size="sm"
                              variant="ghost"
                              className="h-8 rounded-lg text-xs text-muted-foreground"
                              disabled={isRowBusy}
                              title="移出待确认队列，不删除原始做种文件"
                              onClick={() =>
                                resolveUnmatchedMutation.mutate({
                                  id: file.id,
                                  action: "ignore",
                                })
                              }
                            >
                              <X data-icon="inline-start" />
                              忽略
                            </Button>
                          </div>
                        </div>
                      </div>
                    )
                  })}
                </div>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>没有待确认的文件</EmptyTitle>
                    <EmptyDescription>
                      所有已完成下载的文件均已自动匹配或处理完毕。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="subtitles" className="flex flex-col gap-4 pt-2">
          {subTarget && (
            <Card className="bg-muted/30">
              <CardContent className="flex flex-col gap-3 py-3">
                <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-col gap-0.5">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-sm font-medium">
                      当前目标影片：{subTarget.title}{" "}
                      {subTarget.year ? `(${subTarget.year})` : ""}
                    </span>
                    {subEpisodeTarget ? (
                      <Badge variant="secondary" className="gap-1">
                        定向分集：{subEpisodeTarget.label}
                        <button
                          type="button"
                          className="ml-0.5 rounded-sm opacity-70 hover:opacity-100"
                          title="清除单集限定，切回整季搜刮/拆包模式"
                          onClick={() => {
                            setSubSeasonModeExplicit(true)
                            setSubEpisodeTarget(null)
                          }}
                        >
                          <X className="size-3" />
                        </button>
                      </Badge>
                    ) : subTarget.media_type === "tv" ? (
                      <Badge variant="outline">
                        整季模式（下载压缩包将自动按集拆解匹配）
                      </Badge>
                    ) : null}
                  </div>
                  {subTarget.library_path && (
                    <span className="font-mono text-xs text-muted-foreground">
                      保存目录：
                      {subEpisodeTarget
                        ? `${subTarget.library_path}/${subEpisodeTarget.relativePath}`
                        : subTarget.library_path}
                    </span>
                  )}
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  {(() => {
                    const isRunning =
                      !subEpisodeTarget &&
                      (runningTranslateTitles.has(subTarget.title) ||
                        submittedTranslateIds.includes(subTarget.id))
                    return (
                      <>
                        <Button
                          size="sm"
                          variant={isRunning ? "outline" : "secondary"}
                          disabled={translateSubMutation.isPending || isRunning}
                          onClick={() =>
                            translateSubMutation.mutate({
                              mediaId: subTarget.id,
                              relativePath: subEpisodeTarget?.relativePath,
                            })
                          }
                        >
                          <Sparkles data-icon="inline-start" />
                          {translateSubMutation.isPending
                            ? "正在提交翻译任务..."
                            : isRunning
                              ? "后台翻译进行中..."
                              : subEpisodeTarget
                                ? `LLM 翻译本集（${subEpisodeTarget.label}）`
                                : subTarget.media_type === "tv"
                                  ? "LLM 整季逐集翻译（缺中字分集）"
                                  : "LLM 翻译双语字幕（内封 / 自动搜英文）"}
                        </Button>
                        {isRunning && (
                          <Button
                            size="sm"
                            variant="default"
                            render={<Link to="/tasks" />}
                          >
                            <Activity data-icon="inline-start" />
                            查看任务进度
                          </Button>
                        )}
                      </>
                    )
                  })()}
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      setSubTarget(null)
                      setSubSeasonModeExplicit(false)
                      setSubEpisodeTarget(null)
                    }}
                  >
                    <X data-icon="inline-start" />
                    解绑目标
                  </Button>
                </div>
                </div>

                {/* Missing Episodes Quick Picker Strip for TV Series */}
                {subTarget.media_type === "tv" &&
                  subTargetEpisodesQuery.data &&
                  subTargetEpisodesQuery.data.missing_episodes.length > 0 && (
                    <div className="flex flex-col gap-2 rounded-xl border border-border/75 bg-background/60 p-2.5">
                      <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                        <span className="font-medium text-foreground">
                          缺中字分集（
                          <span className="tabular-nums text-destructive">
                            {subTargetEpisodesQuery.data.missing_episodes.length}
                          </span>{" "}
                          /{" "}
                          <span className="tabular-nums">
                            {subTargetEpisodesQuery.data.total_episodes}
                          </span>{" "}
                          集 · 点击单集定向搜索，或切换整季包）：
                        </span>
                        <Button
                          size="sm"
                          variant="outline"
                          className="h-7 rounded-lg px-2.5 text-xs"
                          disabled={autoGrabSubMutation.isPending}
                          onClick={() =>
                            autoGrabSubMutation.mutate({
                              ids: [subTarget.id],
                              relative_paths:
                                subTargetEpisodesQuery.data!.missing_episodes.map(
                                  (e) => e.relative_path
                                ),
                            })
                          }
                        >
                          <Subtitles data-icon="inline-start" />
                          后台只抓这 {subTargetEpisodesQuery.data.missing_episodes.length} 集缺字
                        </Button>
                      </div>
                      <div className="flex flex-wrap items-center gap-1.5">
                        {subTargetEpisodesQuery.data.missing_episodes.map((ep) => {
                          const isSelected =
                            subEpisodeTarget?.relativePath === ep.relative_path
                          return (
                            <button
                              key={ep.relative_path}
                              type="button"
                              title={ep.filename}
                              onClick={() => {
                                setSubSeasonModeExplicit(false)
                                setSubEpisodeTarget({
                                  season: ep.season,
                                  episode: ep.episode,
                                  relativePath: ep.relative_path,
                                  label: ep.label,
                                })
                              }}
                              className={cn(
                                "inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 font-mono text-xs font-medium tabular-nums transition-colors",
                                isSelected
                                  ? "border-primary bg-primary text-primary-foreground"
                                  : "border-border/80 bg-card text-foreground hover:border-primary/60 hover:text-primary"
                              )}
                            >
                              {ep.label}
                            </button>
                          )
                        })}
                        <button
                          type="button"
                          onClick={() => {
                            setSubSeasonModeExplicit(true)
                            setSubEpisodeTarget(null)
                          }}
                          className={cn(
                            "inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 text-xs font-medium transition-colors",
                            subEpisodeTarget === null
                              ? "border-primary/65 bg-primary/12 text-primary"
                              : "border-dashed border-border/80 bg-background/50 text-muted-foreground hover:text-foreground"
                          )}
                        >
                          搜整季压缩包
                        </button>
                      </div>
                    </div>
                  )}
              </CardContent>
            </Card>
          )}

          <form onSubmit={handleSubSearch} className="flex flex-col gap-2.5">
            <div className="flex flex-wrap gap-2">
              <Input
                className="min-w-0 flex-1 rounded-xl bg-card/85"
                placeholder="输入中/英文片名搜索（11 源并发：SubHD / 伪射手 / 字幕库 / R3Sub / TsukiHime / 迅雷 / SubDL / OpenSubtitles / AnimeTosho / SubtitleCat）..."
                value={subInput}
                onChange={(e) => setSubInput(e.target.value)}
              />
              <Input
                className="w-48 rounded-xl bg-card/85"
                placeholder="附加关键词（字幕组/版本）"
                value={subKeywordInput}
                onChange={(e) => setSubKeywordInput(e.target.value)}
              />
              <Select
                value={subLang}
                onValueChange={(v) => setSubLang((v ?? "zh") as "zh" | "en" | "all")}
              >
                <SelectTrigger className="w-36 rounded-xl bg-card/85">
                  <SelectValue>
                    {subLang === "en"
                      ? "英文字幕（供翻译）"
                      : subLang === "all"
                        ? "中文 + 英文"
                        : "中文字幕"}
                  </SelectValue>
                </SelectTrigger>
                <SelectContent>
                  <SelectGroup>
                    <SelectItem value="zh">中文字幕</SelectItem>
                    <SelectItem value="en">英文字幕（供翻译）</SelectItem>
                    <SelectItem value="all">中文 + 英文</SelectItem>
                  </SelectGroup>
                </SelectContent>
              </Select>
              <Button
                type="submit"
                className="rounded-xl"
                disabled={subtitlesQuery.isFetching}
              >
                <Search data-icon="inline-start" />
                {subtitlesQuery.isFetching ? "搜索中..." : "搜字幕"}
              </Button>
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-xs text-muted-foreground">字幕源筛选：</span>
              <Button
                type="button"
                size="sm"
                variant={subProviders.length === 0 ? "default" : "outline"}
                className="h-7 rounded-lg px-2.5 text-xs"
                onClick={() => setSubProviders([])}
              >
                全部 11 源
              </Button>
              {(
                [
                  ["subhd", "SubHD"],
                  ["assrt", "伪射手"],
                  ["zimuku", "字幕库"],
                  ["r3sub", "R3Sub"],
                  ["tsukihime", "TsukiHime"],
                  ["xunlei", "迅雷"],
                  ["subdl", "SubDL"],
                  ["opensubtitles", "OpenSub"],
                  ["opensubtitles_v3", "OSv3"],
                  ["animetosho", "AnimeTosho"],
                  ["subtitlecat", "SubtitleCat"],
                ] as const
              ).map(([id, label]) => {
                const active = subProviders.includes(id)
                return (
                  <Button
                    key={id}
                    type="button"
                    size="sm"
                    variant={active ? "secondary" : "outline"}
                    className="h-7 rounded-lg px-2 text-xs"
                    onClick={() =>
                      setSubProviders((prev) =>
                        prev.includes(id)
                          ? prev.filter((x) => x !== id)
                          : [...prev, id]
                      )
                    }
                  >
                    {label}
                  </Button>
                )
              })}
              {settingsQuery.data?.subtitles.subhd_wechat2tg_verify_url?.trim() && (
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  className="ml-auto h-7 rounded-lg px-2 text-xs"
                  render={
                    <a
                      href={settingsQuery.data.subtitles.subhd_wechat2tg_verify_url}
                      target="_blank"
                      rel="noreferrer"
                    />
                  }
                >
                  <ExternalLink data-icon="inline-start" />
                  SubHD 微信验证页
                </Button>
              )}
            </div>
            {subTarget &&
              subTargetEpisodesQuery.data &&
              subTargetEpisodesQuery.data.effective_search_titles.length > 0 && (
                <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-muted-foreground">
                  <span>实际并发多语言检索词：</span>
                  {subTargetEpisodesQuery.data.effective_search_titles.map((t) => (
                    <Badge key={t} variant="outline" className="text-[11px] font-normal">
                      {t}
                      {subEpisodeTarget ? ` ${subEpisodeTarget.label}` : ""}
                    </Badge>
                  ))}
                </div>
              )}
          </form>

          <Card>
            <CardHeader>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <CardTitle className="flex items-center gap-2">
                  <Subtitles className="size-4" />
                  <span>
                    字幕候选结果 (
                    <span className="tabular-nums">
                      {subtitlesQuery.data?.length ?? 0}
                    </span>
                    )
                  </span>
                </CardTitle>
                {(() => {
                  const rejectedCount = (subtitlesQuery.data ?? []).filter(
                    (s) => s.rejected
                  ).length
                  if (rejectedCount === 0) return null
                  return (
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Button
                        size="sm"
                        variant="outline"
                        className="rounded-lg"
                        onClick={() => setHideRejectedSubs((v) => !v)}
                      >
                        {hideRejectedSubs ? (
                          <Eye data-icon="inline-start" />
                        ) : (
                          <EyeOff data-icon="inline-start" />
                        )}
                        {hideRejectedSubs
                          ? `显示已淘汰 (${rejectedCount})`
                          : `隐藏已淘汰 (${rejectedCount})`}
                      </Button>
                      {subTarget && (
                        <Button
                          size="sm"
                          variant="ghost"
                          className="rounded-lg"
                          disabled={clearSubRejectionsMutation.isPending}
                          onClick={() =>
                            clearSubRejectionsMutation.mutate({
                              mediaId: subTarget.id,
                              relativePath: subEpisodeTarget?.relativePath,
                              episode: subEpisodeTarget?.episode,
                            })
                          }
                        >
                          <RotateCcw data-icon="inline-start" />
                          重置淘汰记录
                        </Button>
                      )}
                    </div>
                  )
                })()}
              </div>
              <CardDescription>
                自动聚合 TMDB 中/英/日多语言片名并发检索（英文模式优先用英文官方片名），覆盖 TsukiHime、R3Sub、迅雷、AnimeTosho、OpenSubtitles 与 SubDL；验轴失败或手动拉黑的字幕自动记入黑名单并沉底，后续巡检不再重复抓取。
              </CardDescription>
            </CardHeader>
            <CardContent>
              {(() => {
                const visibleSubs = (subtitlesQuery.data ?? []).filter(
                  (s) => !hideRejectedSubs || !s.rejected
                )
                return visibleSubs.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>文件名</TableHead>
                      <TableHead>来源</TableHead>
                      <TableHead>语言</TableHead>
                      <TableHead>评分</TableHead>
                      <TableHead className="text-right">操作</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {visibleSubs.map((sub) => (
                      <TableRow
                        key={`${sub.provider}-${sub.id}`}
                        className={cn(sub.rejected && "opacity-60")}
                      >
                        <TableCell className="max-w-md">
                          <div className="flex flex-col gap-0.5">
                            <div className="flex items-center gap-1.5">
                              <span
                                title={sub.filename}
                                className="truncate font-medium"
                              >
                                {sub.filename}
                              </span>
                              {sub.rejected && (
                                <Badge className="shrink-0 border-0 bg-destructive/15 text-destructive">
                                  {sub.rejection_source === "user_rejected"
                                    ? "已拉黑"
                                    : "已验轴淘汰"}
                                </Badge>
                              )}
                            </div>
                            {sub.rejected && sub.rejection_reason && (
                              <span
                                title={sub.rejection_reason}
                                className="truncate text-xs text-muted-foreground"
                              >
                                {sub.rejection_reason}
                              </span>
                            )}
                          </div>
                        </TableCell>
                        <TableCell>
                          <Badge variant="secondary">{sub.provider}</Badge>
                        </TableCell>
                        <TableCell>{sub.language}</TableCell>
                        <TableCell className="tabular-nums">{sub.score}</TableCell>
                        <TableCell className="text-right">
                          <div className="flex justify-end gap-1.5">
                            {subTarget ? (
                              <>
                                {/^en/i.test(sub.language) && (
                                  <Button
                                    size="sm"
                                    variant="secondary"
                                    className="rounded-lg"
                                    disabled={downloadSubMutation.isPending}
                                    onClick={() =>
                                      downloadSubMutation.mutate({
                                        media_id: subTarget.id,
                                        provider: sub.provider,
                                        candidate_id: sub.id,
                                        download_url: sub.download_url,
                                        filename: sub.filename,
                                        language: sub.language,
                                        episode: subEpisodeTarget?.episode,
                                        relative_path: subEpisodeTarget?.relativePath,
                                        auto_translate: true,
                                      })
                                    }
                                  >
                                    <Sparkles data-icon="inline-start" />
                                    下载并 LLM 翻译
                                  </Button>
                                )}
                                <Button
                                  size="sm"
                                  variant={
                                    sub.rejected || /^en/i.test(sub.language)
                                      ? "outline"
                                      : "default"
                                  }
                                  className="rounded-lg"
                                  disabled={downloadSubMutation.isPending}
                                  onClick={() =>
                                    downloadSubMutation.mutate({
                                      media_id: subTarget.id,
                                      provider: sub.provider,
                                      candidate_id: sub.id,
                                      download_url: sub.download_url,
                                      filename: sub.filename,
                                      language: sub.language,
                                      episode: subEpisodeTarget?.episode,
                                      relative_path: subEpisodeTarget?.relativePath,
                                    })
                                  }
                                >
                                  <Download data-icon="inline-start" />
                                  {sub.rejected ? "仍尝试下载" : "下载到媒体目录"}
                                </Button>
                                {!sub.rejected ? (
                                  <Button
                                    size="icon-sm"
                                    variant="ghost"
                                    className="rounded-lg"
                                    aria-label={`拉黑 ${sub.filename}`}
                                    title="拉黑此字幕（后续自动抓字幕和巡检将永久跳过）"
                                    disabled={rejectSubMutation.isPending}
                                    onClick={() =>
                                      rejectSubMutation.mutate({
                                        media_id: subTarget.id,
                                        provider: sub.provider,
                                        candidate_id: sub.id,
                                        download_url: sub.download_url,
                                        filename: sub.filename,
                                        relative_path: subEpisodeTarget?.relativePath,
                                        episode: subEpisodeTarget?.episode,
                                      })
                                    }
                                  >
                                    <Ban />
                                  </Button>
                                ) : (
                                  <Button
                                    size="icon-sm"
                                    variant="ghost"
                                    className="rounded-lg"
                                    aria-label={`解除拉黑 ${sub.filename}`}
                                    title="仅解除此条字幕黑名单"
                                    disabled={clearSubRejectionsMutation.isPending}
                                    onClick={() =>
                                      clearSubRejectionsMutation.mutate({
                                        mediaId: subTarget.id,
                                        candidateKey: canonicalSubtitleRejectionKey(
                                          sub.provider,
                                          sub.id,
                                          sub.download_url
                                        ),
                                      })
                                    }
                                  >
                                    <RotateCcw />
                                  </Button>
                                )}
                              </>
                            ) : (
                              <Button
                                size="sm"
                                variant="outline"
                                render={
                                  <a
                                    href={sub.download_url}
                                    target="_blank"
                                    rel="noreferrer"
                                  />
                                }
                              >
                                <ExternalLink data-icon="inline-start" />
                                直接下载
                              </Button>
                            )}
                          </div>
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>暂无字幕候选</EmptyTitle>
                    <EmptyDescription>
                      {subQuery.trim() && subLang === "zh"
                        ? "未搜到中文字幕，可切换为「英文字幕（供翻译）」下载并交给 LLM 翻译为双语 ASS。"
                        : "从「已有媒体库」点击任意影片的「搜字幕」即可自动绑定保存目录；TsukiHime、R3Sub、AnimeTosho 均免 Key 开箱即用。"}
                    </EmptyDescription>
                  </EmptyHeader>
                  {subQuery.trim() && subLang === "zh" && (
                    <Button
                      size="sm"
                      variant="secondary"
                      className="rounded-xl"
                      onClick={() => setSubLang("en")}
                    >
                      <Sparkles data-icon="inline-start" />
                      改搜英文字幕（供 LLM 翻译）
                    </Button>
                  )}
                </Empty>
              )
              })()}
            </CardContent>
          </Card>
        </TabsContent>

      {/* Single Rename Preview Dialog */}
      <Dialog
        open={renameTarget !== null && renamePreview !== null}
        onOpenChange={(open) => {
          if (!open) {
            setRenameTarget(null)
            setRenamePreview(null)
          }
        }}
      >
        <DialogContent className="max-h-[88dvh] overflow-y-auto sm:max-w-2xl">
          {renameTarget && renamePreview && (
            <>
              <DialogHeader>
                <DialogTitle>安全命名整理预览：{renameTarget.title}</DialogTitle>
                <DialogDescription>{renamePreview.message}</DialogDescription>
              </DialogHeader>

              <div className="flex flex-col gap-3">
                {!renamePreview.source_exists && (
                  <Alert variant="destructive">
                    <AlertTitle>路径未在当前主机找到</AlertTitle>
                    <AlertDescription>
                      请检查「设置 → TMDB & Jellyfin」中的路径前缀映射是否正确。
                    </AlertDescription>
                  </Alert>
                )}

                <ScrollArea className="max-h-96 rounded-lg border p-3">
                  <div className="flex flex-col gap-2">
                    {renamePreview.moves.length > 0 ? (
                      renamePreview.moves.map((mv, idx) => (
                        <div key={idx} className="flex flex-col gap-0.5 font-mono text-xs">
                          <span className="break-all text-muted-foreground">- {mv.from}</span>
                          <span className="break-all text-foreground">+ {mv.to}</span>
                        </div>
                      ))
                    ) : (
                      <p className="text-xs text-muted-foreground">
                        无需移动的文件。
                      </p>
                    )}
                  </div>
                </ScrollArea>
              </div>

              <DialogFooter>
                <Button
                  variant="outline"
                  onClick={() => {
                    setRenameTarget(null)
                    setRenamePreview(null)
                  }}
                >
                  取消
                </Button>
                <Button
                  disabled={
                    !renamePreview.source_exists ||
                    renamePreview.moves.length === 0 ||
                    applyRenameMutation.isPending
                  }
                  onClick={() => applyRenameMutation.mutate(renameTarget)}
                >
                  <FolderSync data-icon="inline-start" />
                  {applyRenameMutation.isPending
                    ? "执行中..."
                    : "确认执行重命名并刷新 Jellyfin"}
                </Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>

      {/* Batch Rename Preview & Result Dialog */}
      <Dialog
        open={batchPreview !== null}
        onOpenChange={(open) => {
          if (!open) setBatchPreview(null)
        }}
      >
        <DialogContent className="max-h-[88dvh] overflow-y-auto sm:max-w-3xl">
          {batchPreview && (
            <>
              <DialogHeader>
                <DialogTitle>
                  {batchPreview.dry_run
                    ? `批量安全整理预览（共 ${batchPreview.total} 部）`
                    : `批量整理执行结果（共 ${batchPreview.total} 部）`}
                </DialogTitle>
                <DialogDescription>
                  {batchPreview.dry_run
                    ? `就绪可执行 ${batchPreview.succeeded} 部，缺失/不可达 ${batchPreview.failed} 部（执行完后统一通知 Jellyfin 后台扫描）。`
                    : `成功 ${batchPreview.succeeded} 部，失败/跳过 ${batchPreview.failed} 部。已通知 Jellyfin 后台刷新（Jellyfin 扫库通常需几十秒，期间重复同步不会覆盖新路径）。`}
                </DialogDescription>
              </DialogHeader>

              <ScrollArea className="max-h-96 rounded-lg border p-3">
                <div className="flex flex-col gap-3">
                  {batchPreview.items.map((item) => (
                    <div
                      key={item.media_id}
                      className="flex flex-col gap-1.5 rounded-md border p-2.5"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-sm font-medium">{item.title}</span>
                        <Badge variant={item.ok ? "secondary" : "destructive"}>
                          {item.message}
                        </Badge>
                      </div>
                      {item.moves.map((mv, idx) => (
                        <div key={idx} className="flex flex-col gap-0.5 font-mono text-xs">
                          <span className="break-all text-muted-foreground">
                            - {mv.from}
                          </span>
                          <span className="break-all text-foreground">+ {mv.to}</span>
                        </div>
                      ))}
                    </div>
                  ))}
                </div>
              </ScrollArea>

              <DialogFooter>
                {batchPreview.dry_run ? (
                  <>
                    <Button variant="outline" onClick={() => setBatchPreview(null)}>
                      取消
                    </Button>
                    <Button
                      disabled={
                        batchPreview.succeeded === 0 || batchApplyMutation.isPending
                      }
                      onClick={() =>
                        batchApplyMutation.mutate(
                          batchPreview.items.filter((i) => i.ok).map((i) => i.media_id)
                        )
                      }
                    >
                      <FolderSync data-icon="inline-start" />
                      {batchApplyMutation.isPending
                        ? "正在批量执行..."
                        : `确认批量整理 ${batchPreview.succeeded} 部并刷新 Jellyfin`}
                    </Button>
                  </>
                ) : (
                  <Button onClick={() => setBatchPreview(null)}>完成并关闭</Button>
                )}
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>

      {/* Auto-Grab Subtitles Result Dialog */}
      <Dialog
        open={autoGrabResult !== null}
        onOpenChange={(open) => {
          if (!open) setAutoGrabResult(null)
        }}
      >
        <DialogContent className="max-h-[88dvh] overflow-y-auto sm:max-w-2xl">
          {autoGrabResult && (
            <>
              <DialogHeader>
                <DialogTitle>
                  自动抓取字幕结果（阈值 ≥{autoGrabResult.min_score} 分）
                </DialogTitle>
                <DialogDescription>
                  共检查 {autoGrabResult.processed} 部：成功下载 {autoGrabResult.downloaded}{" "}
                  部，未达标/跳过 {autoGrabResult.skipped} 部，失败 {autoGrabResult.failed} 部。
                </DialogDescription>
              </DialogHeader>

              <ScrollArea className="max-h-96 rounded-lg border p-3">
                <div className="flex flex-col gap-2.5">
                  {autoGrabResult.items.map((item) => (
                    <div
                      key={item.media_id}
                      className="flex flex-col gap-1 rounded-md border p-2.5"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-sm font-medium">{item.title}</span>
                        <Badge
                          variant={
                            item.status === "downloaded"
                              ? "default"
                              : item.status === "failed"
                                ? "destructive"
                                : "secondary"
                          }
                        >
                          {item.message}
                        </Badge>
                      </div>
                      {item.saved_path && (
                        <span className="break-all font-mono text-xs text-muted-foreground">
                          {item.saved_path}
                        </span>
                      )}
                    </div>
                  ))}
                </div>
              </ScrollArea>

              <DialogFooter>
                <Button onClick={() => setAutoGrabResult(null)}>完成并关闭</Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>

      {/* Disk Files & Embedded Subtitles Inspector Dialog */}
      <Dialog
        open={inspectMediaId !== null}
        onOpenChange={(open) => {
          if (!open) {
            setInspectMediaId(null)
            setFileReview(null)
            setTimingCheck(null)
          }
        }}
      >
        <DialogContent className="max-h-[88dvh] overflow-y-auto sm:max-w-3xl">
          <DialogHeader>
            <DialogTitle>
              实际磁盘文件与字幕轨：{inspectFilesQuery.data?.title ?? "加载中..."}
            </DialogTitle>
            <DialogDescription>
              查看该条目实际指向的完整路径、目录下全部文件及视频内封字幕轨道。
            </DialogDescription>
          </DialogHeader>

          {inspectFilesQuery.isLoading ? (
            <p className="text-sm text-muted-foreground">正在扫描磁盘目录与媒体轨道...</p>
          ) : inspectFilesQuery.isError ? (
            <Alert variant="destructive">
              <AlertTitle>读取失败</AlertTitle>
              <AlertDescription>{inspectFilesQuery.error.message}</AlertDescription>
            </Alert>
          ) : inspectFilesQuery.data ? (
            <div className="flex flex-col gap-4">
              <div className="flex flex-col gap-1.5 rounded-lg border bg-muted/40 p-3 font-mono text-xs">
                <div>
                  <span className="font-sans font-medium text-muted-foreground">
                    当前指向路径：
                  </span>
                  <span className="break-all">{inspectFilesQuery.data.local_path || "-"}</span>
                </div>
                <div>
                  <span className="font-sans font-medium text-muted-foreground">
                    所在检查目录：
                  </span>
                  <span className="break-all">{inspectFilesQuery.data.inspect_dir || "-"}</span>
                </div>
                {inspectFilesQuery.data.suggested_path && (
                  <div>
                    <span className="font-sans font-medium text-muted-foreground">
                      建议规范路径：
                    </span>
                    <span className="break-all">
                      {inspectFilesQuery.data.suggested_path}
                    </span>
                  </div>
                )}
              </div>

              {inspectFilesQuery.data.embedded_subtitles.length > 0 && (
                <div className="flex flex-col gap-2">
                  <span className="text-xs font-medium text-muted-foreground">
                    视频内封字幕轨道 ({inspectFilesQuery.data.embedded_subtitles.length})
                  </span>
                  <div className="flex flex-wrap gap-1.5">
                    {inspectFilesQuery.data.embedded_subtitles.map((s) => (
                      <Badge key={s.index} variant="outline">
                        #{s.index} · {s.language ?? "und"} · {s.codec}
                        {s.title ? ` (${s.title})` : ""}
                      </Badge>
                    ))}
                  </div>
                </div>
              )}

              {fileReview && (
                <Card className="border-primary/40 bg-muted/30">
                  <CardHeader className="pb-2">
                    <div className="flex items-center justify-between gap-2">
                      <CardTitle className="flex items-center gap-1.5 text-sm">
                        <ShieldCheck className="size-4" />
                        LLM 目录体检结论
                      </CardTitle>
                      <Badge
                        variant={
                          fileReview.verdict === "approve"
                            ? "secondary"
                            : fileReview.verdict === "reject"
                              ? "destructive"
                              : "default"
                        }
                      >
                        {fileReview.verdict === "approve"
                          ? "通过"
                          : fileReview.verdict === "reject"
                            ? "高风险"
                            : "需注意"}
                      </Badge>
                    </div>
                    <CardDescription>{fileReview.summary}</CardDescription>
                  </CardHeader>
                  <CardContent className="flex flex-col gap-3">
                    {fileReview.issues.length > 0 && (
                      <ul className="list-disc pl-4 text-xs text-muted-foreground">
                        {fileReview.issues.map((issue, i) => (
                          <li key={i}>{issue}</li>
                        ))}
                      </ul>
                    )}
                    {fileReview.cleanup_paths.length > 0 && inspectMediaId !== null && (
                      <div className="flex flex-col gap-2 rounded-md border bg-background p-2.5">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="text-xs font-medium">
                            建议清理 {fileReview.cleanup_paths.length} 个冗余非视频文件（严格保护视频文件）
                          </span>
                          <Button
                            size="sm"
                            variant="destructive"
                            disabled={cleanupFilesMutation.isPending}
                            onClick={() =>
                              cleanupFilesMutation.mutate({
                                id: inspectMediaId,
                                paths: fileReview.cleanup_paths,
                              })
                            }
                          >
                            <Trash2 data-icon="inline-start" />
                            {cleanupFilesMutation.isPending
                              ? "清理中..."
                              : `采纳建议并清理 (${fileReview.cleanup_paths.length})`}
                          </Button>
                        </div>
                        <ScrollArea className="max-h-28">
                          <div className="flex flex-col gap-0.5 font-mono text-[11px] text-muted-foreground">
                            {fileReview.cleanup_paths.map((p) => (
                              <span key={p} className="break-all">
                                - {p}
                              </span>
                            ))}
                          </div>
                        </ScrollArea>
                      </div>
                    )}
                  </CardContent>
                </Card>
              )}

              {timingCheck && inspectMediaId !== null && (
                <Card className="border-primary/40 bg-muted/30">
                  <CardHeader className="pb-2">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <CardTitle className="flex items-center gap-1.5 text-sm">
                        <Wand2 className="size-4" />
                        字幕时间轴对比：{timingCheck.relative_path}
                      </CardTitle>
                      <Badge
                        variant={
                          timingCheck.verdict.accepted ? "default" : "destructive"
                        }
                      >
                        {timingCheck.applied
                          ? "已写回对齐"
                          : timingCheck.verdict.accepted
                            ? timingCheck.verdict.corrected
                              ? "可自动对齐"
                              : "已精准对齐"
                            : "时间轴不匹配"}
                      </Badge>
                    </div>
                    <CardDescription>{timingCheck.message}</CardDescription>
                  </CardHeader>
                  <CardContent className="flex flex-col gap-2 text-xs">
                    <div className="flex flex-wrap gap-2 text-muted-foreground">
                      <span>参考源：{timingCheck.verdict.method}</span>
                      <span>相关性：{timingCheck.verdict.score.toFixed(2)}</span>
                      <span>Z-score：{timingCheck.verdict.peak_z.toFixed(1)}</span>
                      {timingCheck.verdict.window_offsets.length > 0 && (
                        <span className="font-mono">
                          各窗偏移(s)：[
                          {timingCheck.verdict.window_offsets
                            .map((v) => `${v >= 0 ? "+" : ""}${v.toFixed(1)}`)
                            .join(", ")}
                          ]
                        </span>
                      )}
                    </div>
                    {timingCheck.verdict.accepted &&
                      timingCheck.verdict.corrected &&
                      !timingCheck.applied && (
                        <div>
                          <Button
                            size="sm"
                            disabled={verifyTimingMutation.isPending}
                            onClick={() =>
                              verifyTimingMutation.mutate({
                                id: inspectMediaId,
                                relativePath: timingCheck.relative_path,
                                apply: true,
                              })
                            }
                          >
                            <Wand2 data-icon="inline-start" />
                            应用时间轴纠偏并写回文件
                          </Button>
                        </div>
                      )}
                  </CardContent>
                </Card>
              )}

              {inspectFilesQuery.data.duplicate_subtitle_count > 0 &&
                inspectMediaId !== null && (
                  <Card className="border-info/40 bg-info/5">
                    <CardContent className="flex flex-wrap items-center justify-between gap-3 py-3">
                      <div className="flex min-w-0 flex-1 flex-col gap-1">
                        <div className="flex flex-wrap items-center gap-2 text-sm font-medium">
                          <Layers className="size-4 text-info" />
                          <span>
                            检测到{" "}
                            <span className="tabular-nums">
                              {inspectFilesQuery.data.duplicate_subtitle_count}
                            </span>{" "}
                            个字节完全相同的重复字幕副本
                          </span>
                          <Badge variant="outline" className="tabular-nums">
                            可释放 {formatBytes(inspectFilesQuery.data.duplicate_subtitle_bytes)}
                          </Badge>
                        </div>
                        {inspectFilesQuery.data.duplicate_subtitle_samples.length > 0 && (
                          <span className="truncate font-mono text-xs text-muted-foreground">
                            示例：{inspectFilesQuery.data.duplicate_subtitle_samples.slice(0, 3).join(" · ")}
                          </span>
                        )}
                      </div>
                      <Button
                        size="sm"
                        variant="secondary"
                        disabled={dedupeMediaSubsMutation.isPending}
                        onClick={() => dedupeMediaSubsMutation.mutate(inspectMediaId)}
                      >
                        <Trash2 data-icon="inline-start" />
                        {dedupeMediaSubsMutation.isPending
                          ? "去重中..."
                          : "一键去重重复字幕"}
                      </Button>
                    </CardContent>
                  </Card>
                )}

              {inspectFilesQuery.data.duplicate_groups &&
                inspectFilesQuery.data.duplicate_groups.length > 0 &&
                inspectMediaId !== null && (
                  <DuplicateVersionsPanel
                    groups={inspectFilesQuery.data.duplicate_groups}
                    reclaimableBytes={inspectFilesQuery.data.reclaimable_bytes ?? 0}
                    busy={cleanupFilesMutation.isPending}
                    onCleanup={({ paths, migrateSubsTo, removeSiblingSubs }) =>
                      cleanupFilesMutation.mutate({
                        id: inspectMediaId,
                        paths,
                        options: {
                          allow_duplicate_videos: true,
                          migrate_subs_to: migrateSubsTo,
                          remove_sibling_subs: removeSiblingSubs,
                        },
                      })
                    }
                  />
                )}

              {/* Smart Drag-and-Drop Subtitle Upload & Safe Whole-Season Replace */}
              {inspectMediaId !== null && inspectFilesQuery.data.exists && (
                <div className="flex flex-col gap-3 rounded-xl border border-border/70 bg-background/45 p-3.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-col gap-0.5">
                      <span className="text-sm font-medium text-foreground">
                        智能拖放上传字幕 / 整季包安全替换
                      </span>
                      <span className="text-xs text-muted-foreground">
                        支持多选或拖放 .ass/.srt/.vtt 及 .zip/.rar/.7z 整季压缩包，自动识别简/繁/日/韩/英与集号（绝不覆盖 .llm 字幕）。
                      </span>
                    </div>
                    <label className="cursor-pointer">
                      <input
                        type="file"
                        multiple
                        accept=".ass,.ssa,.srt,.vtt,.zip,.rar,.7z"
                        className="hidden"
                        onChange={(e) => {
                          if (e.target.files) appendUploadFiles(e.target.files)
                          e.target.value = ""
                        }}
                      />
                      <span className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-border bg-card px-3 text-xs font-medium hover:bg-accent">
                        <Upload className="size-3.5" />
                        选择字幕 / 压缩包
                      </span>
                    </label>
                  </div>

                  <div
                    onDragEnter={(e) => {
                      e.preventDefault()
                      e.stopPropagation()
                      setIsDragActive(true)
                    }}
                    onDragOver={(e) => {
                      e.preventDefault()
                      e.stopPropagation()
                      if (!isDragActive) setIsDragActive(true)
                    }}
                    onDragLeave={(e) => {
                      e.preventDefault()
                      e.stopPropagation()
                      setIsDragActive(false)
                    }}
                    onDrop={(e) => {
                      e.preventDefault()
                      e.stopPropagation()
                      setIsDragActive(false)
                      if (e.dataTransfer?.files?.length) {
                        appendUploadFiles(e.dataTransfer.files)
                      }
                    }}
                    className={cn(
                      "flex flex-col items-center justify-center gap-1 rounded-lg border border-dashed px-4 py-4 text-center text-xs transition-colors",
                      isDragActive
                        ? "border-primary bg-primary/10 text-primary"
                        : "border-border/80 bg-muted/20 text-muted-foreground"
                    )}
                  >
                    <Upload className="size-4" />
                    <span>将字幕文件或整季压缩包拖放到此处</span>
                  </div>

                  {stagedUploadFiles.length > 0 && (
                    <div className="flex flex-col gap-2">
                      <div className="flex max-h-44 flex-col gap-1.5 overflow-y-auto">
                        {stagedUploadFiles.map((item, idx) => {
                          const isArchive = /\.(zip|rar|7z)$/i.test(item.file.name)
                          return (
                            <div
                              key={`${item.file.name}-${idx}`}
                              className="flex flex-wrap items-center gap-2 rounded-lg border border-border/70 bg-card/85 px-2.5 py-1.5 text-xs"
                            >
                              <span
                                title={item.file.name}
                                className="min-w-0 flex-1 truncate font-medium"
                              >
                                {item.file.name}
                              </span>
                              {!isArchive ? (
                                <>
                                  <Select
                                    value={item.language}
                                    onValueChange={(v) =>
                                      setStagedUploadFiles((prev) =>
                                        prev.map((x, i) =>
                                          i === idx
                                            ? { ...x, language: String(v ?? "zh-Hans") }
                                            : x
                                        )
                                      )
                                    }
                                  >
                                    <SelectTrigger className="h-7 w-24 text-xs">
                                      <SelectValue />
                                    </SelectTrigger>
                                    <SelectContent>
                                      <SelectGroup>
                                        <SelectItem value="zh-Hans">zh-Hans</SelectItem>
                                        <SelectItem value="zh-Hant">zh-Hant</SelectItem>
                                        <SelectItem value="en">en</SelectItem>
                                        <SelectItem value="ja">ja</SelectItem>
                                        <SelectItem value="ko">ko</SelectItem>
                                      </SelectGroup>
                                    </SelectContent>
                                  </Select>
                                  {inspectFilesQuery.data.media_type === "tv" && (
                                    <div className="flex items-center gap-1">
                                      <Input
                                        className="h-7 w-14 text-xs"
                                        placeholder="季"
                                        value={item.season}
                                        onChange={(e) =>
                                          setStagedUploadFiles((prev) =>
                                            prev.map((x, i) =>
                                              i === idx
                                                ? { ...x, season: e.target.value }
                                                : x
                                            )
                                          )
                                        }
                                      />
                                      <Input
                                        className="h-7 w-14 text-xs"
                                        placeholder="集"
                                        value={item.episode}
                                        onChange={(e) =>
                                          setStagedUploadFiles((prev) =>
                                            prev.map((x, i) =>
                                              i === idx
                                                ? { ...x, episode: e.target.value }
                                                : x
                                            )
                                          )
                                        }
                                      />
                                    </div>
                                  )}
                                </>
                              ) : (
                                <Badge variant="secondary">整季压缩包</Badge>
                              )}
                              {isArchive && inspectFilesQuery.data.media_type === "tv" && (
                                <Button
                                  type="button"
                                  size="sm"
                                  variant="outline"
                                  className="h-7 px-2 text-xs"
                                  disabled={previewSeasonReplaceMutation.isPending}
                                  onClick={() =>
                                    previewSeasonReplaceMutation.mutate({
                                      mediaId: inspectMediaId,
                                      archive: item.file,
                                    })
                                  }
                                >
                                  <ShieldCheck data-icon="inline-start" />
                                  安全替换预览
                                </Button>
                              )}
                              <Button
                                type="button"
                                size="icon-sm"
                                variant="ghost"
                                aria-label="移除待上传文件"
                                onClick={() =>
                                  setStagedUploadFiles((prev) =>
                                    prev.filter((_, i) => i !== idx)
                                  )
                                }
                              >
                                <X />
                              </Button>
                            </div>
                          )
                        })}
                      </div>

                      <div className="flex flex-wrap items-center justify-end gap-2">
                        <Button
                          type="button"
                          size="sm"
                          variant="ghost"
                          onClick={() => {
                            setStagedUploadFiles([])
                            setSeasonReplacePreview(null)
                            setSeasonReplaceArchive(null)
                          }}
                        >
                          清空列表
                        </Button>
                        <Button
                          type="button"
                          size="sm"
                          disabled={uploadSubtitlesMutation.isPending}
                          onClick={() =>
                            uploadSubtitlesMutation.mutate({
                              mediaId: inspectMediaId,
                              items: stagedUploadFiles,
                            })
                          }
                        >
                          <Upload data-icon="inline-start" />
                          {uploadSubtitlesMutation.isPending
                            ? "正在上传归位..."
                            : `上传并自动归位 (${stagedUploadFiles.length})`}
                        </Button>
                      </div>
                    </div>
                  )}

                  {seasonReplacePreview && seasonReplaceArchive && (
                    <div className="flex flex-col gap-2 rounded-lg border border-primary/40 bg-card/90 p-3 text-xs">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="font-medium text-foreground">
                          {seasonReplacePreview.message}
                        </span>
                        <div className="flex items-center gap-1.5">
                          <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            className="h-7 px-2 text-xs"
                            onClick={() => {
                              setSeasonReplacePreview(null)
                              setSeasonReplaceArchive(null)
                            }}
                          >
                            取消
                          </Button>
                          <Button
                            type="button"
                            size="sm"
                            className="h-7 px-2.5 text-xs"
                            disabled={
                              seasonReplacePreview.ready_count === 0 ||
                              applySeasonReplaceMutation.isPending
                            }
                            onClick={() =>
                              applySeasonReplaceMutation.mutate({
                                mediaId: inspectMediaId,
                                archive: seasonReplaceArchive,
                              })
                            }
                          >
                            <ShieldCheck data-icon="inline-start" />
                            {applySeasonReplaceMutation.isPending
                              ? "正在安全替换..."
                              : `确认替换 ${seasonReplacePreview.ready_count} 集（SHA-256 备份回滚）`}
                          </Button>
                        </div>
                      </div>
                      <div className="flex max-h-36 flex-col gap-1 overflow-y-auto">
                        {seasonReplacePreview.items.map((plan, idx) => (
                          <div
                            key={`${plan.archive_member}-${idx}`}
                            className="flex items-center justify-between gap-2 rounded border border-border/60 bg-background/50 px-2 py-1"
                          >
                            <span className="min-w-0 flex-1 truncate">
                              {plan.archive_member}
                            </span>
                            <div className="flex shrink-0 items-center gap-1.5">
                              {plan.episode !== null && (
                                <Badge variant="outline" className="tabular-nums">
                                  E{String(plan.episode).padStart(2, "0")}
                                </Badge>
                              )}
                              <Badge variant="secondary">{plan.language}</Badge>
                              <Badge
                                variant={
                                  plan.status === "ready" ? "default" : "outline"
                                }
                              >
                                {plan.status === "ready"
                                  ? plan.will_overwrite
                                    ? "备份并覆盖"
                                    : "新增写入"
                                  : "未匹配集号"}
                              </Badge>
                            </div>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              )}

              <div className="flex flex-col gap-2">
                <span className="text-xs font-medium text-muted-foreground">
                  目录下实际文件（共 {inspectFilesQuery.data.files.length} 个，按类型折叠）
                </span>
                <CategorizedFilesList
                  files={inspectFilesQuery.data.files}
                  exists={inspectFilesQuery.data.exists}
                  verifyingPath={verifyingSubPath}
                  translatingEpisode={translateSubMutation.isPending}
                  onSearchEpisodeSub={
                    inspectMediaId !== null
                      ? (relPath) => {
                          const targetItem = allMedia.find(
                            (x) => x.id === inspectMediaId
                          )
                          if (targetItem) {
                            jumpToEpisodeSubtitleSearch(targetItem, relPath)
                          }
                        }
                      : undefined
                  }
                  onTranslateEpisode={
                    inspectMediaId !== null
                      ? (relPath) =>
                          translateSubMutation.mutate({
                            mediaId: inspectMediaId,
                            relativePath: relPath,
                          })
                      : undefined
                  }
                  onPreviewSubtitle={(relPath) => {
                    setPreviewSubPath(relPath)
                    setPreviewSearch("")
                    setPreviewNotesOnly(false)
                    setPreviewView("compare")
                    setPreviewPage(1)
                  }}
                  onVerifySubtitle={
                    inspectMediaId !== null
                      ? (relPath) =>
                          verifyTimingMutation.mutate({
                            id: inspectMediaId,
                            relativePath: relPath,
                            apply: false,
                          })
                      : undefined
                  }
                />
              </div>
            </div>
          ) : null}

          <DialogFooter className="flex flex-wrap gap-2">
            {inspectMediaId !== null && (() => {
              const targetItem = allMedia.find((x) => x.id === inspectMediaId)
              if (!targetItem) return null
              return (
                <>
                  <Button
                    variant="outline"
                    disabled={setIgnoreSubMutation.isPending}
                    onClick={() =>
                      setIgnoreSubMutation.mutate({
                        id: targetItem.id,
                        ignored: targetItem.subtitle_status !== "ignored",
                      })
                    }
                  >
                    {targetItem.subtitle_status === "ignored" ? (
                      <Eye data-icon="inline-start" />
                    ) : (
                      <EyeOff data-icon="inline-start" />
                    )}
                    {targetItem.subtitle_status === "ignored"
                      ? "恢复缺字检测"
                      : "标记无需字幕"}
                  </Button>
                  <Button
                    variant="outline"
                    onClick={() => {
                      setDeleteFilesOnDisk(
                        (inspectFilesQuery.data?.files.length ?? 0) === 0
                      )
                      setDeleteTargets([targetItem])
                    }}
                  >
                    <Trash2 data-icon="inline-start" />
                    删除此媒体
                  </Button>
                  {targetItem.library_path && (
                    <Button
                      variant="outline"
                      disabled={previewRenameMutation.isPending}
                      onClick={() => previewRenameMutation.mutate(targetItem)}
                    >
                      <Wand2 data-icon="inline-start" />
                      检查 / 整理命名
                    </Button>
                  )}
                </>
              )
            })()}
            {inspectMediaId !== null && inspectFilesQuery.data?.exists && (
              <Button
                variant="secondary"
                disabled={reviewFilesMutation.isPending}
                onClick={() => reviewFilesMutation.mutate(inspectMediaId)}
              >
                <ShieldCheck data-icon="inline-start" />
                {reviewFilesMutation.isPending ? "LLM 正在审核目录..." : "LLM 体检审核"}
              </Button>
            )}
            <Button
              onClick={() => {
                setInspectMediaId(null)
                setFileReview(null)
                setTimingCheck(null)
                setPreviewSubPath(null)
                setStagedUploadFiles([])
                setSeasonReplacePreview(null)
                setSeasonReplaceArchive(null)
              }}
            >
              关闭
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Delete Media Confirmation Dialog */}
      <Dialog
        open={deleteTargets !== null}
        onOpenChange={(open) => {
          if (!open) {
            setDeleteTargets(null)
            setDeleteFilesOnDisk(false)
          }
        }}
      >
        <DialogContent className="sm:max-w-lg">
          {deleteTargets && (
            <>
              <DialogHeader>
                <DialogTitle>
                  {deleteTargets.length === 1
                    ? `删除媒体：${deleteTargets[0].title}`
                    : `批量删除 ${deleteTargets.length} 条媒体记录`}
                </DialogTitle>
                <DialogDescription>
                  默认仅从 Jellint 数据库中移除记录（不影响磁盘文件）；如需顺带清理空目录或本地文件，可勾选下方选项。
                </DialogDescription>
              </DialogHeader>

              <div className="flex flex-col gap-3">
                <ScrollArea className="max-h-40 rounded-xl border border-border/70 bg-background/45 p-2.5">
                  <div className="flex flex-col gap-1.5 text-xs">
                    {deleteTargets.map((item) => (
                      <div
                        key={item.id}
                        className="flex flex-col gap-0.5 rounded-lg border border-border/60 bg-card/70 px-2.5 py-1.5"
                      >
                        <span className="font-medium">
                          {item.title} {item.year ? `(${item.year})` : ""}
                        </span>
                        <span className="truncate font-mono text-[11px] text-muted-foreground">
                          {item.library_path || "（无本地路径 — 空记录）"}
                        </span>
                      </div>
                    ))}
                  </div>
                </ScrollArea>

                {deleteTargets.some((t) => Boolean(t.library_path)) && (
                  <label className="flex cursor-pointer items-start gap-2.5 rounded-xl border border-destructive/30 bg-destructive/8 p-3 text-xs">
                    <Checkbox
                      checked={deleteFilesOnDisk}
                      onCheckedChange={(checked) =>
                        setDeleteFilesOnDisk(Boolean(checked))
                      }
                      className="mt-0.5"
                    />
                    <div className="flex flex-col gap-0.5">
                      <span className="font-medium text-foreground">
                        同时删除磁盘上的本地文件 / 空目录
                      </span>
                      <span className="text-muted-foreground">
                        仅删除位于已配置媒体库根目录下的子路径（此操作不可撤销，适合清理空文件夹或废弃影片）。
                      </span>
                    </div>
                  </label>
                )}
              </div>

              <DialogFooter>
                <Button
                  variant="outline"
                  onClick={() => {
                    setDeleteTargets(null)
                    setDeleteFilesOnDisk(false)
                  }}
                >
                  取消
                </Button>
                <Button
                  variant="destructive"
                  disabled={deleteMediaMutation.isPending}
                  onClick={() =>
                    deleteMediaMutation.mutate({
                      targets: deleteTargets,
                      deleteFiles: deleteFilesOnDisk,
                    })
                  }
                >
                  <Trash2 data-icon="inline-start" />
                  {deleteMediaMutation.isPending
                    ? "正在删除..."
                    : deleteFilesOnDisk
                      ? "确认移除并清理磁盘"
                      : "确认仅移除记录"}
                </Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>

      {/* Bilingual / Translated Subtitle Preview Dialog */}
      <Dialog
        open={previewSubPath !== null}
        onOpenChange={(open) => {
          if (!open) setPreviewSubPath(null)
        }}
      >
        <DialogContent className="max-h-[90dvh] overflow-y-auto sm:max-w-4xl">
          <DialogHeader>
            <DialogTitle className="flex flex-wrap items-center gap-2">
              <Eye className="size-4" />
              <span className="break-all">字幕预览：{previewSubPath}</span>
            </DialogTitle>
            <DialogDescription className="flex flex-wrap items-center gap-1.5">
              {previewSubtitleQuery.data ? (
                <>
                  <Badge variant="secondary">
                    {previewSubtitleQuery.data.format.toUpperCase()}
                  </Badge>
                  {previewSubtitleQuery.data.is_llm && (
                    <Badge variant="default">LLM 双语翻译</Badge>
                  )}
                  {previewSubtitleQuery.data.is_bilingual &&
                    !previewSubtitleQuery.data.is_llm && (
                      <Badge variant="default">双语对照</Badge>
                    )}
                  {!previewSubtitleQuery.data.is_bilingual && (
                    <Badge variant="outline">单语字幕</Badge>
                  )}
                  <span>共 {previewSubtitleQuery.data.total_cues} 条对白</span>
                  {previewSubtitleQuery.data.note_count > 0 && (
                    <Badge variant="outline">
                      含 {previewSubtitleQuery.data.note_count} 条文化注释
                    </Badge>
                  )}
                </>
              ) : (
                "正在解析字幕内容..."
              )}
            </DialogDescription>
          </DialogHeader>

          {previewSubtitleQuery.isLoading ? (
            <p className="py-6 text-sm text-muted-foreground">正在读取并解析字幕文件...</p>
          ) : previewSubtitleQuery.isError ? (
            <Alert variant="destructive">
              <AlertTitle>读取字幕失败</AlertTitle>
              <AlertDescription>{previewSubtitleQuery.error.message}</AlertDescription>
            </Alert>
          ) : previewSubtitleQuery.data ? (
            <div className="flex flex-col gap-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-1.5">
                  <Button
                    size="sm"
                    variant={previewView === "compare" ? "default" : "outline"}
                    onClick={() => setPreviewView("compare")}
                  >
                    {previewSubtitleQuery.data.is_bilingual ? "双语对照视图" : "对白列表视图"}
                  </Button>
                  <Button
                    size="sm"
                    variant={previewView === "raw" ? "default" : "outline"}
                    onClick={() => setPreviewView("raw")}
                  >
                    原始字幕源码
                  </Button>
                  {previewSubtitleQuery.data.note_count > 0 && previewView === "compare" && (
                    <Button
                      size="sm"
                      variant={previewNotesOnly ? "default" : "secondary"}
                      onClick={() => {
                        setPreviewNotesOnly((v) => !v)
                        setPreviewPage(1)
                      }}
                    >
                      <Sparkles data-icon="inline-start" />
                      仅看文化注释 ({previewSubtitleQuery.data.note_count})
                    </Button>
                  )}
                </div>

                {previewView === "compare" && (
                  <Input
                    className="w-full sm:w-64"
                    placeholder="搜索译文 / 原文 / 时间..."
                    value={previewSearch}
                    onChange={(e) => {
                      setPreviewSearch(e.target.value)
                      setPreviewPage(1)
                    }}
                  />
                )}
              </div>

              {previewView === "raw" ? (
                <ScrollArea className="max-h-[52dvh] rounded-lg border bg-muted/40 p-3">
                  <pre className="whitespace-pre-wrap break-all font-mono text-xs leading-relaxed">
                    {previewSubtitleQuery.data.raw_sample}
                    {previewSubtitleQuery.data.raw_sample.length >= 12000
                      ? "\n\n...（源码仅预览前 12,000 字符，完整内容请切换对照视图翻页查看）"
                      : ""}
                  </pre>
                </ScrollArea>
              ) : (
                <>
                  <ScrollArea className="max-h-[52dvh] rounded-lg border">
                    {pagedPreviewCues.length > 0 ? (
                      <div className="divide-y">
                        {pagedPreviewCues.map((cue) => (
                          <div
                            key={`${cue.index}-${cue.start}`}
                            className="grid gap-2 px-3 py-2.5 text-xs sm:grid-cols-[120px_1fr]"
                          >
                            <div className="flex flex-row items-center gap-2 font-mono text-[11px] text-muted-foreground sm:flex-col sm:items-start sm:gap-0.5">
                              <span className="font-semibold text-foreground/70">
                                #{cue.index}
                              </span>
                              <span>{cue.start}</span>
                              <span className="hidden sm:inline">→ {cue.end}</span>
                            </div>
                            <div className="flex flex-col gap-1.5">
                              {previewSubtitleQuery.data.is_bilingual ? (
                                <div className="grid gap-2 md:grid-cols-2">
                                  <div className="flex flex-col gap-0.5 rounded-md bg-muted/40 px-2.5 py-1.5">
                                    <span className="text-[10px] font-medium text-muted-foreground">
                                      译文 / 中文
                                    </span>
                                    <span className="whitespace-pre-wrap break-words text-sm leading-snug text-foreground">
                                      {cue.translated || "—"}
                                    </span>
                                  </div>
                                  <div className="flex flex-col gap-0.5 rounded-md border px-2.5 py-1.5">
                                    <span className="text-[10px] font-medium text-muted-foreground">
                                      原文
                                    </span>
                                    <span className="whitespace-pre-wrap break-words text-xs leading-snug text-muted-foreground">
                                      {cue.original || "—"}
                                    </span>
                                  </div>
                                </div>
                              ) : (
                                <span className="whitespace-pre-wrap break-words text-sm leading-snug text-foreground">
                                  {cue.translated}
                                </span>
                              )}
                              {cue.note && (
                                <div className="flex items-center gap-1.5 rounded-md border border-primary/30 bg-primary/5 px-2 py-1 text-xs text-primary">
                                  <Sparkles className="size-3.5 shrink-0" />
                                  <span>顶部文化注释：{cue.note}</span>
                                </div>
                              )}
                            </div>
                          </div>
                        ))}
                      </div>
                    ) : (
                      <p className="p-6 text-center text-xs text-muted-foreground">
                        当前筛选下没有匹配的对白行。
                      </p>
                    )}
                  </ScrollArea>

                  <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
                    <span>
                      显示第{" "}
                      {filteredPreviewCues.length === 0
                        ? 0
                        : (safePreviewPage - 1) * previewPageSize + 1}
                      {" - "}
                      {Math.min(safePreviewPage * previewPageSize, filteredPreviewCues.length)}{" "}
                      条，共 {filteredPreviewCues.length} 条
                    </span>
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={safePreviewPage <= 1}
                        onClick={() => setPreviewPage(1)}
                      >
                        开头
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={previewTotalPages <= 2}
                        onClick={() =>
                          setPreviewPage(Math.max(1, Math.ceil(previewTotalPages / 2)))
                        }
                      >
                        中段
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={safePreviewPage >= previewTotalPages}
                        onClick={() => setPreviewPage(previewTotalPages)}
                      >
                        结尾
                      </Button>
                      <Button
                        size="sm"
                        variant="outline"
                        disabled={safePreviewPage <= 1}
                        onClick={() => setPreviewPage((p) => Math.max(1, p - 1))}
                      >
                        <ChevronLeft data-icon="inline-start" />
                        上一页
                      </Button>
                      <span>
                        {safePreviewPage} / {previewTotalPages}
                      </span>
                      <Button
                        size="sm"
                        variant="outline"
                        disabled={safePreviewPage >= previewTotalPages}
                        onClick={() =>
                          setPreviewPage((p) => Math.min(previewTotalPages, p + 1))
                        }
                      >
                        下一页
                        <ChevronRight data-icon="inline-end" />
                      </Button>
                    </div>
                  </div>
                </>
              )}
            </div>
          ) : null}

          <DialogFooter>
            <Button onClick={() => setPreviewSubPath(null)}>关闭预览</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog
        open={dedupePreview !== null}
        onOpenChange={(open) => {
          if (!open) setDedupePreview(null)
        }}
      >
        <DialogContent className="flex max-h-[85vh] flex-col sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <Layers className="size-4 text-info" />
              全库重复字幕去重预览（字节级校验）
            </DialogTitle>
            <DialogDescription>
              仅清理同一目录下字节 100% 完全相同的重复字幕副本（如旧工具生成的 .chi.0.ass ~ .chi.200.ass），每组强制保留最规范的 1 份主字幕。
            </DialogDescription>
          </DialogHeader>

          {dedupePreview && (
            <div className="flex min-h-0 flex-1 flex-col gap-3">
              <div className="flex flex-wrap items-center gap-2 rounded-xl border border-border/70 bg-muted/30 p-3 text-xs">
                <Badge variant="secondary" className="tabular-nums">
                  涉及 {dedupePreview.affected_media} 部作品
                </Badge>
                <Badge variant="outline" className="tabular-nums">
                  可清理 {dedupePreview.duplicate_files} 个重复字幕
                </Badge>
                <Badge variant="outline" className="tabular-nums">
                  可释放 {formatBytes(dedupePreview.reclaimed_bytes)}
                </Badge>
              </div>

              {dedupePreview.details.length === 0 ? (
                <p className="rounded-xl border border-border/70 p-4 text-center text-sm text-muted-foreground">
                  太干净了！全库未发现字节完全相同的重复字幕副本。
                </p>
              ) : (
                <ScrollArea className="min-h-0 flex-1 rounded-xl border border-border/70 p-2">
                  <div className="flex flex-col gap-1.5">
                    {dedupePreview.details.map((item) => (
                      <div
                        key={item.media_id}
                        className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border/60 bg-background/60 px-3 py-2 text-xs"
                      >
                        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                          <span className="truncate font-medium">{item.title}</span>
                          <span className="text-muted-foreground tabular-nums">
                            保留 {item.kept_files} 份主字幕 · 删除 {item.duplicate_files} 份重复副本
                          </span>
                        </div>
                        <Badge variant="secondary" className="tabular-nums">
                          {formatBytes(item.reclaimable_bytes)}
                        </Badge>
                      </div>
                    ))}
                  </div>
                </ScrollArea>
              )}
            </div>
          )}

          <DialogFooter className="flex flex-wrap gap-2">
            <Button variant="outline" onClick={() => setDedupePreview(null)}>
              取消
            </Button>
            {dedupePreview && dedupePreview.duplicate_files > 0 && (
              <Button
                variant="destructive"
                disabled={dedupeAllSubsMutation.isPending}
                onClick={() => dedupeAllSubsMutation.mutate(false)}
              >
                <Trash2 data-icon="inline-start" />
                {dedupeAllSubsMutation.isPending
                  ? "正在全库去重..."
                  : `确认一键清理 (${dedupePreview.duplicate_files} 个)`}
              </Button>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Media Identity & Season Self-Healing Audit Dialog */}
      <Dialog
        open={identityReport !== null}
        onOpenChange={(open) => {
          if (!open) setIdentityReport(null)
        }}
      >
        <DialogContent className="flex max-h-[85vh] flex-col gap-4 overflow-hidden sm:max-w-3xl">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <ShieldCheck className="size-4 text-primary" />
              错片 / 错季自动体检报告
            </DialogTitle>
            <DialogDescription>
              自动检测文件名与刮削片名冲突、同名翻拍集数不匹配、以及根目录散落第 2 季+ 分集；修正后自动写入 tvshow.nfo 锁定 TMDB ID，防止 Jellyfin 扫库反弹。
            </DialogDescription>
          </DialogHeader>

          {identityReport && (
            <div className="flex min-h-0 flex-1 flex-col gap-3">
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-border/75 bg-background/50 px-3.5 py-2.5 text-xs">
                <span className="tabular-nums text-muted-foreground">
                  已扫描剧集 <strong className="text-foreground">{identityReport.scanned}</strong> 部，发现异常{" "}
                  <strong className="text-warning">{identityReport.issues.length}</strong> 处
                </span>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={auditIdentityMutation.isPending}
                  onClick={() => auditIdentityMutation.mutate()}
                >
                  <RefreshCw data-icon="inline-start" />
                  重新扫描
                </Button>
              </div>

              {identityReport.issues.length === 0 ? (
                <div className="flex flex-col items-center justify-center gap-2 rounded-2xl border border-border/70 bg-background/40 py-10 text-center">
                  <CheckCircle2 className="size-8 text-success" />
                  <p className="text-sm font-medium">所有剧集身份与季号结构均正常</p>
                  <p className="text-xs text-muted-foreground">
                    未发现文件名错刮、同名旧版集数溢出或根目录错季问题。
                  </p>
                </div>
              ) : (
                <ScrollArea className="min-h-0 flex-1 pr-2">
                  <div className="flex flex-col gap-3">
                    {identityReport.issues.map((issue) => {
                      const isFixing =
                        fixIdentityMutation.isPending && fixingIdentityId === issue.media_id
                      const kindLabel =
                        issue.issue_kind === "wrong_title"
                          ? "疑似刮错片"
                          : issue.issue_kind === "wrong_adaptation"
                            ? "真人/动画版本错配"
                            : issue.issue_kind === "episode_count_mismatch"
                              ? "同名旧版集数溢出"
                              : issue.issue_kind === "franchise_pack"
                                ? "系列合集包 / 畸形分季"
                                : "根目录错季"
                      const canApply =
                        (issue.suggested_action === "rebind_tmdb" &&
                          issue.suggested_tmdb_id !== null) ||
                        (issue.suggested_action === "move_to_season" &&
                          issue.suggested_season !== null) ||
                        issue.suggested_action === "archive_abnormal_seasons"

                      return (
                        <div
                          key={`${issue.media_id}-${issue.issue_kind}`}
                          className="flex flex-col gap-2.5 rounded-2xl border border-border/80 bg-card/80 p-3.5"
                        >
                          <div className="flex flex-wrap items-start justify-between gap-2">
                            <div className="flex min-w-0 flex-1 flex-col gap-1">
                              <div className="flex flex-wrap items-center gap-1.5">
                                <Badge className="bg-warning/15 text-warning">
                                  {kindLabel}
                                </Badge>
                                <span className="font-semibold">
                                  {issue.current_title}
                                  {issue.current_year ? ` (${issue.current_year})` : ""}
                                </span>
                                <span className="font-mono text-xs text-muted-foreground tabular-nums">
                                  TMDB #{issue.current_tmdb_id}
                                </span>
                              </div>
                              <p className="text-xs text-muted-foreground">{issue.reason}</p>
                            </div>
                            <div className="flex flex-wrap items-center gap-1.5">
                              {issue.issue_kind === "franchise_pack" && (
                                <Button
                                  size="sm"
                                  disabled={previewSplitPackMutation.isPending}
                                  onClick={() => previewSplitPackMutation.mutate(issue.media_id)}
                                >
                                  <Wand2 data-icon="inline-start" />
                                  {previewSplitPackMutation.isPending
                                    ? "解析中..."
                                    : "预览智能拆分"}
                                </Button>
                              )}
                              {canApply ? (
                                <Button
                                  size="sm"
                                  variant={
                                    issue.issue_kind === "franchise_pack"
                                      ? "outline"
                                      : "default"
                                  }
                                  disabled={fixIdentityMutation.isPending}
                                  onClick={() => fixIdentityMutation.mutate(issue)}
                                >
                                  <Wand2 data-icon="inline-start" />
                                  {isFixing
                                    ? "修正中..."
                                    : issue.suggested_action === "move_to_season"
                                      ? `移入 Season ${String(issue.suggested_season).padStart(2, "0")}`
                                      : issue.suggested_action === "archive_abnormal_seasons"
                                        ? "仅归档异常分季"
                                        : "一键修正并写 NFO"}
                                </Button>
                              ) : (
                                <Button
                                  size="sm"
                                  variant="outline"
                                  onClick={() => {
                                    setIdentityReport(null)
                                    setInspectMediaId(issue.media_id)
                                  }}
                                >
                                  <FolderOpen data-icon="inline-start" />
                                  查看目录
                                </Button>
                              )}
                            </div>
                          </div>

                          {issue.suggested_action === "rebind_tmdb" && issue.suggested_title && (
                            <div className="flex flex-wrap items-center gap-2 rounded-xl border border-success/30 bg-success/10 px-3 py-2 text-xs">
                              <span className="font-medium text-success">建议改绑为：</span>
                              <span className="font-semibold">
                                {issue.suggested_title}
                                {issue.suggested_year ? ` (${issue.suggested_year})` : ""}
                              </span>
                              {issue.suggested_original_title &&
                                issue.suggested_original_title !== issue.suggested_title && (
                                  <span className="text-muted-foreground">
                                    {issue.suggested_original_title}
                                  </span>
                                )}
                              <Badge variant="secondary" className="tabular-nums">
                                TMDB #{issue.suggested_tmdb_id}
                                {issue.suggested_tmdb_episodes
                                  ? ` · ${issue.suggested_tmdb_episodes} 集`
                                  : ""}
                              </Badge>
                            </div>
                          )}

                          <div className="flex flex-col gap-1 rounded-xl border border-border/60 bg-background/45 px-3 py-2">
                            <span className="truncate font-mono text-[11px] text-muted-foreground">
                              {issue.library_path}
                            </span>
                            <div className="flex flex-wrap gap-1.5">
                              {issue.evidence_files.slice(0, 3).map((f) => (
                                <span
                                  key={f}
                                  className="max-w-full truncate rounded-md bg-muted/60 px-2 py-0.5 font-mono text-[11px] text-foreground/85"
                                >
                                  {f}
                                </span>
                              ))}
                            </div>
                          </div>
                        </div>
                      )
                    })}
                  </div>
                </ScrollArea>
              )}
            </div>
          )}

          <DialogFooter>
            <Button variant="outline" onClick={() => setIdentityReport(null)}>
              关闭
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Smart Franchise Collections Dialog (Jellyfin BoxSets Sync + Poster Wall Folding) */}
      <Dialog
        open={collectionsPlan !== null}
        onOpenChange={(open) => {
          if (!open) setCollectionsPlan(null)
        }}
      >
        <DialogContent className="flex max-h-[85dvh] max-w-3xl flex-col overflow-hidden">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <Library className="size-5 text-primary" />
              智能系列合集（磁盘独立 · 逻辑聚合）
            </DialogTitle>
            <DialogDescription>
              {collectionsPlan
                ? `已扫描 ${collectionsPlan.total_media_scanned} 部媒体${
                    collectionsPlan.tmdb_enriched > 0
                      ? `（补全 ${collectionsPlan.tmdb_enriched} 部 TMDB 系列归属）`
                      : ""
                  }，共识别 ${collectionsPlan.collections.length} 个多部作品系列。同步后 Jellyfin 自动生成合集卡片，Jellint 海报墙同步支持按系列折叠。`
                : "正在扫描系列合集..."}
            </DialogDescription>
          </DialogHeader>

          {collectionsPlan && (
            <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-hidden">
              {collectionsPlan.collections.length === 0 ? (
                <div className="flex flex-col items-center justify-center gap-2 rounded-2xl border border-border/70 bg-muted/20 py-10 text-center">
                  <Library className="size-8 text-muted-foreground" />
                  <p className="text-sm font-medium">当前库中暂未识别出多部作品系列</p>
                  <p className="text-xs text-muted-foreground">
                    当同一系列包含 2 部及以上电影或剧集时会自动归拢。
                  </p>
                </div>
              ) : (
                <ScrollArea className="min-h-0 flex-1 pr-2">
                  <div className="flex flex-col gap-3">
                    {collectionsPlan.collections.map((col) => {
                      const isSyncingThis =
                        syncCollectionsMutation.isPending &&
                        (syncingCollectionKey === col.key || syncingCollectionKey === "__all__")
                      return (
                        <div
                          key={col.key}
                          className="flex flex-col gap-2.5 rounded-2xl border border-border/80 bg-card/80 p-3.5"
                        >
                          <div className="flex flex-wrap items-start justify-between gap-2">
                            <div className="flex min-w-0 flex-1 flex-col gap-1">
                              <div className="flex flex-wrap items-center gap-2">
                                <span className="font-semibold">{col.name}</span>
                                <Badge variant="secondary" className="tabular-nums">
                                  共 {col.members.length} 部
                                </Badge>
                                {col.movie_count > 0 && (
                                  <Badge variant="outline" className="tabular-nums">
                                    电影 {col.movie_count}
                                  </Badge>
                                )}
                                {col.tv_count > 0 && (
                                  <Badge variant="outline" className="tabular-nums">
                                    剧集 {col.tv_count}
                                  </Badge>
                                )}
                                {col.year_min && col.year_max && (
                                  <span className="font-mono text-xs text-muted-foreground tabular-nums">
                                    {col.year_min === col.year_max
                                      ? col.year_min
                                      : `${col.year_min}–${col.year_max}`}
                                  </span>
                                )}
                              </div>
                            </div>
                            <div className="flex items-center gap-1.5">
                              <Button
                                size="sm"
                                variant="secondary"
                                onClick={() => {
                                  const lead = col.members[0]
                                  setCollectionsPlan(null)
                                  setSeriesCompleteTarget({
                                    name: col.name,
                                    tmdbCollectionId: col.tmdb_collection_id,
                                    mediaType: lead?.media_type,
                                    tmdbId: lead?.tmdb_id,
                                  })
                                }}
                              >
                                <Sparkles data-icon="inline-start" />
                                查漏补缺
                              </Button>
                              <Button
                                size="sm"
                                variant="ghost"
                                onClick={() => {
                                  setCollectionsPlan(null)
                                  setActiveCollection(col.name)
                                  setPage(1)
                                }}
                              >
                                <Eye data-icon="inline-start" />
                                筛选查看
                              </Button>
                              <Button
                                size="sm"
                                variant="outline"
                                disabled={
                                  syncCollectionsMutation.isPending ||
                                  col.jellyfin_ready_count < 2
                                }
                                onClick={() => syncCollectionsMutation.mutate([col.key])}
                              >
                                <RefreshCw data-icon="inline-start" />
                                {isSyncingThis ? "同步中..." : "同步到 Jellyfin"}
                              </Button>
                            </div>
                          </div>
                          <div className="flex flex-wrap gap-1.5">
                            {col.members.map((mem) => (
                              <Badge
                                key={mem.media_id}
                                variant="secondary"
                                className="max-w-full truncate text-[11px]"
                              >
                                {mem.title}
                                {mem.year ? ` (${mem.year})` : ""}
                              </Badge>
                            ))}
                          </div>
                        </div>
                      )
                    })}
                  </div>
                </ScrollArea>
              )}
            </div>
          )}

          <DialogFooter className="flex flex-wrap items-center justify-between gap-2">
            <Button variant="outline" onClick={() => setCollectionsPlan(null)}>
              关闭
            </Button>
            {collectionsPlan && collectionsPlan.collections.length > 0 && (
              <Button
                disabled={syncCollectionsMutation.isPending}
                onClick={() => syncCollectionsMutation.mutate(undefined)}
              >
                <Sparkles data-icon="inline-start" />
                {syncCollectionsMutation.isPending
                  ? "正在同步 Jellyfin 合集..."
                  : `一键同步全部 ${collectionsPlan.collections.length} 个合集到 Jellyfin`}
              </Button>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Series / Franchise Completion Modal */}
      <SeriesCompletionDialog
        target={seriesCompleteTarget}
        onClose={() => setSeriesCompleteTarget(null)}
      />

      {/* Franchise Collection Pack Split Preview Dialog */}
      <Dialog
        open={splitPackPreview !== null}
        onOpenChange={(open) => {
          if (!open) {
            setSplitPackPreview(null)
            setSelectedSplitSubdirs([])
          }
        }}
      >
        <DialogContent className="flex max-h-[85dvh] max-w-4xl flex-col overflow-hidden">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <Wand2 className="size-5 text-primary" />
              系列合集包无损拆分预览
            </DialogTitle>
            <DialogDescription>
              {splitPackPreview
                ? `源目录：${splitPackPreview.source_path}（共识别 ${splitPackPreview.items.length} 个子目录；同盘原子移动，不删除任何视频与特典）`
                : "正在解析合集包..."}
            </DialogDescription>
          </DialogHeader>

          {splitPackPreview && (
            <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-hidden">
              {splitPackPreview.items.length === 0 ? (
                <div className="rounded-2xl border border-border/70 bg-muted/20 py-10 text-center text-sm text-muted-foreground">
                  未检测到可拆分的子作品目录。
                </div>
              ) : (
                <ScrollArea className="min-h-0 flex-1 pr-2">
                  <div className="flex flex-col gap-2.5">
                    {splitPackPreview.items.map((item) => {
                      const checked = selectedSplitSubdirs.includes(item.source_subdir)
                      return (
                        <div
                          key={item.source_subdir}
                          className="flex items-start gap-3 rounded-xl border border-border/75 bg-card/80 p-3"
                        >
                          <Checkbox
                            className="mt-1"
                            checked={checked}
                            onCheckedChange={(v) => {
                              setSelectedSplitSubdirs((prev) =>
                                v
                                  ? [...prev, item.source_subdir]
                                  : prev.filter((s) => s !== item.source_subdir)
                              )
                            }}
                          />
                          <div className="flex min-w-0 flex-1 flex-col gap-1">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <Badge
                                className={cn(
                                  "border-0 text-[11px]",
                                  item.action === "move_movie"
                                    ? "bg-chart-1/15 text-chart-1"
                                    : item.action === "move_tv_season"
                                      ? "bg-chart-5/15 text-chart-5"
                                      : "bg-muted text-muted-foreground"
                                )}
                              >
                                {item.action === "move_movie"
                                  ? "拆为独立电影"
                                  : item.action === "move_tv_season"
                                    ? "拆为独立剧集"
                                    : "归档特典/异常"}
                              </Badge>
                              <span className="truncate text-sm font-medium">
                                {item.matched_title ?? item.detected_title}
                                {(item.matched_year ?? item.detected_year)
                                  ? ` (${item.matched_year ?? item.detected_year})`
                                  : ""}
                              </span>
                              {item.matched_tmdb_id && (
                                <Badge variant="secondary" className="font-mono text-[11px] tabular-nums">
                                  TMDB #{item.matched_tmdb_id}
                                </Badge>
                              )}
                              <span className="text-xs text-muted-foreground tabular-nums">
                                {item.video_count} 个视频
                              </span>
                            </div>
                            <span className="truncate font-mono text-[11px] text-muted-foreground">
                              源：{item.source_subdir}
                            </span>
                            <span className="truncate font-mono text-[11px] text-success">
                              目标：{item.target_dir}
                            </span>
                            <span className="text-xs text-muted-foreground">{item.note}</span>
                          </div>
                        </div>
                      )
                    })}
                  </div>
                </ScrollArea>
              )}
            </div>
          )}

          <DialogFooter className="flex flex-wrap items-center justify-between gap-2">
            <Button
              variant="outline"
              onClick={() => {
                setSplitPackPreview(null)
                setSelectedSplitSubdirs([])
              }}
            >
              取消
            </Button>
            {splitPackPreview && selectedSplitSubdirs.length > 0 && (
              <Button
                disabled={executeSplitPackMutation.isPending}
                onClick={() =>
                  executeSplitPackMutation.mutate({
                    mediaId: splitPackPreview.media_id,
                    items: splitPackPreview.items.filter((i) =>
                      selectedSplitSubdirs.includes(i.source_subdir)
                    ),
                  })
                }
              >
                <Wand2 data-icon="inline-start" />
                {executeSplitPackMutation.isPending
                  ? "正在无损拆分..."
                  : `确认无损拆分 (${selectedSplitSubdirs.length} 项)`}
              </Button>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <SeerrMediaDetailDialog
        media={detailMedia}
        onClose={() => setDetailMediaId(null)}
        onInspectFiles={(item) => setInspectMediaId(item.id)}
        onSearchSubtitles={(item) => jumpToSubtitleSearch(item)}
        onSearchEpisodeSubtitle={(item, ep) =>
          jumpToEpisodeSubtitleSearch(item, ep.relative_path)
        }
        onAutoGrabMissingEpisodes={(item, relativePaths) =>
          autoGrabSubMutation.mutate({
            ids: [item.id],
            relative_paths: relativePaths,
          })
        }
        onTranslate={(item) => translateSubMutation.mutate({ mediaId: item.id })}
        onPreviewRename={(item) => previewRenameMutation.mutate(item)}
        onToggleIgnore={(item) =>
          setIgnoreSubMutation.mutate({
            id: item.id,
            ignored: item.subtitle_status !== "ignored",
          })
        }
        translating={translateSubMutation.isPending}
        ignoring={setIgnoreSubMutation.isPending}
      />

      {banner && (
        <div className="fixed right-4 bottom-20 z-50 w-[min(26rem,calc(100vw-2rem))] md:bottom-4">
          <Alert
            variant={banner.ok ? "default" : "destructive"}
            className="rounded-2xl bg-popover/95 shadow-lg ring-1 ring-border/80"
          >
            <CheckCircle2 className="size-4" />
            <AlertTitle className="flex items-center justify-between gap-2">
              <span>{banner.ok ? "操作已提交" : "操作提示"}</span>
              <button
                type="button"
                aria-label="关闭提示"
                className="rounded p-0.5 text-muted-foreground hover:text-foreground"
                onClick={() => setBanner(null)}
              >
                <X className="size-3.5" />
              </button>
            </AlertTitle>
            <AlertDescription className="flex flex-col gap-2">
              <span>{banner.text}</span>
              {banner.ok &&
                (banner.text.includes("任务中心") || banner.text.includes("后台")) && (
                  <Button
                    size="sm"
                    variant="outline"
                    className="w-fit"
                    render={<Link to="/tasks" />}
                  >
                    <Activity data-icon="inline-start" />
                    前往任务中心查看进度
                  </Button>
                )}
            </AlertDescription>
          </Alert>
        </div>
      )}
    </Tabs>
  )
}
