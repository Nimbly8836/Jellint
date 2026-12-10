import { useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  Activity,
  Bot,
  ChevronDown,
  ChevronRight,
  Download,
  RefreshCw,
  RotateCcw,
  Square,
  Subtitles,
  Trash2,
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
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@/components/ui/empty"
import { Progress } from "@/components/ui/progress"
import { ScrollArea } from "@/components/ui/scroll-area"
import { Switch } from "@/components/ui/switch"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { api, formatBytes, type ActivityJob } from "@/lib/api"

type JobKindFilter = "all" | "subtitle" | "download" | "organize" | "sync"

function jobKindLabel(kind: string) {
  switch (kind) {
    case "subtitle":
      return <Badge variant="secondary">字幕</Badge>
    case "download":
      return <Badge variant="secondary">下载</Badge>
    case "organize":
      return <Badge variant="secondary">整理</Badge>
    case "sync":
      return <Badge variant="outline">同步</Badge>
    default:
      return <Badge variant="outline">{kind}</Badge>
  }
}

function jobStatusBadge(status: string) {
  switch (status) {
    case "running":
      return <Badge variant="default">进行中</Badge>
    case "completed":
      return <Badge variant="secondary">已完成</Badge>
    case "failed":
      return <Badge variant="destructive">失败</Badge>
    case "cancelled":
      return <Badge variant="outline">已取消</Badge>
    default:
      return <Badge variant="outline">{status}</Badge>
  }
}

function JobLogCard({
  job,
  expanded,
  busy,
  onToggle,
  onCancel,
  onRetry,
  onDelete,
}: {
  job: ActivityJob
  expanded: boolean
  busy: boolean
  onToggle: () => void
  onCancel: () => void
  onRetry: () => void
  onDelete: () => void
}) {
  const pct = Math.round((job.progress ?? 0) * 100)
  const canRetry = job.status === "failed" || job.status === "cancelled"
  return (
    <div className="flex flex-col gap-2 rounded-lg border p-3">
      <div
        className="flex cursor-pointer flex-wrap items-center justify-between gap-2"
        onClick={onToggle}
      >
        <div className="flex min-w-0 items-center gap-2">
          {expanded ? (
            <ChevronDown className="size-4 shrink-0 text-muted-foreground" />
          ) : (
            <ChevronRight className="size-4 shrink-0 text-muted-foreground" />
          )}
          {jobKindLabel(job.kind)}
          <span className="truncate text-sm font-medium">{job.title}</span>
          {jobStatusBadge(job.status)}
        </div>
        <div
          className="flex items-center gap-1.5"
          onClick={(e) => e.stopPropagation()}
        >
          <span className="hidden text-xs text-muted-foreground sm:inline">
            {job.updated_at}
          </span>
          {job.status === "running" && (
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={onCancel}
            >
              <Square data-icon="inline-start" />
              取消
            </Button>
          )}
          {canRetry && (
            <Button
              size="sm"
              variant="secondary"
              disabled={busy}
              onClick={onRetry}
            >
              <RotateCcw data-icon="inline-start" />
              重试
            </Button>
          )}
          <Button
            size="sm"
            variant="ghost"
            disabled={busy}
            aria-label="删除任务"
            onClick={onDelete}
          >
            <Trash2 className="size-3.5 text-muted-foreground" />
          </Button>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2 sm:gap-3 sm:pl-6">
        <Progress value={pct} className="w-28 sm:max-w-xs sm:flex-1" />
        <span className="text-xs font-medium">{pct}%</span>
        <span className="min-w-0 flex-1 truncate text-xs text-muted-foreground">
          {job.error_message || job.summary || "等待执行..."}
        </span>
      </div>

      {expanded && (
        <ScrollArea className="mt-1 max-h-56 rounded-md border bg-muted/40 p-2.5 sm:ml-6">
          <pre className="whitespace-pre-wrap break-all font-mono text-xs leading-relaxed text-foreground">
            {job.logs || "(暂无详细日志)"}
          </pre>
        </ScrollArea>
      )}
    </div>
  )
}

export function TasksPage() {
  const [kindFilter, setKindFilter] = useState<JobKindFilter>("all")
  const [showExternalTorrents, setShowExternalTorrents] = useState(false)
  const [expandedIds, setExpandedIds] = useState<Record<number, boolean>>({})
  const [busyJobId, setBusyJobId] = useState<number | null>(null)
  const [notice, setNotice] = useState<{ ok: boolean; text: string } | null>(null)
  const queryClient = useQueryClient()

  const tasksQuery = useQuery({
    queryKey: ["tasks"],
    queryFn: api.getTasks,
    refetchInterval: (query) => {
      const hasRunning = query.state.data?.jobs.some((j) => j.status === "running")
      return hasRunning ? 2_000 : 5_000
    },
  })

  const clearMutation = useMutation({
    mutationFn: api.clearFinishedJobs,
    onSuccess: (count) => {
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      setNotice({ ok: true, text: `已清理 ${count} 条已完成/失败的任务历史记录。` })
    },
  })

  const cancelJobMutation = useMutation({
    mutationFn: (id: number) => {
      setBusyJobId(id)
      return api.cancelJob(id)
    },
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      queryClient.invalidateQueries({ queryKey: ["tasks-running"] })
      setNotice({ ok: true, text: res.message })
    },
    onError: (err) => setNotice({ ok: false, text: `取消任务失败：${err.message}` }),
    onSettled: () => setBusyJobId(null),
  })

  const deleteJobMutation = useMutation({
    mutationFn: (id: number) => {
      setBusyJobId(id)
      return api.deleteJob(id)
    },
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      queryClient.invalidateQueries({ queryKey: ["tasks-running"] })
      setNotice({ ok: true, text: res.message })
    },
    onError: (err) => setNotice({ ok: false, text: `删除任务失败：${err.message}` }),
    onSettled: () => setBusyJobId(null),
  })

  const retryJobMutation = useMutation({
    mutationFn: (id: number) => {
      setBusyJobId(id)
      return api.retryJob(id)
    },
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      queryClient.invalidateQueries({ queryKey: ["tasks-running"] })
      setNotice({ ok: true, text: res.message })
    },
    onError: (err) => setNotice({ ok: false, text: `重试任务失败：${err.message}` }),
    onSettled: () => setBusyJobId(null),
  })

  const autopilotMutation = useMutation({
    mutationFn: api.runAutopilot,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      setNotice({ ok: true, text: res.message })
    },
    onError: (err) => setNotice({ ok: false, text: `启动全自动巡检失败：${err.message}` }),
  })

  const autoGrabMutation = useMutation({
    mutationFn: () => api.autoGrabSubtitles({ limit: 15, background: true }),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      setNotice({
        ok: true,
        text: `已启动后台自动抓字幕任务（阈值 ≥${res.min_score} 分），点击任务卡片可展开查看详细日志。`,
      })
    },
    onError: (err) => setNotice({ ok: false, text: `启动自动抓字幕失败：${err.message}` }),
  })

  const data = tasksQuery.data
  const liveTorrents = data?.live_torrents ?? []
  const downloadTasks = data?.download_tasks ?? []
  const jobs = data?.jobs ?? []

  const liveByHash = useMemo(
    () => new Map(liveTorrents.map((t) => [t.hash.toLowerCase(), t])),
    [liveTorrents]
  )

  const subtitleJobs = jobs.filter((j) => j.kind === "subtitle")
  const runningJobs = jobs.filter((j) => j.status === "running")
  const filteredJobs =
    kindFilter === "all" ? jobs : jobs.filter((j) => j.kind === kindFilter)

  function isJobExpanded(job: ActivityJob) {
    return Boolean(expandedIds[job.id])
  }

  function toggleJob(id: number, current: boolean) {
    setExpandedIds((prev) => ({ ...prev, [id]: !current }))
  }

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
        <div className="flex flex-col gap-1">
          <h1 className="text-2xl font-semibold tracking-tight">任务中心</h1>
          <p className="text-sm text-muted-foreground">
            实时查看正在干什么：下载页默认仅展示你在 Jellint 中发起的任务；字幕/整理/同步任务自动展开实时进度条和逐行日志。
          </p>
        </div>

        <div className="flex flex-wrap gap-2">
          <Button
            disabled={autopilotMutation.isPending}
            onClick={() => autopilotMutation.mutate()}
          >
            <Bot data-icon="inline-start" />
            {autopilotMutation.isPending ? "启动中..." : "立即运行全自动巡检"}
          </Button>
          <Button
            variant="outline"
            disabled={autoGrabMutation.isPending}
            onClick={() => autoGrabMutation.mutate()}
          >
            <Subtitles data-icon="inline-start" />
            {autoGrabMutation.isPending ? "启动中..." : "仅抓缺失字幕"}
          </Button>
          <Button
            variant="outline"
            disabled={clearMutation.isPending || jobs.length === 0}
            onClick={() => clearMutation.mutate()}
          >
            <Trash2 data-icon="inline-start" />
            清理历史
          </Button>
          <Button variant="secondary" onClick={() => tasksQuery.refetch()}>
            <RefreshCw data-icon="inline-start" />
            刷新
          </Button>
        </div>
      </div>

      {notice && (
        <Alert variant={notice.ok ? "default" : "destructive"}>
          <Activity className="size-4" />
          <AlertTitle>{notice.ok ? "任务提示" : "执行失败"}</AlertTitle>
          <AlertDescription>{notice.text}</AlertDescription>
        </Alert>
      )}

      {data?.transmission_error && (
        <Alert variant="destructive">
          <AlertTitle>Transmission 队列拉取异常</AlertTitle>
          <AlertDescription>
            {data.transmission_error} — 请到「设置 → Transmission」检查地址、账号和密码是否已保存。
          </AlertDescription>
        </Alert>
      )}

      <div className="grid grid-cols-2 gap-4 md:grid-cols-4">
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>正在运行中任务</CardDescription>
            <CardTitle className="text-2xl">{runningJobs.length}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>Jellint 下载任务</CardDescription>
            <CardTitle className="text-2xl">{downloadTasks.length}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>字幕任务记录</CardDescription>
            <CardTitle className="text-2xl">{subtitleJobs.length}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>全部任务日志</CardDescription>
            <CardTitle className="text-2xl">{jobs.length}</CardTitle>
          </CardHeader>
        </Card>
      </div>

      <Tabs defaultValue="all">
        <div className="w-full overflow-x-auto pb-1">
          <TabsList className="w-max">
            <TabsTrigger value="all">
              全部任务流 ({jobs.length})
            </TabsTrigger>
            <TabsTrigger value="downloads">
              下载任务 ({downloadTasks.length})
            </TabsTrigger>
            <TabsTrigger value="subtitles">
              字幕任务 ({subtitleJobs.length})
            </TabsTrigger>
          </TabsList>
        </div>

        <TabsContent value="all" className="flex flex-col gap-4 pt-2">
          <div className="flex flex-wrap gap-1.5">
            {(
              [
                ["all", `全部 (${jobs.length})`],
                ["subtitle", `字幕 (${subtitleJobs.length})`],
                ["download", "下载"],
                ["organize", "整理"],
                ["sync", "同步"],
              ] as const
            ).map(([k, label]) => (
              <Button
                key={k}
                size="sm"
                variant={kindFilter === k ? "default" : "outline"}
                onClick={() => setKindFilter(k)}
              >
                {label}
              </Button>
            ))}
          </div>

          <Card>
            <CardHeader>
              <CardTitle>实时任务进度与执行日志</CardTitle>
              <CardDescription>
                默认收起详情以保持页面整洁，点击任意任务卡片可展开查看完整逐行日志（运行中每 2 秒自动刷新进度）。
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-3">
              {filteredJobs.length > 0 ? (
                filteredJobs.map((job) => {
                  const exp = isJobExpanded(job)
                  return (
                    <JobLogCard
                      key={job.id}
                      job={job}
                      expanded={exp}
                      busy={busyJobId === job.id}
                      onToggle={() => toggleJob(job.id, exp)}
                      onCancel={() => cancelJobMutation.mutate(job.id)}
                      onRetry={() => retryJobMutation.mutate(job.id)}
                      onDelete={() => deleteJobMutation.mutate(job.id)}
                    />
                  )
                })
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>暂无任务记录</EmptyTitle>
                    <EmptyDescription>
                      点击右上角「立即执行自动抓字幕」，或进行同步/整理/下载，即可实时查看每一步在干什么。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="downloads" className="flex flex-col gap-4 pt-2">
          <Card>
            <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
              <div className="flex flex-col gap-1">
                <CardTitle className="flex items-center gap-2">
                  <Download className="size-4" />
                  Jellint 请求的下载任务 ({downloadTasks.length})
                </CardTitle>
                <CardDescription>
                  仅展示你在 Jellint 中发起的下载，实时合并 Transmission 的下载进度、速率与后续硬链接整理状态。
                </CardDescription>
              </div>
              <div className="flex items-center gap-2 text-xs text-muted-foreground">
                <span>显示 Transmission 全部外部种子 ({liveTorrents.length})</span>
                <Switch
                  checked={showExternalTorrents}
                  onCheckedChange={setShowExternalTorrents}
                />
              </div>
            </CardHeader>
            <CardContent>
              {downloadTasks.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>名称</TableHead>
                      <TableHead>Jellint 状态</TableHead>
                      <TableHead>实时进度</TableHead>
                      <TableHead>大小 / 速率</TableHead>
                      <TableHead>错误信息</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {downloadTasks.map((dt) => {
                      const live = liveByHash.get(dt.torrent_hash.toLowerCase())
                      const pct = Math.round(
                        (live ? live.percent_done : dt.progress) * 100
                      )
                      return (
                        <TableRow key={dt.id}>
                          <TableCell className="max-w-md truncate font-medium">
                            {dt.raw_title}
                          </TableCell>
                          <TableCell>
                            <div className="flex gap-1">
                              <Badge variant="outline">{dt.state}</Badge>
                              {live && <Badge variant="secondary">{live.status}</Badge>}
                            </div>
                          </TableCell>
                          <TableCell className="w-44">
                            <div className="flex items-center gap-2">
                              <Progress value={pct} />
                              <span className="text-xs text-muted-foreground">
                                {pct}%
                              </span>
                            </div>
                          </TableCell>
                          <TableCell className="text-xs text-muted-foreground">
                            {live
                              ? `${formatBytes(live.total_size)} · ↓ ${formatBytes(live.rate_download)}/s`
                              : "-"}
                          </TableCell>
                          <TableCell className="text-xs text-muted-foreground">
                            {dt.error_message || "-"}
                          </TableCell>
                        </TableRow>
                      )
                    })}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>暂无通过 Jellint 发起的下载任务</EmptyTitle>
                    <EmptyDescription>
                      前往「发现」或「下载与搜种」推送新种子后，任务和实时进度会集中显示在这里。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>

          {showExternalTorrents && (
            <Card>
              <CardHeader>
                <CardTitle>Transmission 全部外部种子 ({liveTorrents.length})</CardTitle>
                <CardDescription>
                  包含不是通过 Jellint 发起的原有做种/下载任务。
                </CardDescription>
              </CardHeader>
              <CardContent>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>名称</TableHead>
                      <TableHead>状态</TableHead>
                      <TableHead>进度</TableHead>
                      <TableHead>大小</TableHead>
                      <TableHead>速率</TableHead>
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
                        <TableCell className="w-40">
                          <div className="flex items-center gap-2">
                            <Progress value={Math.round(t.percent_done * 100)} />
                            <span className="text-xs text-muted-foreground">
                              {Math.round(t.percent_done * 100)}%
                            </span>
                          </div>
                        </TableCell>
                        <TableCell>{formatBytes(t.total_size)}</TableCell>
                        <TableCell className="text-xs text-muted-foreground">
                          ↓ {formatBytes(t.rate_download)}/s
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </CardContent>
            </Card>
          )}
        </TabsContent>

        <TabsContent value="subtitles" className="pt-2">
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <Subtitles className="size-4" />
                字幕任务实时进度与日志 ({subtitleJobs.length})
              </CardTitle>
              <CardDescription>
                可看到正在搜哪部影片、命中哪个字幕源、多少分、保存到哪条路径或跳过原因。
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-3">
              {subtitleJobs.length > 0 ? (
                subtitleJobs.map((job) => {
                  const exp = isJobExpanded(job)
                  return (
                    <JobLogCard
                      key={job.id}
                      job={job}
                      expanded={exp}
                      busy={busyJobId === job.id}
                      onToggle={() => toggleJob(job.id, exp)}
                      onCancel={() => cancelJobMutation.mutate(job.id)}
                      onRetry={() => retryJobMutation.mutate(job.id)}
                      onDelete={() => deleteJobMutation.mutate(job.id)}
                    />
                  )
                })
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>暂无字幕任务记录</EmptyTitle>
                    <EmptyDescription>
                      点右上角「立即执行自动抓字幕」，或在「媒体库与字幕」中下载/翻译字幕即可看到实时日志。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>
      </Tabs>
    </div>
  )
}
