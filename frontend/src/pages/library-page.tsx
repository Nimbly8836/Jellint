import { useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Link } from "react-router-dom"
import {
  Activity,
  CheckCircle2,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Download,
  ExternalLink,
  FolderOpen,
  FolderSync,
  Layers,
  RefreshCw,
  Search,
  ShieldCheck,
  Sparkles,
  Subtitles,
  Trash2,
  Wand2,
  X,
} from "lucide-react"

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
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import {
  api,
  formatBytes,
  type AutoGrabSubtitlesResponse,
  type BatchRenameMediaResponse,
  type DiskFileEntry,
  type LlmReviewVerdict,
  type MediaItem,
  type RenameMediaResponse,
  type VerifySubtitleTimingResponse,
} from "@/lib/api"

type LibraryFilter =
  | "all"
  | "missing_sub"
  | "needs_rename"
  | "movie"
  | "tv"
  | "anime"

function subtitleBadge(status: string) {
  switch (status) {
    case "embedded":
      return <Badge variant="secondary">内封中字</Badge>
    case "external":
      return <Badge variant="secondary">外挂中字</Badge>
    case "llm":
      return <Badge variant="outline">LLM 双语</Badge>
    case "missing":
      return <Badge variant="destructive">缺中字</Badge>
    default:
      return <Badge variant="outline">未检测</Badge>
  }
}

function CategorizedFilesList({
  files,
  exists,
  verifyingPath,
  onVerifySubtitle,
}: {
  files: DiskFileEntry[]
  exists: boolean
  verifyingPath?: string | null
  onVerifySubtitle?: (relativePath: string) => void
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
                      <div className="flex shrink-0 items-center gap-2">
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
  const [activeTab, setActiveTab] = useState("media")
  const [filter, setFilter] = useState<LibraryFilter>("all")
  const [keyword, setKeyword] = useState("")
  const [page, setPage] = useState(1)
  const [pageSize, setPageSize] = useState(20)
  const [selectedIds, setSelectedIds] = useState<number[]>([])

  const [subInput, setSubInput] = useState("")
  const [subQuery, setSubQuery] = useState("")
  const [subTarget, setSubTarget] = useState<MediaItem | null>(null)
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null)
  const [renameTarget, setRenameTarget] = useState<MediaItem | null>(null)
  const [renamePreview, setRenamePreview] = useState<RenameMediaResponse | null>(null)
  const [batchPreview, setBatchPreview] = useState<BatchRenameMediaResponse | null>(null)
  const [autoGrabResult, setAutoGrabResult] = useState<AutoGrabSubtitlesResponse | null>(null)
  const [inspectMediaId, setInspectMediaId] = useState<number | null>(null)
  const [fileReview, setFileReview] = useState<LlmReviewVerdict | null>(null)
  const [timingCheck, setTimingCheck] = useState<VerifySubtitleTimingResponse | null>(null)
  const [verifyingSubPath, setVerifyingSubPath] = useState<string | null>(null)
  const [submittedTranslateIds, setSubmittedTranslateIds] = useState<number[]>([])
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

  const reviewFilesMutation = useMutation({
    mutationFn: (id: number) => api.reviewMediaFiles(id),
    onSuccess: (res) => setFileReview(res),
    onError: (err) => setBanner({ ok: false, text: `LLM 目录体检失败：${err.message}` }),
  })

  const cleanupFilesMutation = useMutation({
    mutationFn: ({ id, paths }: { id: number; paths: string[] }) =>
      api.cleanupMediaFiles(id, paths),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media-files", inspectMediaId] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      setFileReview(null)
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `清理文件失败：${err.message}` }),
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
  const unmatchedQuery = useQuery({
    queryKey: ["unmatched"],
    queryFn: api.listUnmatched,
  })
  const subtitlesQuery = useQuery({
    queryKey: ["subtitle-search", subQuery, subTarget?.tmdb_id],
    queryFn: () => api.searchSubtitles(subQuery, subTarget?.tmdb_id),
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
    }) => api.downloadSubtitle(payload),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `下载字幕失败：${err.message}` }),
  })

  const translateSubMutation = useMutation({
    mutationFn: (mediaId: number) => api.translateSubtitle(mediaId),
    onSuccess: (res, mediaId) => {
      setSubmittedTranslateIds((prev) =>
        prev.includes(mediaId) ? prev : [...prev, mediaId]
      )
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["tasks-running"] })
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `LLM 翻译失败：${err.message}` }),
  })

  const autoGrabSubMutation = useMutation({
    mutationFn: (ids?: number[]) =>
      api.autoGrabSubtitles(ids && ids.length > 0 ? { ids } : { limit: 15 }),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      setAutoGrabResult(res)
      setBanner({
        ok: res.failed === 0,
        text: `自动抓字幕完成（阈值 ≥${res.min_score} 分）：成功下载 ${res.downloaded} 部，未达标/跳过 ${res.skipped} 部，失败 ${res.failed} 部。`,
      })
    },
    onError: (err) => setBanner({ ok: false, text: `自动抓字幕失败：${err.message}` }),
  })

  const syncMutation = useMutation({
    mutationFn: api.syncJellyfin,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["discover"] })
      setBanner({
        ok: true,
        text: `已从 Jellyfin 同步 ${res.total_synced} 部作品（电影 ${res.movies} / 剧集 ${res.series}），其中缺中字 ${res.missing_subtitles} 部、建议规范命名 ${res.needs_rename} 部。`,
      })
    },
    onError: (err) => setBanner({ ok: false, text: `Jellyfin 同步失败：${err.message}` }),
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
  const missingSubCount = allMedia.filter((m) => m.subtitle_status === "missing").length
  const needsRenameCount = allMedia.filter(
    (m) => m.library_path && !m.naming_compliant
  ).length

  const filteredMedia = useMemo(() => {
    const q = keyword.trim().toLowerCase()
    return allMedia.filter((m) => {
      if (filter === "missing_sub" && m.subtitle_status !== "missing") return false
      if (filter === "needs_rename" && (!m.library_path || m.naming_compliant)) return false
      if (filter === "movie" && m.media_type !== "movie") return false
      if (filter === "tv" && m.media_type !== "tv") return false
      if (filter === "anime" && !m.is_anime) return false
      if (q) {
        const hay = `${m.title} ${m.original_title ?? ""} ${m.library_path ?? ""}`.toLowerCase()
        if (!hay.includes(q)) return false
      }
      return true
    })
  }, [allMedia, filter, keyword])

  const totalPages = Math.max(1, Math.ceil(filteredMedia.length / pageSize))
  const safePage = Math.min(page, totalPages)
  const pageItems = useMemo(() => {
    const start = (safePage - 1) * pageSize
    return filteredMedia.slice(start, start + pageSize)
  }, [filteredMedia, safePage, pageSize])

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
  }

  function jumpToSubtitleSearch(item: MediaItem) {
    setSubTarget(item)
    const searchTerm = item.original_title || item.title
    setSubInput(searchTerm)
    setSubQuery(searchTerm)
    setActiveTab("subtitles")
  }

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
        <div className="flex flex-col gap-1">
          <h1 className="text-2xl font-semibold tracking-tight">
            已有媒体库整理与增强
          </h1>
          <p className="text-sm text-muted-foreground">
            同步现有 Jellyfin 媒体库，支持分页检索、多选批量安全重命名（自动附带外挂字幕）与中文字幕体检。
          </p>
        </div>

        <div className="flex flex-wrap gap-2">
          <Button
            variant="outline"
            disabled={autoGrabSubMutation.isPending}
            onClick={() => autoGrabSubMutation.mutate(undefined)}
          >
            <Subtitles data-icon="inline-start" />
            {autoGrabSubMutation.isPending ? "正在自动抓取字幕..." : "自动抓缺失字幕"}
          </Button>
          <Button
            disabled={syncMutation.isPending}
            onClick={() => syncMutation.mutate()}
          >
            <RefreshCw data-icon="inline-start" />
            {syncMutation.isPending ? "正在同步 Jellyfin..." : "从 Jellyfin 同步已有库"}
          </Button>
        </div>
      </div>

      {banner && (
        <Alert variant={banner.ok ? "default" : "destructive"}>
          <CheckCircle2 className="size-4" />
          <AlertTitle>{banner.ok ? "同步 / 整理状态" : "操作提示"}</AlertTitle>
          <AlertDescription>{banner.text}</AlertDescription>
        </Alert>
      )}

      <div className="grid grid-cols-2 gap-4 md:grid-cols-4">
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>已追踪 / 已入库</CardDescription>
            <CardTitle className="text-2xl">{allMedia.length}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>缺中文字幕</CardDescription>
            <CardTitle className="text-2xl">{missingSubCount}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>建议规范命名</CardDescription>
            <CardTitle className="text-2xl">{needsRenameCount}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>待人工确认文件</CardDescription>
            <CardTitle className="text-2xl">
              {unmatchedQuery.data?.length ?? 0}
            </CardTitle>
          </CardHeader>
        </Card>
      </div>

      <Tabs value={activeTab} onValueChange={setActiveTab}>
        <div className="w-full overflow-x-auto pb-1">
          <TabsList className="w-max">
            <TabsTrigger value="media">已有媒体库 ({allMedia.length})</TabsTrigger>
            <TabsTrigger value="unmatched">
              待人工确认 ({unmatchedQuery.data?.length ?? 0})
            </TabsTrigger>
            <TabsTrigger value="subtitles">内置字幕搜索</TabsTrigger>
          </TabsList>
        </div>

        <TabsContent value="media" className="flex flex-col gap-4 pt-2">
          <div className="flex flex-col gap-3 lg:flex-row lg:items-center lg:justify-between">
            <div className="flex flex-wrap gap-1.5">
              {(
                [
                  ["all", `全部 (${allMedia.length})`],
                  ["missing_sub", `缺中字 (${missingSubCount})`],
                  ["needs_rename", `待整理 (${needsRenameCount})`],
                  ["movie", "电影"],
                  ["tv", "剧集"],
                  ["anime", "日漫"],
                ] as const
              ).map(([key, label]) => (
                <Button
                  key={key}
                  size="sm"
                  variant={filter === key ? "default" : "outline"}
                  onClick={() => handleFilterChange(key)}
                >
                  {label}
                </Button>
              ))}
            </div>

            <div className="flex w-full items-center gap-2 lg:w-80">
              <Input
                placeholder="筛选片名、原名或路径..."
                value={keyword}
                onChange={(e) => {
                  setKeyword(e.target.value)
                  setPage(1)
                }}
              />
            </div>
          </div>

          <Card className="bg-muted/30">
            <CardContent className="flex flex-wrap items-center justify-between gap-3 py-3">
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
                  variant="outline"
                  disabled={selectedIds.length === 0 || autoGrabSubMutation.isPending}
                  onClick={() => autoGrabSubMutation.mutate(selectedIds)}
                >
                  <Subtitles data-icon="inline-start" />
                  {autoGrabSubMutation.isPending
                    ? "抓取中..."
                    : `批量自动抓字幕 (${selectedIds.length})`}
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

              <div className="flex items-center gap-2">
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
                  <SelectTrigger size="sm" className="w-20">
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
              {pageItems.length > 0 ? (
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
                          {m.library_path && (!m.naming_compliant || m.media_type === "tv") && (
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
                              <button
                                type="button"
                                className="flex max-w-full flex-col gap-0.5 text-left hover:underline"
                                onClick={() => setInspectMediaId(m.id)}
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
                                {m.library_path && (!m.naming_compliant || m.media_type === "tv") && (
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
                              </div>
                            </TableCell>
                          </TableRow>
                        ))}
                      </TableBody>
                    </Table>
                  </div>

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
            <CardHeader>
              <CardTitle>待人工确认队列</CardTitle>
              <CardDescription>
                当下载目录中的文件无法唯一确定集数时，不会盲目重命名，而是进入此队列等待确认。
              </CardDescription>
            </CardHeader>
            <CardContent>
              {unmatchedQuery.data && unmatchedQuery.data.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>源文件路径</TableHead>
                      <TableHead>体积</TableHead>
                      <TableHead>原因</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {unmatchedQuery.data.map((file) => (
                      <TableRow key={file.id}>
                        <TableCell className="max-w-lg truncate font-mono text-xs">
                          {file.source_path}
                        </TableCell>
                        <TableCell>{formatBytes(file.file_size)}</TableCell>
                        <TableCell className="text-muted-foreground">
                          {file.reason}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>没有待确认的文件</EmptyTitle>
                    <EmptyDescription>
                      所有已完成下载的文件均已自动匹配或暂未触发整理。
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
              <CardContent className="flex flex-wrap items-center justify-between gap-3 py-3">
                <div className="flex flex-col gap-0.5">
                  <span className="text-sm font-medium">
                    当前目标影片：{subTarget.title}{" "}
                    {subTarget.year ? `(${subTarget.year})` : ""}
                  </span>
                  {subTarget.library_path && (
                    <span className="font-mono text-xs text-muted-foreground">
                      保存目录：{subTarget.library_path}
                    </span>
                  )}
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  {(() => {
                    const isRunning =
                      runningTranslateTitles.has(subTarget.title) ||
                      submittedTranslateIds.includes(subTarget.id)
                    return (
                      <>
                        <Button
                          size="sm"
                          variant={isRunning ? "outline" : "secondary"}
                          disabled={translateSubMutation.isPending || isRunning}
                          onClick={() => translateSubMutation.mutate(subTarget.id)}
                        >
                          <Sparkles data-icon="inline-start" />
                          {translateSubMutation.isPending
                            ? "正在提交翻译任务..."
                            : isRunning
                              ? "后台翻译进行中..."
                              : "LLM 翻译内封字幕 (.llm.zh-Hans.ass)"}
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
                    onClick={() => setSubTarget(null)}
                  >
                    <X data-icon="inline-start" />
                    解绑目标
                  </Button>
                </div>
              </CardContent>
            </Card>
          )}

          <form onSubmit={handleSubSearch} className="flex gap-2">
            <Input
              placeholder="输入中/英文片名搜索（AnimeTosho 免 Key + Assrt + SubDL）..."
              value={subInput}
              onChange={(e) => setSubInput(e.target.value)}
            />
            <Button type="submit" disabled={subtitlesQuery.isFetching}>
              <Search data-icon="inline-start" />
              {subtitlesQuery.isFetching ? "搜索中..." : "搜字幕"}
            </Button>
          </form>

          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <Subtitles className="size-4" />
                字幕候选结果 ({subtitlesQuery.data?.length ?? 0})
              </CardTitle>
              <CardDescription>
                支持 AnimeTosho（免 Key）、Assrt、SubDL 聚合搜索，下载时自动解压 ZIP 并按 Jellyfin 规范落盘到视频同目录。
              </CardDescription>
            </CardHeader>
            <CardContent>
              {subtitlesQuery.data && subtitlesQuery.data.length > 0 ? (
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
                    {subtitlesQuery.data.map((sub) => (
                      <TableRow key={`${sub.provider}-${sub.id}`}>
                        <TableCell className="max-w-md truncate font-medium">
                          {sub.filename}
                        </TableCell>
                        <TableCell>
                          <Badge variant="secondary">{sub.provider}</Badge>
                        </TableCell>
                        <TableCell>{sub.language}</TableCell>
                        <TableCell>{sub.score}</TableCell>
                        <TableCell className="text-right">
                          <div className="flex justify-end gap-1.5">
                            {subTarget ? (
                              <Button
                                size="sm"
                                disabled={downloadSubMutation.isPending}
                                onClick={() =>
                                  downloadSubMutation.mutate({
                                    media_id: subTarget.id,
                                    provider: sub.provider,
                                    candidate_id: sub.id,
                                    download_url: sub.download_url,
                                    filename: sub.filename,
                                    language: sub.language,
                                  })
                                }
                              >
                                <Download data-icon="inline-start" />
                                下载到媒体目录
                              </Button>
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
                      从「已有媒体库」点击任意影片的「搜字幕」即可自动绑定保存目录；AnimeTosho 免 Key 开箱即用，电影/美剧建议在设置页填入 Assrt Token 或 SubDL API Key。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>
      </Tabs>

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

              <div className="flex flex-col gap-2">
                <span className="text-xs font-medium text-muted-foreground">
                  目录下实际文件（共 {inspectFilesQuery.data.files.length} 个，按类型折叠）
                </span>
                <CategorizedFilesList
                  files={inspectFilesQuery.data.files}
                  exists={inspectFilesQuery.data.exists}
                  verifyingPath={verifyingSubPath}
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
              }}
            >
              关闭
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {banner && (
        <div className="fixed right-4 bottom-20 z-50 w-[min(26rem,calc(100vw-2rem))] md:bottom-4">
          <Alert
            variant={banner.ok ? "default" : "destructive"}
            className="bg-popover shadow-lg ring-1 ring-foreground/10"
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
    </div>
  )
}
