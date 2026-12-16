import { useEffect, useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  Download,
  FolderSync,
  Inbox,
  RefreshCw,
  Search,
  Server,
  Trash2,
  X,
} from "lucide-react"
import { useNavigate, useSearchParams } from "react-router-dom"

import {
  BentoCardHeader,
  PageHeader,
  SegmentedFilterBar,
  UnderlineTabsBar,
} from "@/components/page-chrome"
import { MediaPosterImage } from "@/components/seerr-media-detail"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent } from "@/components/ui/card"
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@/components/ui/empty"
import { Input } from "@/components/ui/input"
import { Progress } from "@/components/ui/progress"
import { Switch } from "@/components/ui/switch"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { Tabs, TabsContent } from "@/components/ui/tabs"
import { api, formatBytes, type ReleaseCandidate } from "@/lib/api"

type HubTab = "requests" | "active" | "search"

function parseTabParam(raw: string | null, hasQuery: boolean): HubTab {
  if (hasQuery || raw === "search") return "search"
  if (raw === "active") return "active"
  return "requests"
}

function requestStatusBadge(status: string) {
  switch (status) {
    case "searching":
      return <Badge variant="default">搜种中...</Badge>
    case "downloading":
      return <Badge variant="secondary">已推种下载中</Badge>
    case "completed":
    case "available":
      return <Badge variant="secondary">已入库</Badge>
    case "no_results":
      return <Badge variant="destructive">无可用种子</Badge>
    case "failed":
      return <Badge variant="destructive">搜种/推种失败</Badge>
    case "approved":
      return <Badge variant="outline">待搜种</Badge>
    default:
      return <Badge variant="outline">{status}</Badge>
  }
}

export function DownloadsPage() {
  const navigate = useNavigate()
  const [params, setParams] = useSearchParams()
  const urlQuery = params.get("q") ?? ""
  const urlTab = params.get("tab")
  const urlMediaIdParam = params.get("media_id")
  const urlMediaId = urlMediaIdParam ? Number(urlMediaIdParam) || undefined : undefined

  const [tab, setTab] = useState<HubTab>(() =>
    parseTabParam(urlTab, urlQuery.trim().length > 0)
  )
  const [queryInput, setQueryInput] = useState(urlQuery)
  const [submittedQuery, setSubmittedQuery] = useState(urlQuery)
  const [linkedMediaId, setLinkedMediaId] = useState<number | undefined>(urlMediaId)
  const [showExternal, setShowExternal] = useState(false)
  const [grabMessage, setGrabMessage] = useState<{ ok: boolean; text: string } | null>(
    null
  )
  const [reqFilter, setReqFilter] = useState<"all" | "active" | "done" | "issue">("all")
  const [organizingId, setOrganizingId] = useState<number | null>(null)
  const queryClient = useQueryClient()

  // Keep local state in sync when deep-linked from Dashboard / CommandPalette / redirects
  useEffect(() => {
    if (urlQuery.trim().length > 0) {
      setQueryInput(urlQuery)
      setSubmittedQuery(urlQuery)
      setLinkedMediaId(urlMediaId)
      setTab("search")
    } else if (urlTab === "requests" || urlTab === "active" || urlTab === "search") {
      setTab(urlTab)
    }
  }, [urlQuery, urlTab, urlMediaId])

  function handleTabChange(next: string) {
    const resolved: HubTab =
      next === "active" || next === "search" ? next : "requests"
    setTab(resolved)
    const nextParams = new URLSearchParams(params)
    nextParams.set("tab", resolved)
    if (resolved !== "search") {
      nextParams.delete("q")
      nextParams.delete("media_id")
    }
    setParams(nextParams, { replace: true })
  }

  function openManualSearch(keyword: string, mediaId?: number) {
    setQueryInput(keyword)
    setSubmittedQuery(keyword)
    setLinkedMediaId(mediaId)
    setTab("search")
    const nextParams = new URLSearchParams()
    nextParams.set("tab", "search")
    if (keyword.trim()) nextParams.set("q", keyword.trim())
    if (mediaId) nextParams.set("media_id", String(mediaId))
    setParams(nextParams, { replace: true })
  }

  const requestsQuery = useQuery({
    queryKey: ["requests"],
    queryFn: api.listRequests,
    refetchInterval: (query) => {
      const hasSearching = query.state.data?.some((r) => r.status === "searching")
      return hasSearching ? 2_500 : 10_000
    },
  })

  const mediaQuery = useQuery({
    queryKey: ["media"],
    queryFn: api.listMedia,
  })

  const downloadsQuery = useQuery({
    queryKey: ["downloads"],
    queryFn: api.listDownloads,
    refetchInterval: 10_000,
  })

  const mediaById = useMemo(
    () => new Map((mediaQuery.data ?? []).map((m) => [m.id, m])),
    [mediaQuery.data]
  )

  const requests = requestsQuery.data ?? []
  const jellintTasks = downloadsQuery.data?.tasks ?? []
  const liveTorrents = downloadsQuery.data?.live_torrents ?? []

  const liveByHash = useMemo(
    () =>
      new Map(liveTorrents.map((t) => [t.hash.toLowerCase(), t])),
    [liveTorrents]
  )

  // Map media_id -> latest Jellint download task so the Requests tab can display live progress inline
  const taskByMediaId = useMemo(() => {
    const map = new Map<number, (typeof jellintTasks)[number]>()
    for (const dt of jellintTasks) {
      if (dt.media_id && !map.has(dt.media_id)) {
        map.set(dt.media_id, dt)
      }
    }
    return map
  }, [jellintTasks])

  const releaseSearchQuery = useQuery({
    queryKey: ["release-search", submittedQuery],
    queryFn: () => api.searchReleases(submittedQuery),
    enabled: submittedQuery.trim().length > 0,
  })

  const retryRequestMutation = useMutation({
    mutationFn: (id: number) => api.retryRequestSearch(id),
    onSuccess: () => {
      setGrabMessage({ ok: true, text: "已重新发起自动搜种，结果将实时更新。" })
      queryClient.invalidateQueries({ queryKey: ["requests"] })
      queryClient.invalidateQueries({ queryKey: ["downloads"] })
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
    },
    onError: (err) => {
      setGrabMessage({ ok: false, text: `重新搜种失败：${err.message}` })
    },
  })

  const deleteRequestMutation = useMutation({
    mutationFn: (id: number) => api.deleteRequest(id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["requests"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
    },
  })

  const grabMutation = useMutation({
    mutationFn: (c: ReleaseCandidate) =>
      api.grabRelease({
        download_url: c.download_url,
        raw_title: c.title,
        media_id: linkedMediaId,
        season_number: c.parsed.season ?? undefined,
        episode_number: c.parsed.episode ?? undefined,
      }),
    onSuccess: (_data, candidate) => {
      setGrabMessage({ ok: true, text: `已推送至 Transmission：${candidate.title}` })
      queryClient.invalidateQueries({ queryKey: ["downloads"] })
      queryClient.invalidateQueries({ queryKey: ["requests"] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["tmdb-series"] })
      queryClient.invalidateQueries({ queryKey: ["tmdb-collection"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
    },
    onError: (err) => {
      setGrabMessage({ ok: false, text: `推送失败：${err.message}` })
    },
  })

  const retryOrganizeMutation = useMutation({
    mutationFn: (id: number) => {
      setOrganizingId(id)
      return api.retryOrganizeDownload(id)
    },
    onSuccess: (res) => {
      setGrabMessage({ ok: res.ok, text: res.message })
      queryClient.invalidateQueries({ queryKey: ["downloads"] })
      queryClient.invalidateQueries({ queryKey: ["requests"] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
    },
    onError: (err) => {
      setGrabMessage({ ok: false, text: `整理入库失败：${err.message}` })
    },
    onSettled: () => setOrganizingId(null),
  })

  function handleSearch(e: React.FormEvent) {
    e.preventDefault()
    setSubmittedQuery(queryInput)
  }

  function handleRefreshAll() {
    requestsQuery.refetch()
    downloadsQuery.refetch()
  }

  const linkedMedia = linkedMediaId ? mediaById.get(linkedMediaId) : undefined

  const totalDownRate = useMemo(
    () => liveTorrents.reduce((acc, t) => acc + t.rate_download, 0),
    [liveTorrents]
  )

  const reqCounts = useMemo(() => {
    let active = 0
    let done = 0
    let issue = 0
    for (const r of requests) {
      if (r.status === "available" || r.status === "completed") done += 1
      else if (r.status === "no_results" || r.status === "failed") issue += 1
      else active += 1
    }
    return { active, done, issue }
  }, [requests])

  const filteredRequests = useMemo(() => {
    if (reqFilter === "all") return requests
    if (reqFilter === "done")
      return requests.filter(
        (r) => r.status === "available" || r.status === "completed"
      )
    if (reqFilter === "issue")
      return requests.filter(
        (r) => r.status === "no_results" || r.status === "failed"
      )
    return requests.filter(
      (r) =>
        r.status !== "available" &&
        r.status !== "completed" &&
        r.status !== "no_results" &&
        r.status !== "failed"
    )
  }, [requests, reqFilter])

  return (
    <Tabs value={tab} onValueChange={handleTabChange} className="flex flex-col gap-4">
      <PageHeader
        icon={Download}
        iconTone="bg-chart-5/15 text-chart-5 ring-chart-5/30"
        title="请求与下载"
        description="求片追剧请求、聚合搜种与 Transmission 硬链接入库追踪"
        actions={
          <div className="flex flex-wrap items-center gap-2">
            {totalDownRate > 0 && (
              <Badge
                variant="outline"
                className="rounded-xl border-chart-5/40 bg-chart-5/15 px-2.5 py-1 text-chart-5 tabular-nums"
              >
                下载中 {formatBytes(totalDownRate)}/s
              </Badge>
            )}
            <Button
              size="sm"
              variant="outline"
              className="rounded-xl bg-card/80"
              onClick={handleRefreshAll}
            >
              <RefreshCw data-icon="inline-start" />
              刷新状态
            </Button>
          </div>
        }
      />

      <UnderlineTabsBar
        value={tab}
        onValueChange={handleTabChange}
        items={[
          { value: "requests", label: "请求队列", count: requests.length },
          { value: "active", label: "下载任务", count: jellintTasks.length },
          { value: "search", label: "聚合搜种" },
        ]}
      />

      {grabMessage && (
        <Alert
          variant={grabMessage.ok ? "default" : "destructive"}
          className="rounded-2xl"
        >
          <AlertTitle>{grabMessage.ok ? "操作通知" : "操作提示"}</AlertTitle>
          <AlertDescription className="flex flex-wrap items-center justify-between gap-2">
            <span>{grabMessage.text}</span>
            {grabMessage.ok && tab === "search" && (
              <Button
                size="sm"
                variant="outline"
                className="rounded-lg"
                onClick={() => handleTabChange("active")}
              >
                查看下载任务
              </Button>
            )}
          </AlertDescription>
        </Alert>
      )}

      {/* Tab 1: Requests Queue */}
      <TabsContent value="requests" className="mt-0 flex flex-col gap-3.5">
        <SegmentedFilterBar
          value={reqFilter}
          onValueChange={(v) =>
            setReqFilter(v as "all" | "active" | "done" | "issue")
          }
          items={[
            { value: "all", label: "全部", count: requests.length },
            { value: "active", label: "进行中", count: reqCounts.active },
            {
              value: "done",
              label: "已入库",
              count: reqCounts.done,
              tone: "success",
            },
            {
              value: "issue",
              label: "缺种/异常",
              count: reqCounts.issue,
              tone: "warning",
            },
          ]}
        />
        <Card>
          <BentoCardHeader
            icon={Inbox}
            iconTone="bg-chart-4/15 text-chart-4"
            title={`求片与追剧队列 (${filteredRequests.length})`}
            description="在「发现影视」求片后自动搜种推种；缺种时可直接点「手动挑种」切换至聚合搜种。"
          />
          <CardContent>
            {filteredRequests.length > 0 ? (
              <>
                {/* Mobile Cards (< md) */}
                <div className="flex flex-col gap-3 md:hidden">
                  {filteredRequests.map((req) => {
                    const media = mediaById.get(req.media_id)
                    const title = media?.title ?? `Media #${req.media_id}`
                    const linkedTask = taskByMediaId.get(req.media_id)
                    const live = linkedTask
                      ? liveByHash.get(linkedTask.torrent_hash.toLowerCase())
                      : undefined
                    const pct = linkedTask
                      ? Math.round((live ? live.percent_done : linkedTask.progress) * 100)
                      : null

                    return (
                      <div
                        key={req.id}
                        className="flex flex-col gap-2 rounded-xl border border-border/70 bg-background/45 p-3"
                      >
                        <div className="flex items-start justify-between gap-2">
                          <div className="flex min-w-0 items-center gap-2.5">
                            {media && (
                              <button
                                type="button"
                                className="aspect-[2/3] w-10 shrink-0 overflow-hidden rounded-md border border-border/70 bg-muted"
                                onClick={() => navigate(`/library?detail=${media.id}`)}
                              >
                                <MediaPosterImage media={media} />
                              </button>
                            )}
                            <button
                              type="button"
                              className="truncate text-left text-sm font-medium hover:text-primary"
                              onClick={() =>
                                media && navigate(`/library?detail=${media.id}`)
                              }
                            >
                              {title}
                            </button>
                          </div>
                          {requestStatusBadge(req.status)}
                        </div>
                        <div className="flex flex-wrap gap-1">
                          <Badge variant="secondary">
                            {media?.media_type === "movie" ? "电影" : "剧集"}
                          </Badge>
                          {media?.is_anime && <Badge>日漫</Badge>}
                        </div>
                        {pct !== null && (
                          <div className="flex items-center gap-2">
                            <Progress value={pct} />
                            <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                              {pct}%
                              {live && live.rate_download > 0
                                ? ` · ${formatBytes(live.rate_download)}/s`
                                : ""}
                            </span>
                          </div>
                        )}
                        <p className="text-xs leading-relaxed text-muted-foreground">
                          {req.note || "尚未执行自动搜种，点击「重新搜种」立即查询索引源。"}
                        </p>
                        <div className="flex flex-wrap gap-2 pt-1">
                          <Button
                            size="sm"
                            variant="secondary"
                            className="rounded-lg"
                            disabled={
                              req.status === "searching" ||
                              retryRequestMutation.isPending
                            }
                            onClick={() => retryRequestMutation.mutate(req.id)}
                          >
                            <RefreshCw data-icon="inline-start" />
                            重新搜种
                          </Button>
                          <Button
                            size="sm"
                            variant="outline"
                            className="rounded-lg"
                            onClick={() =>
                              openManualSearch(
                                media?.original_title || title,
                                req.media_id
                              )
                            }
                          >
                            <Search data-icon="inline-start" />
                            手动挑种
                          </Button>
                          <Button
                            size="icon-sm"
                            variant="ghost"
                            className="rounded-lg"
                            aria-label="删除请求"
                            disabled={deleteRequestMutation.isPending}
                            onClick={() => deleteRequestMutation.mutate(req.id)}
                          >
                            <Trash2 />
                          </Button>
                        </div>
                      </div>
                    )
                  })}
                </div>

                {/* Desktop Table (>= md) */}
                <div className="hidden md:block">
                  <Table>
                    <TableHeader>
                      <TableRow>
                        <TableHead>片名</TableHead>
                        <TableHead>类型</TableHead>
                        <TableHead>状态与进度</TableHead>
                        <TableHead>详细说明</TableHead>
                        <TableHead className="text-right">操作</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {filteredRequests.map((req) => {
                        const media = mediaById.get(req.media_id)
                        const title = media?.title ?? `Media #${req.media_id}`
                        const linkedTask = taskByMediaId.get(req.media_id)
                        const live = linkedTask
                          ? liveByHash.get(linkedTask.torrent_hash.toLowerCase())
                          : undefined
                        const pct = linkedTask
                          ? Math.round(
                              (live ? live.percent_done : linkedTask.progress) * 100
                            )
                          : null

                        return (
                          <TableRow key={req.id}>
                            <TableCell className="font-medium">
                              <div className="flex items-center gap-2.5">
                                {media && (
                                  <button
                                    type="button"
                                    className="aspect-[2/3] w-9 shrink-0 overflow-hidden rounded-md border border-border/70 bg-muted"
                                    onClick={() => navigate(`/library?detail=${media.id}`)}
                                  >
                                    <MediaPosterImage media={media} />
                                  </button>
                                )}
                                <button
                                  type="button"
                                  className="truncate text-left hover:text-primary hover:underline"
                                  onClick={() =>
                                    media && navigate(`/library?detail=${media.id}`)
                                  }
                                >
                                  {title}
                                </button>
                              </div>
                            </TableCell>
                            <TableCell>
                              <div className="flex gap-1">
                                <Badge variant="secondary">
                                  {media?.media_type === "movie" ? "电影" : "剧集"}
                                </Badge>
                                {media?.is_anime && <Badge>日漫</Badge>}
                              </div>
                            </TableCell>
                            <TableCell className="w-48">
                              <div className="flex flex-col gap-1.5">
                                <div>{requestStatusBadge(req.status)}</div>
                                {pct !== null && (
                                  <div className="flex items-center gap-2">
                                    <Progress value={pct} />
                                    <span className="shrink-0 text-[11px] text-muted-foreground tabular-nums">
                                      {pct}%
                                    </span>
                                  </div>
                                )}
                              </div>
                            </TableCell>
                            <TableCell className="max-w-md whitespace-normal text-xs text-muted-foreground">
                              {req.note || "旧记录尚未自动搜种，请点击右侧「重新搜种」。"}
                            </TableCell>
                            <TableCell className="text-right">
                              <div className="flex justify-end gap-1.5">
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  className="rounded-lg"
                                  disabled={
                                    req.status === "searching" ||
                                    retryRequestMutation.isPending
                                  }
                                  onClick={() => retryRequestMutation.mutate(req.id)}
                                >
                                  <RefreshCw data-icon="inline-start" />
                                  重新搜种
                                </Button>
                                <Button
                                  size="sm"
                                  variant="outline"
                                  className="rounded-lg"
                                  onClick={() =>
                                    openManualSearch(
                                      media?.original_title || title,
                                      req.media_id
                                    )
                                  }
                                >
                                  <Search data-icon="inline-start" />
                                  手动挑种
                                </Button>
                                <Button
                                  size="icon-sm"
                                  variant="ghost"
                                  className="rounded-lg"
                                  aria-label="删除请求"
                                  title="删除该请求记录"
                                  disabled={deleteRequestMutation.isPending}
                                  onClick={() => deleteRequestMutation.mutate(req.id)}
                                >
                                  <Trash2 />
                                </Button>
                              </div>
                            </TableCell>
                          </TableRow>
                        )
                      })}
                    </TableBody>
                  </Table>
                </div>
              </>
            ) : (
              <Empty>
                <EmptyHeader>
                  <EmptyTitle>暂无请求</EmptyTitle>
                  <EmptyDescription>
                    在「发现影视」点击任意海报即可一键求片自动搜种，或切换到「聚合搜种」手动找资源。
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )}
          </CardContent>
        </Card>
      </TabsContent>

      {/* Tab 2: Active Transmission Downloads */}
      <TabsContent value="active" className="mt-0 flex flex-col gap-4">
        {downloadsQuery.data?.transmission_error && (
          <Alert variant="destructive" className="rounded-2xl">
            <AlertTitle>Transmission 连接异常</AlertTitle>
            <AlertDescription>
              {downloadsQuery.data.transmission_error}
            </AlertDescription>
          </Alert>
        )}

        <Card>
          <BentoCardHeader
            icon={Download}
            iconTone="bg-chart-1/15 text-chart-1"
            title={`Jellint 发起的下载任务 (${jellintTasks.length})`}
            description="默认仅显示由 Jellint 请求或推送的任务，下完后自动硬链接重命名入库。"
            action={
              <div className="flex items-center gap-2 text-xs text-muted-foreground">
                <span>显示外部种子 ({liveTorrents.length})</span>
                <Switch checked={showExternal} onCheckedChange={setShowExternal} />
              </div>
            }
          />
          <CardContent>
            {jellintTasks.length > 0 ? (
              <>
                {/* Mobile Cards (< md) */}
                <div className="flex flex-col gap-3 md:hidden">
                  {jellintTasks.map((dt) => {
                    const live = liveByHash.get(dt.torrent_hash.toLowerCase())
                    const pct = Math.round(
                      (live ? live.percent_done : dt.progress) * 100
                    )
                    const stateLabel =
                      dt.state === "organized"
                        ? "已入库"
                        : dt.state === "needs_review"
                          ? "待核查"
                          : dt.state === "downloading"
                            ? "下载中"
                            : dt.state === "completed"
                              ? "已下完"
                              : dt.state
                    const stateVariant =
                      dt.state === "organized"
                        ? "default"
                        : dt.state === "needs_review"
                          ? "destructive"
                          : "outline"
                    const canOrganize =
                      dt.state !== "organized" &&
                      (live ? live.is_finished : pct >= 100)
                    return (
                      <div
                        key={dt.id}
                        className="flex flex-col gap-2 rounded-xl border border-border/70 bg-background/45 p-3"
                      >
                        <span className="truncate text-sm font-medium">
                          {dt.raw_title}
                        </span>
                        <div className="flex flex-wrap gap-1">
                          <Badge variant={stateVariant}>{stateLabel}</Badge>
                          {live && <Badge variant="secondary">{live.status}</Badge>}
                        </div>
                        <div className="flex items-center gap-2">
                          <Progress value={pct} />
                          <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                            {pct}%
                          </span>
                        </div>
                        <span className="text-xs text-muted-foreground tabular-nums">
                          {live
                            ? `${formatBytes(live.total_size)} · ${formatBytes(live.rate_download)}/s`
                            : "-"}
                        </span>
                        {dt.error_message && (
                          <span className="break-all text-xs text-destructive">
                            {dt.error_message}
                          </span>
                        )}
                        {canOrganize && (
                          <Button
                            size="sm"
                            variant="secondary"
                            className="w-fit rounded-lg"
                            disabled={retryOrganizeMutation.isPending}
                            onClick={() => retryOrganizeMutation.mutate(dt.id)}
                          >
                            <FolderSync data-icon="inline-start" />
                            {organizingId === dt.id ? "整理中..." : "重新整理入库"}
                          </Button>
                        )}
                      </div>
                    )
                  })}
                </div>

                {/* Desktop Table (>= md) */}
                <div className="hidden md:block">
                  <Table>
                    <TableHeader>
                      <TableRow>
                        <TableHead>名称与路径</TableHead>
                        <TableHead>状态</TableHead>
                        <TableHead>进度</TableHead>
                        <TableHead>体积 / 速度</TableHead>
                        <TableHead className="text-right">操作</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {jellintTasks.map((dt) => {
                        const live = liveByHash.get(dt.torrent_hash.toLowerCase())
                        const pct = Math.round(
                          (live ? live.percent_done : dt.progress) * 100
                        )
                        const stateLabel =
                          dt.state === "organized"
                            ? "已入库"
                            : dt.state === "needs_review"
                              ? "待核查"
                              : dt.state === "downloading"
                                ? "下载中"
                                : dt.state === "completed"
                                  ? "已下完"
                                  : dt.state
                        const stateVariant =
                          dt.state === "organized"
                            ? "default"
                            : dt.state === "needs_review"
                              ? "destructive"
                              : "outline"
                        const canOrganize =
                          dt.state !== "organized" &&
                          (live ? live.is_finished : pct >= 100)
                        return (
                          <TableRow key={dt.id}>
                            <TableCell className="max-w-md">
                              <div className="flex flex-col gap-1">
                                <span className="truncate font-medium">
                                  {dt.raw_title}
                                </span>
                                {live?.download_dir && (
                                  <span className="truncate font-mono text-[11px] text-muted-foreground">
                                    {live.download_dir}
                                  </span>
                                )}
                                {dt.error_message && (
                                  <span className="whitespace-normal break-all text-xs text-destructive">
                                    {dt.error_message}
                                  </span>
                                )}
                              </div>
                            </TableCell>
                            <TableCell>
                              <div className="flex flex-wrap gap-1">
                                <Badge variant={stateVariant}>{stateLabel}</Badge>
                                {live && (
                                  <Badge variant="secondary">{live.status}</Badge>
                                )}
                              </div>
                            </TableCell>
                            <TableCell className="w-40">
                              <div className="flex items-center gap-2">
                                <Progress value={pct} />
                                <span className="text-xs text-muted-foreground tabular-nums">
                                  {pct}%
                                </span>
                              </div>
                            </TableCell>
                            <TableCell className="text-muted-foreground tabular-nums">
                              {live
                                ? `${formatBytes(live.total_size)} · ${formatBytes(live.rate_download)}/s`
                                : "-"}
                            </TableCell>
                            <TableCell className="text-right">
                              {canOrganize && (
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  className="rounded-lg"
                                  disabled={retryOrganizeMutation.isPending}
                                  onClick={() => retryOrganizeMutation.mutate(dt.id)}
                                >
                                  <FolderSync data-icon="inline-start" />
                                  {organizingId === dt.id ? "整理中..." : "重新整理入库"}
                                </Button>
                              )}
                            </TableCell>
                          </TableRow>
                        )
                      })}
                    </TableBody>
                  </Table>
                </div>
              </>
            ) : (
              <Empty>
                <EmptyHeader>
                  <EmptyTitle>暂无通过 Jellint 发起的下载任务</EmptyTitle>
                  <EmptyDescription>
                    可在「请求队列」自动推种或切换到「聚合搜种」手动推送；如需查看 Transmission 原有保种，打开右上角开关即可。
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )}
          </CardContent>
        </Card>

        {showExternal && liveTorrents.length > 0 && (
          <Card>
            <BentoCardHeader
              icon={Server}
              iconTone="bg-chart-6/15 text-chart-6"
              title={`Transmission 全部外部种子 (${liveTorrents.length})`}
              description="包含非 Jellint 发起的原有保种任务。"
            />
            <CardContent>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>名称</TableHead>
                    <TableHead>状态</TableHead>
                    <TableHead>进度</TableHead>
                    <TableHead>体积</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {liveTorrents.map((t) => (
                    <TableRow key={t.hash}>
                      <TableCell className="max-w-md truncate font-medium">
                        {t.name}
                      </TableCell>
                      <TableCell>
                        <Badge variant="secondary">{t.status}</Badge>
                      </TableCell>
                      <TableCell className="w-44">
                        <div className="flex items-center gap-2">
                          <Progress value={Math.round(t.percent_done * 100)} />
                          <span className="text-xs text-muted-foreground tabular-nums">
                            {Math.round(t.percent_done * 100)}%
                          </span>
                        </div>
                      </TableCell>
                      <TableCell className="tabular-nums">
                        {formatBytes(t.total_size)}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </CardContent>
          </Card>
        )}
      </TabsContent>

      {/* Tab 3: Aggregated Torrent Search */}
      <TabsContent value="search" className="mt-0 flex flex-col gap-4">
        {linkedMedia && (
          <div className="flex items-center justify-between gap-2 rounded-xl border border-primary/30 bg-primary/10 px-3.5 py-2 text-xs">
            <span className="truncate font-medium text-foreground">
              当前挑种目标：《{linkedMedia.title}》
              {linkedMedia.year ? ` (${linkedMedia.year})` : ""}
              ，推送下载后将自动关联并硬链入库
            </span>
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label="取消关联目标影片"
              onClick={() => setLinkedMediaId(undefined)}
            >
              <X />
            </Button>
          </div>
        )}

        <form onSubmit={handleSearch} className="flex gap-2">
          <Input
            placeholder="输入片名、番剧名或关键词（如 Frieren / 芙莉莲 / Dune 2024）..."
            value={queryInput}
            onChange={(e) => setQueryInput(e.target.value)}
            className="rounded-xl bg-card/85"
          />
          <Button
            type="submit"
            disabled={releaseSearchQuery.isFetching}
            className="rounded-xl px-4"
          >
            <Search data-icon="inline-start" />
            {releaseSearchQuery.isFetching ? "搜索中..." : "搜种"}
          </Button>
        </form>

        <Card>
          <BentoCardHeader
            icon={Search}
            iconTone="bg-chart-3/15 text-chart-3"
            title="搜索结果（按规则自动打分排序）"
            description="自动识别分辨率、编码、字幕组、语言标签与集数。"
          />
          <CardContent>
            {releaseSearchQuery.data && releaseSearchQuery.data.length > 0 ? (
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>分数</TableHead>
                    <TableHead>标题与解析标签</TableHead>
                    <TableHead>来源</TableHead>
                    <TableHead>体积 / 做种</TableHead>
                    <TableHead className="text-right">操作</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {releaseSearchQuery.data.map((item, idx) => (
                    <TableRow key={`${item.indexer_id}-${idx}`}>
                      <TableCell>
                        <Badge
                          variant={item.score >= 50 ? "default" : "secondary"}
                          className="tabular-nums"
                        >
                          {item.score}
                        </Badge>
                      </TableCell>
                      <TableCell className="max-w-xl">
                        <div className="flex flex-col gap-1">
                          <span className="truncate font-medium">{item.title}</span>
                          <div className="flex flex-wrap gap-1">
                            {item.parsed.release_group && (
                              <Badge variant="outline">
                                {item.parsed.release_group}
                              </Badge>
                            )}
                            {item.parsed.resolution && (
                              <Badge variant="secondary">
                                {item.parsed.resolution}
                              </Badge>
                            )}
                            {item.parsed.video_codec && (
                              <Badge variant="secondary">
                                {item.parsed.video_codec}
                              </Badge>
                            )}
                            {item.parsed.episode !== null && (
                              <Badge variant="secondary">
                                {item.parsed.season !== null
                                  ? `S${String(item.parsed.season).padStart(2, "0")}E${String(item.parsed.episode).padStart(2, "0")}`
                                  : `EP${String(item.parsed.episode).padStart(2, "0")}`}
                              </Badge>
                            )}
                            {item.parsed.languages.map((lang) => (
                              <Badge key={lang} variant="outline">
                                {lang}
                              </Badge>
                            ))}
                          </div>
                        </div>
                      </TableCell>
                      <TableCell>{item.indexer_name}</TableCell>
                      <TableCell className="text-muted-foreground tabular-nums">
                        {formatBytes(item.size_bytes)} · S:{item.seeders ?? "-"}
                      </TableCell>
                      <TableCell className="text-right">
                        <Button
                          size="sm"
                          className="rounded-lg"
                          disabled={grabMutation.isPending}
                          onClick={() => grabMutation.mutate(item)}
                        >
                          <Download data-icon="inline-start" />
                          下载
                        </Button>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            ) : (
              <Empty>
                <EmptyHeader>
                  <EmptyTitle>暂无搜索结果</EmptyTitle>
                  <EmptyDescription>
                    输入片名关键词开始聚合搜种；如尚未添加索引源，请先前往「设置 → 索引源」配置 Prowlarr / Jackett 或番剧 RSS。
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )}
          </CardContent>
        </Card>
      </TabsContent>
    </Tabs>
  )
}
