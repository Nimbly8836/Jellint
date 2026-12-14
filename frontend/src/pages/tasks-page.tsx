import { useEffect, useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Link, useSearchParams } from "react-router-dom"
import {
  Activity,
  Bot,
  ChevronDown,
  ChevronRight,
  Clock,
  Download,
  HelpCircle,
  RefreshCw,
  RotateCcw,
  Server,
  Sparkles,
  Square,
  Subtitles,
  Trash2,
} from "lucide-react"

import { BentoCardHeader, KpiStrip, PageHeader } from "@/components/page-chrome"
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

type TasksTab = "all" | "llm" | "subtitles" | "downloads"
type JobKindFilter = "all" | "llm" | "subtitle" | "download" | "organize" | "sync"

function isLlmTranslateJob(job: ActivityJob): boolean {
  return (
    job.kind === "llm" ||
    job.title.startsWith("LLM 双语翻译") ||
    job.title.startsWith("LLM 英文兜底翻译") ||
    job.title.startsWith("LLM 翻译")
  )
}

function parseTasksTab(raw: string | null): TasksTab {
  if (raw === "llm" || raw === "subtitles" || raw === "downloads") return raw
  return "all"
}

function jobKindLabel(job: ActivityJob) {
  if (isLlmTranslateJob(job)) {
    return (
      <Badge className="bg-chart-3/15 text-chart-3">LLM 翻译</Badge>
    )
  }
  switch (job.kind) {
    case "subtitle":
      return <Badge variant="secondary">字幕</Badge>
    case "download":
      return <Badge variant="secondary">下载</Badge>
    case "organize":
      return <Badge variant="secondary">整理</Badge>
    case "sync":
      return <Badge variant="outline">同步</Badge>
    default:
      return <Badge variant="outline">{job.kind}</Badge>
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
    <div className="flex flex-col gap-2 rounded-xl border border-border/70 bg-background/45 p-3 transition-colors hover:border-border">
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
          {jobKindLabel(job)}
          <span className="truncate text-sm font-medium">{job.title}</span>
          {jobStatusBadge(job.status)}
        </div>
        <div
          className="flex items-center gap-1.5"
          onClick={(e) => e.stopPropagation()}
        >
          <span className="hidden text-xs text-muted-foreground tabular-nums sm:inline">
            {job.updated_at}
          </span>
          {job.status === "running" && (
            <Button
              size="sm"
              variant="outline"
              className="rounded-lg"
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
              className="rounded-lg"
              disabled={busy}
              onClick={onRetry}
            >
              <RotateCcw data-icon="inline-start" />
              重试
            </Button>
          )}
          <Button
            size="icon-sm"
            variant="ghost"
            disabled={busy}
            aria-label="删除任务"
            onClick={onDelete}
          >
            <Trash2 />
          </Button>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2 sm:gap-3 sm:pl-6">
        <Progress value={pct} className="w-28 sm:max-w-xs sm:flex-1" />
        <span className="text-xs font-medium tabular-nums">{pct}%</span>
        <span className="min-w-0 flex-1 truncate text-xs text-muted-foreground">
          {job.error_message || job.summary || "等待执行..."}
        </span>
      </div>

      {expanded && (
        <ScrollArea className="mt-1 max-h-56 rounded-xl border border-border/70 bg-muted/40 p-2.5 sm:ml-6">
          <pre className="whitespace-pre-wrap break-all font-mono text-xs leading-relaxed text-foreground">
            {job.logs || "(暂无详细日志)"}
          </pre>
        </ScrollArea>
      )}
    </div>
  )
}

export function TasksPage() {
  const [params, setParams] = useSearchParams()
  const urlTab = params.get("tab")
  const [activeTab, setActiveTab] = useState<TasksTab>(() => parseTasksTab(urlTab))
  const [kindFilter, setKindFilter] = useState<JobKindFilter>("all")
  const [showExternalTorrents, setShowExternalTorrents] = useState(false)
  const [expandedIds, setExpandedIds] = useState<Record<number, boolean>>({})
  const [busyJobId, setBusyJobId] = useState<number | null>(null)
  const [notice, setNotice] = useState<{ ok: boolean; text: string } | null>(null)
  const queryClient = useQueryClient()

  useEffect(() => {
    if (urlTab === "all" || urlTab === "llm" || urlTab === "subtitles" || urlTab === "downloads") {
      setActiveTab(urlTab)
    }
  }, [urlTab])

  function handleTabChange(next: string) {
    const resolved = parseTasksTab(next)
    setActiveTab(resolved)
    const nextParams = new URLSearchParams(params)
    if (resolved === "all") {
      nextParams.delete("tab")
    } else {
      nextParams.set("tab", resolved)
    }
    setParams(nextParams, { replace: true })
  }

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
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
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
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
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
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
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
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setNotice({ ok: true, text: res.message })
    },
    onError: (err) => setNotice({ ok: false, text: `重试任务失败：${err.message}` }),
    onSettled: () => setBusyJobId(null),
  })

  const autopilotMutation = useMutation({
    mutationFn: api.runAutopilot,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setNotice({ ok: true, text: res.message })
    },
    onError: (err) => setNotice({ ok: false, text: `启动全自动巡检失败：${err.message}` }),
  })

  const autoGrabMutation = useMutation({
    mutationFn: () => api.autoGrabSubtitles({ limit: 15, background: true }),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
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

  const llmJobs = useMemo(() => jobs.filter(isLlmTranslateJob), [jobs])
  const llmRunningCount = useMemo(
    () => llmJobs.filter((j) => j.status === "running").length,
    [llmJobs]
  )
  const subtitleJobs = useMemo(
    () => jobs.filter((j) => j.kind === "subtitle" && !isLlmTranslateJob(j)),
    [jobs]
  )
  const runningJobs = useMemo(() => jobs.filter((j) => j.status === "running"), [jobs])
  const filteredJobs = useMemo(() => {
    if (kindFilter === "all") return jobs
    if (kindFilter === "llm") return llmJobs
    if (kindFilter === "subtitle") return subtitleJobs
    return jobs.filter((j) => j.kind === kindFilter)
  }, [jobs, kindFilter, llmJobs, subtitleJobs])

  function isJobExpanded(job: ActivityJob) {
    return Boolean(expandedIds[job.id])
  }

  function toggleJob(id: number, current: boolean) {
    setExpandedIds((prev) => ({ ...prev, [id]: !current }))
  }

  const kpis = useMemo(
    () => [
      {
        label: "正在运行",
        value: String(runningJobs.length),
        icon: Clock,
        tone: "bg-primary/15 text-primary",
        active: activeTab === "all",
        onClick: () => handleTabChange("all"),
      },
      {
        label: "LLM 翻译",
        value: String(llmJobs.length),
        icon: Sparkles,
        tone: "bg-chart-3/15 text-chart-3",
        active: activeTab === "llm",
        onClick: () => handleTabChange("llm"),
      },
      {
        label: "字幕抓取",
        value: String(subtitleJobs.length),
        icon: Subtitles,
        tone: "bg-chart-5/15 text-chart-5",
        active: activeTab === "subtitles",
        onClick: () => handleTabChange("subtitles"),
      },
      {
        label: "Jellint 下载",
        value: String(downloadTasks.length),
        icon: Download,
        tone: "bg-chart-1/15 text-chart-1",
        active: activeTab === "downloads",
        onClick: () => handleTabChange("downloads"),
      },
    ],
    [runningJobs.length, llmJobs.length, subtitleJobs.length, downloadTasks.length, activeTab]
  )

  return (
    <Tabs value={activeTab} onValueChange={handleTabChange} className="flex flex-col gap-5">
      <PageHeader
        icon={Activity}
        iconTone="bg-primary/15 text-primary ring-primary/30"
        eyebrow="后台作业"
        title="任务中心"
        description="实时追踪后台运行中的任务流、LLM 双语翻译进度、逐行执行日志与下载硬链接入库状态。"
        actions={
          <>
            <Button
              size="sm"
              className="rounded-xl"
              disabled={autopilotMutation.isPending}
              onClick={() => autopilotMutation.mutate()}
            >
              <Bot data-icon="inline-start" />
              {autopilotMutation.isPending ? "启动中..." : "全自动巡检"}
            </Button>
            <Button
              size="sm"
              variant="outline"
              className="rounded-xl bg-card/80 backdrop-blur-sm"
              disabled={autoGrabMutation.isPending}
              onClick={() => autoGrabMutation.mutate()}
            >
              <Subtitles data-icon="inline-start" />
              {autoGrabMutation.isPending ? "启动中..." : "补全缺失字幕"}
            </Button>
            <Button
              size="sm"
              variant="outline"
              className="rounded-xl bg-card/80 backdrop-blur-sm"
              render={<Link to="/guide#tasks" />}
            >
              <HelpCircle data-icon="inline-start" />
              任务说明
            </Button>
            <Button
              size="sm"
              variant="outline"
              className="rounded-xl bg-card/80 backdrop-blur-sm"
              disabled={clearMutation.isPending || jobs.length === 0}
              onClick={() => clearMutation.mutate()}
            >
              <Trash2 data-icon="inline-start" />
              清理历史
            </Button>
            <Button
              size="sm"
              variant="secondary"
              className="rounded-xl"
              onClick={() => tasksQuery.refetch()}
            >
              <RefreshCw data-icon="inline-start" />
              刷新
            </Button>
          </>
        }
      />

      {notice && (
        <Alert variant={notice.ok ? "default" : "destructive"} className="rounded-2xl">
          <Activity className="size-4" />
          <AlertTitle>{notice.ok ? "任务提示" : "执行失败"}</AlertTitle>
          <AlertDescription>{notice.text}</AlertDescription>
        </Alert>
      )}

      {data?.transmission_error && (
        <Alert variant="destructive" className="rounded-2xl">
          <AlertTitle>Transmission 队列拉取异常</AlertTitle>
          <AlertDescription>
            {data.transmission_error} — 请到「设置 → Transmission」检查地址、账号和密码是否已保存。
          </AlertDescription>
        </Alert>
      )}

      <KpiStrip items={kpis} />

      <div className="overflow-x-auto pb-0.5">
        <TabsList>
          <TabsTrigger value="all">全部任务 ({jobs.length})</TabsTrigger>
          <TabsTrigger value="llm">
            LLM 翻译 ({llmJobs.length})
          </TabsTrigger>
          <TabsTrigger value="subtitles">
            字幕抓取 ({subtitleJobs.length})
          </TabsTrigger>
          <TabsTrigger value="downloads">
            下载 ({downloadTasks.length})
          </TabsTrigger>
        </TabsList>
      </div>

      <TabsContent value="all" className="mt-0 flex flex-col gap-4">
        <div className="flex flex-wrap gap-1.5">
          {(
            [
              ["all", `全部 (${jobs.length})`],
              ["llm", `LLM 翻译 (${llmJobs.length})`],
              ["subtitle", `字幕抓取 (${subtitleJobs.length})`],
              ["download", "下载"],
              ["organize", "整理"],
              ["sync", "同步"],
            ] as const
          ).map(([k, label]) => (
            <Button
              key={k}
              size="sm"
              className="rounded-xl"
              variant={kindFilter === k ? "default" : "outline"}
              onClick={() => setKindFilter(k)}
            >
              {label}
            </Button>
          ))}
        </div>

        <Card>
          <BentoCardHeader
            icon={Activity}
            iconTone="bg-primary/15 text-primary"
            title="实时任务进度与执行日志"
            description="默认收起详情以保持页面整洁，点击任意任务卡片可展开查看完整逐行日志（运行中每 2 秒自动刷新）。"
          />
          <CardContent className="flex flex-col gap-2.5">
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
                    点击右上角「全自动巡检」或「抓缺失字幕」，即可实时查看每一步在干什么。
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )}
          </CardContent>
        </Card>
      </TabsContent>

      <TabsContent value="llm" className="mt-0 flex flex-col gap-4">
        <Card>
          <BentoCardHeader
            icon={Sparkles}
            iconTone="bg-chart-3/15 text-chart-3"
            title={`LLM 双语翻译任务 (${llmJobs.length})`}
            description="单独展示单部/整季 LLM 双语翻译与自动兜底翻译队列；支持断点缓存续翻，点击卡片可展开逐批翻译日志。"
            action={
              llmRunningCount > 0 ? (
                <Badge className="bg-chart-3/15 text-chart-3 tabular-nums">
                  正在翻译 {llmRunningCount} 项
                </Badge>
              ) : null
            }
          />
          <CardContent className="flex flex-col gap-2.5">
            {llmJobs.length > 0 ? (
              llmJobs.map((job) => {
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
                  <EmptyTitle>暂无 LLM 翻译任务</EmptyTitle>
                  <EmptyDescription>
                    在媒体库点击「自动补全缺失字幕」（缺源自动触发兜底）或在单部影片中点击「LLM 双语翻译」，任务进度会独立显示在这里。
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )}
          </CardContent>
        </Card>
      </TabsContent>

      <TabsContent value="downloads" className="mt-0 flex flex-col gap-4">
        <Card>
          <BentoCardHeader
            icon={Download}
            iconTone="bg-chart-1/15 text-chart-1"
            title={`Jellint 请求的下载任务 (${downloadTasks.length})`}
            description="仅展示你在 Jellint 中发起的下载，实时合并 Transmission 的下载进度、速率与后续硬链接整理状态。"
            action={
              <div className="flex items-center gap-2 text-xs text-muted-foreground">
                <span>显示外部种子 ({liveTorrents.length})</span>
                <Switch
                  checked={showExternalTorrents}
                  onCheckedChange={setShowExternalTorrents}
                />
              </div>
            }
          />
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
                            <span className="text-xs text-muted-foreground tabular-nums">
                              {pct}%
                            </span>
                          </div>
                        </TableCell>
                        <TableCell className="text-xs text-muted-foreground tabular-nums">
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
                    前往「发现影视」或「请求与下载」推送新种子后，任务和实时进度会集中显示在这里。
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )}
          </CardContent>
        </Card>

        {showExternalTorrents && (
          <Card>
            <BentoCardHeader
              icon={Server}
              iconTone="bg-chart-6/15 text-chart-6"
              title={`Transmission 全部外部种子 (${liveTorrents.length})`}
              description="包含不是通过 Jellint 发起的原有做种/下载任务。"
            />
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
                          <span className="text-xs text-muted-foreground tabular-nums">
                            {Math.round(t.percent_done * 100)}%
                          </span>
                        </div>
                      </TableCell>
                      <TableCell className="tabular-nums">
                        {formatBytes(t.total_size)}
                      </TableCell>
                      <TableCell className="text-xs text-muted-foreground tabular-nums">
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

      <TabsContent value="subtitles" className="mt-0">
        <Card>
          <BentoCardHeader
            icon={Subtitles}
            iconTone="bg-chart-5/15 text-chart-5"
            title={`字幕抓取任务实时进度与日志 (${subtitleJobs.length})`}
            description="展示在线字幕搜索、验轴校验与落盘日志；LLM 翻译任务已独立归类至「LLM 翻译」页签。"
          />
          <CardContent className="flex flex-col gap-2.5">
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
                    点右上角「抓缺失字幕」，或在「媒体库与字幕」中下载/翻译字幕即可看到实时日志。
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
