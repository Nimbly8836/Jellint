import { useEffect, useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Link, useSearchParams } from "react-router-dom"
import {
  Activity,
  BarChart3,
  Bot,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Cpu,
  Download,
  Gauge,
  HelpCircle,
  RefreshCw,
  RotateCcw,
  Server,
  Sparkles,
  Square,
  Subtitles,
  Trash2,
  Zap,
} from "lucide-react"

import {
  BentoCardHeader,
  PageHeader,
  SegmentedFilterBar,
  UnderlineTabsBar,
} from "@/components/page-chrome"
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
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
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
import {
  api,
  formatBytes,
  type ActivityJob,
  type LlmUsageStatsResponse,
} from "@/lib/api"

function formatCompactTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`
  return String(n)
}

function formatLatency(ms: number): string {
  if (ms <= 0) return "-"
  if (ms >= 1000) return `${(ms / 1000).toFixed(1)}s`
  return `${ms}ms`
}

const CHART_VARS = [
  "var(--chart-1)",
  "var(--chart-3)",
  "var(--chart-5)",
  "var(--chart-4)",
  "var(--chart-2)",
  "var(--chart-6)",
] as const

function LlmUsageMonitorCard({
  usage,
  clearing,
  onClear,
}: {
  usage: LlmUsageStatsResponse | undefined
  clearing: boolean
  onClear: () => void
}) {
  const [showRecent, setShowRecent] = useState(false)
  const [hoverIdx, setHoverIdx] = useState<number | null>(null)

  if (!usage) return null

  const todayRate =
    usage.today_calls > 0
      ? Math.round((usage.today_ok / usage.today_calls) * 100)
      : 100
  const readyModels = usage.models.filter(
    (m) => m.configured && m.status === "ready"
  ).length
  const maxModelTokens = Math.max(
    1,
    ...usage.models.map((m) => Math.max(m.total_tokens, m.all_calls))
  )
  const maxHourlyCalls = Math.max(1, ...usage.hourly.map((b) => b.calls))
  const hoveredBucket =
    hoverIdx !== null ? usage.hourly[hoverIdx] ?? null : null

  return (
    <Card>
      <BentoCardHeader
        icon={BarChart3}
        iconTone="bg-chart-3/15 text-chart-3"
        title="LLM 实时用量与模型健康监控"
        description="实时统计所有字幕翻译与灰区审核调用的 Token 消耗、响应耗时、429 限流与各模型健康状态（运行中每 3 秒自动刷新）。"
        action={
          <div className="flex flex-wrap items-center gap-2">
            <Badge variant="outline" className="tabular-nums">
              {usage.routing_strategy === "round_robin"
                ? "轮询分摊"
                : "主备切换"}{" "}
              · {readyModels}/{usage.configured_models} 可用
            </Badge>
            <Button
              size="sm"
              variant="ghost"
              className="rounded-lg"
              render={<Link to="/settings?tab=subtitles" />}
            >
              配置模型池
            </Button>
            {usage.all_calls > 0 && (
              <Button
                size="sm"
                variant="outline"
                className="rounded-lg"
                disabled={clearing}
                onClick={onClear}
              >
                <Trash2 data-icon="inline-start" />
                清空统计
              </Button>
            )}
          </div>
        }
      />
      <CardContent className="flex flex-col gap-4">
        {/* Summary Metrics Row */}
        <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
          <div className="flex items-center gap-3 rounded-xl border border-border/70 bg-background/45 p-3">
            <div className="flex size-9 shrink-0 items-center justify-center rounded-full bg-chart-3/15 text-chart-3">
              <Zap className="size-4" />
            </div>
            <div className="flex min-w-0 flex-col">
              <span className="text-[11px] text-muted-foreground">今日消耗 Tokens</span>
              <span className="text-lg font-semibold tabular-nums">
                {formatCompactTokens(usage.today_total_tokens)}
              </span>
              <span className="truncate text-[11px] text-muted-foreground tabular-nums">
                入 {formatCompactTokens(usage.today_prompt_tokens)} · 出{" "}
                {formatCompactTokens(usage.today_completion_tokens)}
              </span>
            </div>
          </div>

          <div className="flex items-center gap-3 rounded-xl border border-border/70 bg-background/45 p-3">
            <div className="flex size-9 shrink-0 items-center justify-center rounded-full bg-chart-1/15 text-chart-1">
              <Activity className="size-4" />
            </div>
            <div className="flex min-w-0 flex-col">
              <span className="text-[11px] text-muted-foreground">今日调用 / 成功率</span>
              <span className="text-lg font-semibold tabular-nums">
                {usage.today_calls} 次
              </span>
              <span className="truncate text-[11px] text-muted-foreground tabular-nums">
                成功 {todayRate}% · 429 限流 {usage.today_rate_limited} 次
              </span>
            </div>
          </div>

          <div className="flex items-center gap-3 rounded-xl border border-border/70 bg-background/45 p-3">
            <div className="flex size-9 shrink-0 items-center justify-center rounded-full bg-chart-5/15 text-chart-5">
              <Gauge className="size-4" />
            </div>
            <div className="flex min-w-0 flex-col">
              <span className="text-[11px] text-muted-foreground">累计 Tokens / 均耗</span>
              <span className="text-lg font-semibold tabular-nums">
                {formatCompactTokens(usage.all_total_tokens)}
              </span>
              <span className="truncate text-[11px] text-muted-foreground tabular-nums">
                共 {usage.all_calls} 次 · 均耗 {formatLatency(usage.avg_latency_ms)}
              </span>
            </div>
          </div>

          <div className="flex items-center gap-3 rounded-xl border border-border/70 bg-background/45 p-3">
            <div className="flex size-9 shrink-0 items-center justify-center rounded-full bg-success/15 text-success">
              <Cpu className="size-4" />
            </div>
            <div className="flex min-w-0 flex-col">
              <span className="text-[11px] text-muted-foreground">模型池状态</span>
              <span className="text-lg font-semibold tabular-nums">
                {readyModels} / {usage.configured_models}
              </span>
              <span className="truncate text-[11px] text-muted-foreground tabular-nums">
                {usage.all_rate_limited > 0
                  ? `累计 429 限流 ${usage.all_rate_limited} 次`
                  : "所有模型运行平稳"}
              </span>
            </div>
          </div>
        </div>

        {/* Per-Model Live Health & Token Share + 24h Trend SVG */}
        <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
          {/* Per-Model Breakdown */}
          <div className="flex flex-col gap-2.5 rounded-xl border border-border/70 bg-background/45 p-3.5">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-semibold">各模型实时状态与用量分布</span>
              <span className="text-[11px] text-muted-foreground">
                按优先级排序
              </span>
            </div>
            {usage.models.length > 0 ? (
              <div className="flex flex-col gap-2.5">
                {usage.models.map((m, idx) => {
                  const metricVal =
                    m.total_tokens > 0 ? m.total_tokens : m.all_calls
                  const barPct = Math.max(
                    m.all_calls > 0 ? 4 : 0,
                    Math.round((metricVal / maxModelTokens) * 100)
                  )
                  const okRate =
                    m.all_calls > 0
                      ? Math.round((m.ok_calls / m.all_calls) * 100)
                      : null
                  const barColor = CHART_VARS[idx % CHART_VARS.length]
                  return (
                    <div
                      key={`${m.model}-${idx}`}
                      className="flex flex-col gap-1.5 rounded-xl border border-border/60 bg-card/80 p-2.5"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-1.5">
                          <span className="truncate text-xs font-semibold">
                            {m.label}
                          </span>
                          {!m.configured && (
                            <Badge variant="outline" className="text-[10px]">
                              历史
                            </Badge>
                          )}
                          {m.status === "cooling_down" ? (
                            <Badge
                              className="bg-warning/15 text-warning tabular-nums text-[10px]"
                              title={m.cooldown_reason ?? "已暂时跳过调用，冷却或保存设置后自动恢复"}
                            >
                              {(m.cooldown_remaining_secs ?? 0) >= 120
                                ? `已暂停 ${Math.ceil((m.cooldown_remaining_secs ?? 0) / 60)}m`
                                : `冷却 ${m.cooldown_remaining_secs ?? 0}s`}
                            </Badge>
                          ) : (
                            <Badge className="bg-success/15 text-success text-[10px]">
                              可用
                            </Badge>
                          )}
                        </div>
                        <span className="text-xs font-medium tabular-nums">
                          {formatCompactTokens(m.total_tokens)} tok
                        </span>
                      </div>
                      <div className="h-1.5 w-full overflow-hidden rounded-full bg-muted/60">
                        <div
                          className="h-full rounded-full transition-all"
                          style={{
                            width: `${barPct}%`,
                            backgroundColor: barColor,
                          }}
                        />
                      </div>
                      <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-muted-foreground tabular-nums">
                        <span>
                          今日 {m.today_calls} 次 · 累计 {m.all_calls} 次
                          {okRate !== null ? ` · 成功 ${okRate}%` : ""}
                        </span>
                        <span>
                          {m.rate_limited_calls > 0
                            ? `429: ${m.rate_limited_calls} · `
                            : ""}
                          均耗 {formatLatency(m.avg_latency_ms)}
                        </span>
                      </div>
                    </div>
                  )
                })}
              </div>
            ) : (
              <p className="py-4 text-center text-xs text-muted-foreground">
                尚未配置 LLM 模型，请前往「设置 → 字幕与 LLM」配置。
              </p>
            )}
          </div>

          {/* 24-Hour Activity Bar Chart (Lightweight OKLch SVG) */}
          <div className="flex flex-col justify-between gap-2.5 rounded-xl border border-border/70 bg-background/45 p-3.5">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-semibold">近 24 小时调用趋势</span>
              <span className="text-[11px] text-muted-foreground tabular-nums">
                {hoveredBucket
                  ? `${hoveredBucket.hour_label}：${hoveredBucket.calls} 次（${formatCompactTokens(hoveredBucket.total_tokens)} tok${hoveredBucket.rate_limited_calls > 0 ? ` · 429:${hoveredBucket.rate_limited_calls}` : ""}）`
                  : "悬停柱状查看每小时明细"}
              </span>
            </div>
            <svg
              viewBox="0 0 480 128"
              className="h-32 w-full"
              role="img"
              aria-label="近 24 小时 LLM 调用趋势"
              onMouseLeave={() => setHoverIdx(null)}
            >
              {usage.hourly.map((bucket, idx) => {
                const x = idx * 20 + 2
                const barW = 14
                const maxH = 92
                const totalH =
                  bucket.calls > 0
                    ? Math.max(4, Math.round((bucket.calls / maxHourlyCalls) * maxH))
                    : 2
                const okH =
                  bucket.calls > 0
                    ? Math.round((bucket.ok_calls / bucket.calls) * totalH)
                    : 0
                const rlH = Math.max(0, totalH - okH)
                const isHover = hoverIdx === idx
                return (
                  <g
                    key={bucket.hour_label}
                    className="cursor-pointer"
                    onMouseEnter={() => setHoverIdx(idx)}
                  >
                    <rect
                      x={x - 2}
                      y={4}
                      width={20}
                      height={102}
                      fill="transparent"
                    />
                    {/* OK calls portion */}
                    <rect
                      x={x}
                      y={104 - okH}
                      width={barW}
                      height={okH || (bucket.calls === 0 ? 2 : 0)}
                      rx={3}
                      fill={
                        bucket.calls === 0
                          ? "var(--muted)"
                          : "var(--chart-3)"
                      }
                      opacity={isHover ? 1 : 0.85}
                    />
                    {/* Rate-limited / error cap */}
                    {rlH > 0 && (
                      <rect
                        x={x}
                        y={104 - okH - rlH}
                        width={barW}
                        height={rlH}
                        rx={3}
                        fill="var(--warning)"
                        opacity={isHover ? 1 : 0.9}
                      />
                    )}
                    {idx % 4 === 0 && (
                      <text
                        x={x + barW / 2}
                        y={121}
                        textAnchor="middle"
                        fontSize="9"
                        fill="var(--muted-foreground)"
                      >
                        {bucket.hour_label.slice(0, 2)}时
                      </text>
                    )}
                  </g>
                )
              })}
            </svg>
            <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-muted-foreground">
              <div className="flex items-center gap-3">
                <span className="flex items-center gap-1.5">
                  <span
                    className="inline-block size-2 rounded-full"
                    style={{ backgroundColor: "var(--chart-3)" }}
                  />
                  正常响应
                </span>
                <span className="flex items-center gap-1.5">
                  <span
                    className="inline-block size-2 rounded-full"
                    style={{ backgroundColor: "var(--warning)" }}
                  />
                  429 限流 / 异常
                </span>
              </div>
              <span className="tabular-nums">
                累计输入 {formatCompactTokens(usage.all_prompt_tokens)} · 输出{" "}
                {formatCompactTokens(usage.all_completion_tokens)}
              </span>
            </div>
          </div>
        </div>

        {/* Progressive Disclosure: Recent Real-time Call Feed */}
        {usage.recent.length > 0 && (
          <div className="flex flex-col gap-2">
            <button
              type="button"
              onClick={() => setShowRecent((v) => !v)}
              className="flex items-center gap-1.5 self-start text-xs font-medium text-muted-foreground transition-colors hover:text-foreground"
            >
              {showRecent ? (
                <ChevronDown className="size-3.5" />
              ) : (
                <ChevronRight className="size-3.5" />
              )}
              <span>
                最近 {usage.recent.length} 次实时调用流水（含单批 Token 与耗时）
              </span>
            </button>
            {showRecent && (
              <div className="overflow-x-auto rounded-xl border border-border/70 bg-background/45">
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>时间</TableHead>
                      <TableHead>用途</TableHead>
                      <TableHead>模型</TableHead>
                      <TableHead>目标影片</TableHead>
                      <TableHead>Tokens</TableHead>
                      <TableHead>耗时</TableHead>
                      <TableHead className="text-right">状态</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {usage.recent.map((ev) => (
                      <TableRow key={ev.id}>
                        <TableCell className="text-xs text-muted-foreground tabular-nums">
                          {ev.created_at.slice(11)}
                        </TableCell>
                        <TableCell>
                          <Badge variant="outline" className="text-[10px]">
                            {ev.purpose === "review" ? "灰区审核" : "字幕翻译"}
                          </Badge>
                        </TableCell>
                        <TableCell className="max-w-36 truncate text-xs font-medium">
                          {ev.model}
                        </TableCell>
                        <TableCell className="max-w-44 truncate text-xs text-muted-foreground">
                          {ev.media_title || "-"}
                        </TableCell>
                        <TableCell className="text-xs tabular-nums">
                          {ev.total_tokens > 0
                            ? `${ev.estimated ? "~" : ""}${formatCompactTokens(ev.total_tokens)}`
                            : "-"}
                        </TableCell>
                        <TableCell className="text-xs text-muted-foreground tabular-nums">
                          {formatLatency(ev.latency_ms)}
                        </TableCell>
                        <TableCell className="text-right">
                          {ev.status === "ok" ? (
                            <Badge className="bg-success/15 text-success text-[10px]">
                              成功
                            </Badge>
                          ) : ev.status === "rate_limited" ? (
                            <Badge className="bg-warning/15 text-warning text-[10px]">
                              429 限流
                            </Badge>
                          ) : (
                            <Badge variant="destructive" className="text-[10px]">
                              失败
                            </Badge>
                          )}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </div>
            )}
          </div>
        )}
      </CardContent>
    </Card>
  )
}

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
  const [statusFilter, setStatusFilter] = useState<"running" | "failed" | "history">("history")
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

  const hasRunningJobs = Boolean(
    tasksQuery.data?.jobs.some((j) => j.status === "running")
  )

  const llmUsageQuery = useQuery({
    queryKey: ["llm-usage"],
    queryFn: api.getLlmUsage,
    refetchInterval: hasRunningJobs ? 3_000 : 10_000,
  })

  const clearLlmUsageMutation = useMutation({
    mutationFn: api.clearLlmUsage,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["llm-usage"] })
      setNotice({ ok: true, text: `已清空 ${res.deleted} 条 LLM 用量统计记录。` })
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
  const failedJobs = useMemo(() => jobs.filter((j) => j.status === "failed"), [jobs])
  const filteredJobs = useMemo(() => {
    const byKind =
      kindFilter === "all"
        ? jobs
        : kindFilter === "llm"
          ? llmJobs
          : kindFilter === "subtitle"
            ? subtitleJobs
            : jobs.filter((j) => j.kind === kindFilter)
    if (statusFilter === "running") return byKind.filter((j) => j.status === "running")
    if (statusFilter === "failed") return byKind.filter((j) => j.status === "failed")
    return byKind
  }, [jobs, kindFilter, statusFilter, llmJobs, subtitleJobs])

  const KIND_LABELS: Record<JobKindFilter, string> = {
    all: "全部类型",
    llm: "LLM 翻译",
    subtitle: "字幕抓取",
    download: "下载",
    organize: "整理",
    sync: "同步",
  }

  function isJobExpanded(job: ActivityJob) {
    return Boolean(expandedIds[job.id])
  }

  function toggleJob(id: number, current: boolean) {
    setExpandedIds((prev) => ({ ...prev, [id]: !current }))
  }

  return (
    <Tabs value={activeTab} onValueChange={handleTabChange} className="flex flex-col gap-4">
      <PageHeader
        icon={Activity}
        iconTone="bg-primary/15 text-primary ring-primary/30"
        title="任务中心"
        description="实时追踪后台运行任务、LLM 双语翻译进度与执行日志"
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

      <UnderlineTabsBar
        value={activeTab}
        onValueChange={handleTabChange}
        items={[
          { value: "all", label: "活动队列", count: jobs.length },
          { value: "llm", label: "LLM 翻译", count: llmJobs.length },
          { value: "subtitles", label: "字幕抓取", count: subtitleJobs.length },
          { value: "downloads", label: "下载任务", count: downloadTasks.length },
        ]}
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

      <TabsContent value="all" className="mt-0 flex flex-col gap-3.5">
        <SegmentedFilterBar
          value={statusFilter}
          onValueChange={(v) =>
            setStatusFilter(v as "running" | "failed" | "history")
          }
          items={[
            { value: "running", label: "运行中", count: runningJobs.length },
            {
              value: "failed",
              label: "失败",
              count: failedJobs.length,
              tone: "destructive",
            },
            { value: "history", label: "全部历史", count: jobs.length },
          ]}
          rightSlot={
            <Select
              value={kindFilter}
              onValueChange={(v) => setKindFilter((v ?? "all") as JobKindFilter)}
            >
              <SelectTrigger className="h-8 w-32 rounded-xl bg-card/75 text-xs backdrop-blur-sm">
                <SelectValue>{KIND_LABELS[kindFilter]}</SelectValue>
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  <SelectItem value="all">全部类型</SelectItem>
                  <SelectItem value="llm">LLM 翻译</SelectItem>
                  <SelectItem value="subtitle">字幕抓取</SelectItem>
                  <SelectItem value="download">下载</SelectItem>
                  <SelectItem value="organize">整理</SelectItem>
                  <SelectItem value="sync">同步</SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
          }
        />

        {filteredJobs.length > 0 ? (
          <Card>
            <CardContent className="flex flex-col gap-2.5 pt-4">
              {filteredJobs.map((job) => {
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
              })}
            </CardContent>
          </Card>
        ) : (
          <div className="flex flex-col items-center justify-center gap-3 rounded-2xl border border-border/75 bg-card/65 px-6 py-16 text-center backdrop-blur-sm">
            <div className="flex size-11 items-center justify-center rounded-full bg-primary/15 text-primary ring-1 ring-primary/25">
              <CheckCircle2 className="size-5" />
            </div>
            <div className="flex flex-col gap-1">
              <p className="text-sm font-medium text-foreground">
                {statusFilter === "running"
                  ? "当前没有运行中或排队中的任务"
                  : statusFilter === "failed"
                    ? "当前没有失败的任务"
                    : "暂无任务记录"}
              </p>
              <p className="text-xs text-muted-foreground">
                点击右上角「全自动巡检」或「补全缺失字幕」，后台任务与实时日志会展示在这里。
              </p>
            </div>
          </div>
        )}
      </TabsContent>

      <TabsContent value="llm" className="mt-0 flex flex-col gap-4">
        <LlmUsageMonitorCard
          usage={llmUsageQuery.data}
          clearing={clearLlmUsageMutation.isPending}
          onClear={() => clearLlmUsageMutation.mutate()}
        />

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
