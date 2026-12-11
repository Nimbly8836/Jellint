import { useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { useNavigate } from "react-router-dom"
import {
  Activity,
  ArrowUpRight,
  BarChart3,
  Calendar,
  CheckCircle2,
  Clapperboard,
  Clock,
  Download,
  Film,
  FolderSync,
  Gauge,
  HardDrive,
  Inbox,
  Layers,
  PieChart,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  Subtitles,
  Tag,
  Tv,
  Wand2,
  XCircle,
} from "lucide-react"

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { Skeleton } from "@/components/ui/skeleton"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import {
  api,
  formatBytes,
  type DashboardLabelCount,
  type DashboardScope,
  type DashboardTopMedia,
  type DashboardTreemapItem,
} from "@/lib/api"
import { cn } from "@/lib/utils"

const CHART_COLORS = [
  "var(--chart-1)",
  "var(--chart-2)",
  "var(--chart-3)",
  "var(--chart-4)",
  "var(--chart-5)",
  "var(--chart-6)",
] as const

const SCOPE_LABELS: Record<DashboardScope, string> = {
  all: "所有库",
  movie: "电影库",
  anime_movie: "动画电影",
  tv: "剧集库",
  anime_tv: "日漫番剧",
  anime: "全部动画",
}

function polarToCartesian(cx: number, cy: number, r: number, angleDeg: number) {
  const rad = ((angleDeg - 90) * Math.PI) / 180
  return {
    x: cx + r * Math.cos(rad),
    y: cy + r * Math.sin(rad),
  }
}

function describeArc(
  cx: number,
  cy: number,
  r: number,
  startAngle: number,
  endAngle: number
) {
  const start = polarToCartesian(cx, cy, r, endAngle)
  const end = polarToCartesian(cx, cy, r, startAngle)
  const largeArcFlag = endAngle - startAngle <= 180 ? "0" : "1"
  return `M ${start.x.toFixed(2)} ${start.y.toFixed(2)} A ${r} ${r} 0 ${largeArcFlag} 0 ${end.x.toFixed(2)} ${end.y.toFixed(2)}`
}

interface GaugePill {
  label: string
  value: string
  sub: string
  onClick?: () => void
}

function RadialGaugeCard({
  title,
  icon: Icon,
  iconTone,
  percent,
  centerLabel,
  pills,
}: {
  title: string
  icon: React.ComponentType<{ className?: string }>
  iconTone: string
  percent: number
  centerLabel: string
  pills: GaugePill[]
}) {
  const clamped = Math.max(0, Math.min(100, percent))
  // 240-degree sweep from -120° to +120°
  const startAngle = -120
  const endAngle = 120
  const needleAngle = startAngle + (clamped / 100) * (endAngle - startAngle)
  const cx = 120
  const cy = 112
  const r = 74

  const needleTip = polarToCartesian(cx, cy, r - 12, needleAngle)
  const needleTail = polarToCartesian(cx, cy, 14, needleAngle + 180)

  const segments = [
    { from: -120, to: -60, color: "var(--destructive)" },
    { from: -58, to: 12, color: "var(--warning)" },
    { from: 14, to: 72, color: "var(--success)" },
    { from: 74, to: 120, color: "var(--chart-1)" },
  ]

  const ticks = [0, 20, 40, 60, 80, 100]

  return (
    <Card className="flex flex-col justify-between rounded-2xl border-border/80 bg-card/90 shadow-sm">
      <CardHeader className="flex flex-row items-center justify-between pb-2">
        <div className="flex items-center gap-2.5">
          <div
            className={cn(
              "flex size-7 items-center justify-center rounded-lg",
              iconTone
            )}
          >
            <Icon className="size-4" />
          </div>
          <CardTitle className="text-sm font-medium">{title}</CardTitle>
        </div>
        <span className="text-xs text-muted-foreground tabular-nums">
          {clamped.toFixed(1)}%
        </span>
      </CardHeader>

      <CardContent className="flex flex-1 flex-col justify-between gap-3 pt-0">
        <div className="flex items-center justify-center">
          <svg
            viewBox="0 0 240 168"
            className="h-40 w-full max-w-[240px] overflow-visible"
            role="img"
            aria-label={`${title} ${clamped.toFixed(1)}%`}
          >
            {/* Background track */}
            <path
              d={describeArc(cx, cy, r, startAngle, endAngle)}
              fill="none"
              stroke="var(--muted)"
              strokeWidth="12"
              strokeLinecap="round"
              opacity="0.45"
            />
            {/* Multi-stop color arc */}
            {segments.map((seg, i) => (
              <path
                key={i}
                d={describeArc(cx, cy, r, seg.from, seg.to)}
                fill="none"
                stroke={seg.color}
                strokeWidth="10"
                strokeLinecap="round"
              />
            ))}
            {/* Outer ticks */}
            {ticks.map((t) => {
              const ang = startAngle + (t / 100) * (endAngle - startAngle)
              const p = polarToCartesian(cx, cy, r + 17, ang)
              return (
                <text
                  key={t}
                  x={p.x}
                  y={p.y}
                  textAnchor="middle"
                  dominantBaseline="central"
                  fill="var(--muted-foreground)"
                  fontSize="9"
                  opacity="0.7"
                >
                  {t}
                </text>
              )
            })}
            {/* Sleek Needle */}
            <line
              x1={needleTail.x}
              y1={needleTail.y}
              x2={needleTip.x}
              y2={needleTip.y}
              stroke="var(--primary)"
              strokeWidth="3"
              strokeLinecap="round"
            />
            <circle cx={cx} cy={cy} r="5.5" fill="var(--card)" stroke="var(--primary)" strokeWidth="2.5" />

            {/* Value Readout */}
            <text
              x={cx}
              y={cy + 28}
              textAnchor="middle"
              fill={clamped >= 80 ? "var(--chart-1)" : clamped >= 55 ? "var(--warning)" : "var(--destructive)"}
              fontSize="24"
              fontWeight="700"
              className="tabular-nums"
            >
              {clamped >= 99.95 ? "100%" : `${clamped.toFixed(1)}%`}
            </text>
            <text
              x={cx}
              y={cy + 45}
              textAnchor="middle"
              fill="var(--muted-foreground)"
              fontSize="10.5"
            >
              {centerLabel}
            </text>
          </svg>
        </div>

        <div className="grid grid-cols-3 gap-2">
          {pills.map((pill) => {
            const Comp = pill.onClick ? "button" : "div"
            return (
              <Comp
                key={pill.label}
                {...(pill.onClick
                  ? { type: "button" as const, onClick: pill.onClick }
                  : {})}
                className={cn(
                  "flex flex-col items-center justify-center rounded-xl border border-border/60 bg-background/50 px-2 py-2 text-center transition-colors",
                  pill.onClick && "cursor-pointer hover:border-primary/40 hover:bg-accent/60"
                )}
              >
                <span className="text-[10px] text-muted-foreground">
                  {pill.label}
                </span>
                <span className="mt-0.5 text-sm font-semibold tabular-nums">
                  {pill.value}
                </span>
                <span className="text-[10px] text-muted-foreground tabular-nums">
                  {pill.sub}
                </span>
              </Comp>
            )
          })}
        </div>
      </CardContent>
    </Card>
  )
}

function FormatDonutCard({ items }: { items: DashboardLabelCount[] }) {
  const [hovered, setHovered] = useState<string | null>(null)
  const total = useMemo(
    () => items.reduce((acc, it) => acc + it.count, 0),
    [items]
  )

  const slices = useMemo(() => {
    const r = 54
    const circumference = 2 * Math.PI * r
    let offset = 0
    return items.slice(0, 6).map((item, idx) => {
      const ratio = total > 0 ? item.count / total : 0
      const length = ratio * circumference
      const slice = {
        ...item,
        color: CHART_COLORS[idx % CHART_COLORS.length],
        ratio,
        dashArray: `${Math.max(0, length - 2)} ${circumference}`,
        dashOffset: -offset,
      }
      offset += length
      return slice
    })
  }, [items, total])

  const activeSlice = slices.find((s) => s.key === hovered) ?? null

  return (
    <Card className="flex flex-col justify-between rounded-2xl border-border/80 bg-card/90 shadow-sm">
      <CardHeader className="flex flex-row items-center justify-between pb-2">
        <div className="flex items-center gap-2.5">
          <div className="flex size-7 items-center justify-center rounded-lg bg-chart-1/15 text-chart-1">
            <PieChart className="size-4" />
          </div>
          <CardTitle className="text-sm font-medium">格式分布</CardTitle>
        </div>
        <span className="text-xs text-muted-foreground tabular-nums">
          {total} 个视频
        </span>
      </CardHeader>

      <CardContent className="flex flex-1 items-center justify-between gap-3 pt-2">
        {total === 0 ? (
          <div className="flex h-44 w-full items-center justify-center text-xs text-muted-foreground">
            暂无本地视频文件统计
          </div>
        ) : (
          <>
            <div className="relative flex shrink-0 items-center justify-center">
              <svg viewBox="0 0 148 148" className="size-36 -rotate-90">
                <circle
                  cx="74"
                  cy="74"
                  r="54"
                  fill="none"
                  stroke="var(--muted)"
                  strokeWidth="22"
                  opacity="0.35"
                />
                {slices.map((s) => (
                  <circle
                    key={s.key}
                    cx="74"
                    cy="74"
                    r="54"
                    fill="none"
                    stroke={s.color}
                    strokeWidth={hovered === s.key ? "26" : "22"}
                    strokeDasharray={s.dashArray}
                    strokeDashoffset={s.dashOffset}
                    className="cursor-pointer transition-all duration-200"
                    onMouseEnter={() => setHovered(s.key)}
                    onMouseLeave={() => setHovered(null)}
                  />
                ))}
              </svg>
              <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center text-center">
                <span className="text-lg font-bold tabular-nums">
                  {activeSlice
                    ? `${(activeSlice.ratio * 100).toFixed(0)}%`
                    : total}
                </span>
                <span className="text-[10px] text-muted-foreground">
                  {activeSlice ? activeSlice.label : "总视频流"}
                </span>
              </div>
            </div>

            <div className="flex min-w-0 flex-1 flex-col gap-2">
              {slices.map((s) => (
                <div
                  key={s.key}
                  onMouseEnter={() => setHovered(s.key)}
                  onMouseLeave={() => setHovered(null)}
                  className={cn(
                    "flex items-center justify-between gap-2 rounded-lg px-2 py-1 text-xs transition-colors",
                    hovered === s.key ? "bg-accent" : "hover:bg-accent/50"
                  )}
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <span
                      className="size-2.5 shrink-0 rounded-sm"
                      style={{ backgroundColor: s.color }}
                    />
                    <span className="truncate font-medium">{s.label}</span>
                  </span>
                  <span className="shrink-0 text-muted-foreground tabular-nums">
                    {s.count} ({(s.ratio * 100).toFixed(0)}%)
                  </span>
                </div>
              ))}
            </div>
          </>
        )}
      </CardContent>
    </Card>
  )
}

function YearHistogramCard({ items }: { items: DashboardLabelCount[] }) {
  const [hovered, setHovered] = useState<string | null>(null)
  const maxCount = Math.max(1, ...items.map((i) => i.count))
  const peak = items.reduce(
    (best, cur) => (cur.count > best.count ? cur : best),
    items[0] ?? { key: "", label: "-", count: 0, bytes: 0 }
  )
  const activeItem = items.find((i) => i.key === hovered) ?? peak

  return (
    <Card className="flex flex-col justify-between rounded-2xl border-border/80 bg-card/90 shadow-sm">
      <CardHeader className="flex flex-row items-center justify-between pb-2">
        <div className="flex items-center gap-2.5">
          <div className="flex size-7 items-center justify-center rounded-lg bg-chart-6/15 text-chart-6">
            <BarChart3 className="size-4" />
          </div>
          <CardTitle className="text-sm font-medium">发行年代分布</CardTitle>
        </div>
        {activeItem && activeItem.count > 0 ? (
          <span className="text-xs text-muted-foreground tabular-nums">
            {activeItem.label} · {activeItem.count} 部
          </span>
        ) : null}
      </CardHeader>

      <CardContent className="flex flex-1 flex-col justify-end gap-2 pt-2">
        <div className="relative flex h-44 items-end gap-1.5 pt-6">
          {/* Subtle horizontal gridlines */}
          <div className="pointer-events-none absolute inset-x-0 top-6 bottom-6 flex flex-col justify-between">
            {[0, 1, 2, 3].map((idx) => (
              <div
                key={idx}
                className="w-full border-t border-dashed border-border/50"
              />
            ))}
          </div>

          {items.map((item) => {
            const pct = Math.max(
              item.count > 0 ? 8 : 2,
              Math.round((item.count / maxCount) * 100)
            )
            const isPeak = item.key === peak?.key && item.count > 0
            const isActive = hovered === item.key
            return (
              <div
                key={item.key}
                onMouseEnter={() => setHovered(item.key)}
                onMouseLeave={() => setHovered(null)}
                className="relative z-10 flex h-full flex-1 flex-col items-center justify-end gap-1.5"
              >
                <div className="relative flex w-full flex-1 items-end justify-center">
                  {isPeak ? (
                    <span className="absolute -top-5 rounded bg-muted px-1 py-0.5 text-[9px] font-semibold text-foreground">
                      峰值
                    </span>
                  ) : null}
                  <div
                    style={{
                      height: `${pct}%`,
                      backgroundColor: isActive
                        ? "var(--primary)"
                        : isPeak
                          ? "var(--chart-1)"
                          : "color-mix(in oklch, var(--chart-1) 76%, transparent)",
                    }}
                    className="w-full max-w-[26px] rounded-t-md transition-all duration-200"
                    title={`${item.label}: ${item.count} 部 (${formatBytes(item.bytes)})`}
                  />
                </div>
                <span className="truncate text-[10px] text-muted-foreground tabular-nums">
                  {item.label}
                </span>
              </div>
            )
          })}
        </div>
      </CardContent>
    </Card>
  )
}

function TopStorageCard({
  items,
  onSelect,
}: {
  items: DashboardTopMedia[]
  onSelect: (title: string) => void
}) {
  const maxBytes = Math.max(1, ...items.map((i) => i.size_bytes))

  return (
    <Card className="flex flex-col rounded-2xl border-border/80 bg-card/90 shadow-sm">
      <CardHeader className="flex flex-row items-center justify-between pb-3">
        <div className="flex items-center gap-2.5">
          <div className="flex size-7 items-center justify-center rounded-lg bg-chart-2/15 text-chart-2">
            <HardDrive className="size-4" />
          </div>
          <CardTitle className="text-sm font-medium">
            体积 Top {items.length || 12} 媒体
          </CardTitle>
        </div>
        <div className="flex items-center gap-3 text-[11px] text-muted-foreground">
          <span className="flex items-center gap-1.5">
            <span className="size-2 rounded-full bg-chart-1" />
            电影
          </span>
          <span className="flex items-center gap-1.5">
            <span className="size-2 rounded-full bg-chart-4" />
            剧集/日漫
          </span>
        </div>
      </CardHeader>

      <CardContent className="flex flex-col gap-2 pt-0">
        {items.length === 0 ? (
          <div className="flex h-52 items-center justify-center text-xs text-muted-foreground">
            暂无本地体积统计数据
          </div>
        ) : (
          items.map((item) => {
            const widthPct = Math.max(
              6,
              Math.round((item.size_bytes / maxBytes) * 100)
            )
            const barColor =
              item.media_type === "tv" ? "var(--chart-4)" : "var(--chart-1)"
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => onSelect(item.title)}
                className="group grid grid-cols-[minmax(0,150px)_1fr_68px] items-center gap-3 rounded-lg px-1.5 py-1 text-left transition-colors hover:bg-accent/55 sm:grid-cols-[minmax(0,190px)_1fr_76px]"
              >
                <span className="truncate text-xs text-muted-foreground transition-colors group-hover:text-foreground">
                  {item.title}
                  {item.year ? ` (${item.year})` : ""}
                </span>
                <div className="h-5 w-full overflow-hidden rounded-md bg-muted/50">
                  <div
                    style={{
                      width: `${widthPct}%`,
                      backgroundColor: barColor,
                    }}
                    className="flex h-full items-center justify-end rounded-md pr-2 text-[10px] font-medium text-primary-foreground transition-all duration-300 group-hover:brightness-110"
                  >
                    {widthPct > 28 && item.video_files > 1
                      ? `${item.video_files} 集`
                      : null}
                  </div>
                </div>
                <span className="text-right text-xs font-medium text-foreground/90 tabular-nums">
                  {formatBytes(item.size_bytes)}
                </span>
              </button>
            )
          })
        )}
      </CardContent>
    </Card>
  )
}

function TreemapCard({
  items,
  onSelect,
}: {
  items: DashboardTreemapItem[]
  onSelect: (item: DashboardTreemapItem) => void
}) {
  const topItems = items.slice(0, 10)
  const totalCount = Math.max(
    1,
    topItems.reduce((acc, i) => acc + i.count, 0)
  )

  return (
    <Card className="flex flex-col rounded-2xl border-border/80 bg-card/90 shadow-sm">
      <CardHeader className="flex flex-row items-center justify-between pb-3">
        <div className="flex items-center gap-2.5">
          <div className="flex size-7 items-center justify-center rounded-lg bg-chart-5/15 text-chart-5">
            <Tag className="size-4" />
          </div>
          <CardTitle className="text-sm font-medium">
            库分类与字幕结构分布
          </CardTitle>
        </div>
        <span className="text-xs text-muted-foreground">点击色块直达筛选</span>
      </CardHeader>

      <CardContent className="flex flex-1 flex-col gap-3 pt-0">
        {topItems.length === 0 ? (
          <div className="flex h-52 items-center justify-center text-xs text-muted-foreground">
            暂无分类统计
          </div>
        ) : (
          <div className="grid auto-rows-[76px] grid-cols-12 gap-1.5">
            {topItems.map((item, idx) => {
              const share = item.count / totalCount
              const colSpan =
                idx === 0
                  ? "col-span-6 row-span-2"
                  : idx === 1
                    ? "col-span-6 row-span-2"
                    : share >= 0.12
                      ? "col-span-6 sm:col-span-4"
                      : share >= 0.06
                        ? "col-span-6 sm:col-span-4"
                        : "col-span-4 sm:col-span-3"
              const tileBg = CHART_COLORS[idx % CHART_COLORS.length]
              return (
                <button
                  key={item.key}
                  type="button"
                  onClick={() => onSelect(item)}
                  style={{
                    backgroundColor: `color-mix(in oklch, ${tileBg} 82%, var(--card))`,
                  }}
                  className={cn(
                    "group relative flex flex-col items-center justify-center overflow-hidden rounded-xl border border-background/25 p-2.5 text-center text-primary-foreground transition-all hover:scale-[1.01] hover:brightness-110",
                    colSpan
                  )}
                  title={`${item.label} · ${item.sublabel}: ${item.count} 部 (${item.percent}%) · ${formatBytes(item.bytes)}`}
                >
                  <span className="truncate text-xs font-semibold tracking-tight drop-shadow-xs">
                    {item.label} · {item.sublabel}
                  </span>
                  <span className="mt-0.5 text-[11px] font-medium opacity-90 tabular-nums">
                    {item.count} ({item.percent.toFixed(1)}%)
                  </span>
                  {item.bytes > 0 && idx < 4 ? (
                    <span className="mt-0.5 text-[10px] opacity-75 tabular-nums">
                      {formatBytes(item.bytes)}
                    </span>
                  ) : null}
                </button>
              )
            })}
          </div>
        )}
      </CardContent>
    </Card>
  )
}

export function DashboardPage() {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [scope, setScope] = useState<DashboardScope>("all")
  const [activeTab, setActiveTab] = useState("library")
  const [notice, setNotice] = useState<{ ok: boolean; text: string } | null>(
    null
  )

  const statsQuery = useQuery({
    queryKey: ["dashboard-stats", scope],
    queryFn: () => api.dashboardStats(scope),
    staleTime: 25_000,
  })

  const refreshDiskMutation = useMutation({
    mutationFn: () => api.dashboardStats(scope, true),
    onSuccess: (fresh) => {
      queryClient.setQueryData(["dashboard-stats", scope], fresh)
      if (scope !== "all") {
        queryClient.invalidateQueries({ queryKey: ["dashboard-stats", "all"] })
      }
      setNotice({ ok: true, text: "已重新扫描磁盘体积与格式统计缓存。" })
    },
    onError: (err) =>
      setNotice({ ok: false, text: `刷新统计失败：${err.message}` }),
  })

  const syncMutation = useMutation({
    mutationFn: api.syncJellyfin,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      setNotice({
        ok: true,
        text: `Jellyfin 同步完成：共 ${res.total_synced} 部（缺中字 ${res.missing_subtitles}，待整理 ${res.needs_rename}）。`,
      })
    },
    onError: (err) =>
      setNotice({ ok: false, text: `Jellyfin 同步失败：${err.message}` }),
  })

  const autopilotMutation = useMutation({
    mutationFn: api.runAutopilot,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      setNotice({ ok: true, text: res.message || "已触发 Autopilot 后台任务。" })
    },
    onError: (err) =>
      setNotice({ ok: false, text: `触发 Autopilot 失败：${err.message}` }),
  })

  const autoGrabMutation = useMutation({
    mutationFn: () => api.autoGrabSubtitles({ background: true }),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      setNotice({ ok: true, text: "已启动后台批量字幕自动抓取任务。" })
    },
    onError: (err) =>
      setNotice({ ok: false, text: `批量抓取失败：${err.message}` }),
  })

  const d = statsQuery.data

  const kpiItems = useMemo(() => {
    if (!d) return []
    const yearSpan =
      d.year_min && d.year_max
        ? d.year_min === d.year_max
          ? `${d.year_min}`
          : `${d.year_min} - ${d.year_max}`
        : "-"
    return [
      {
        label: "媒体总量",
        value: String(d.total_media),
        icon: Layers,
        tone: "bg-chart-1/15 text-chart-1",
      },
      {
        label: "电影 / 动画",
        value: `${d.movies_count + d.anime_movies_count}`,
        icon: Film,
        tone: "bg-chart-6/15 text-chart-6",
      },
      {
        label: "剧集 / 日漫",
        value: `${d.series_count + d.anime_series_count}`,
        icon: Tv,
        tone: "bg-chart-2/15 text-chart-2",
      },
      {
        label: "存储占用",
        value: formatBytes(d.total_storage_bytes),
        icon: HardDrive,
        tone: "bg-chart-3/15 text-chart-3",
      },
      {
        label: "视频文件",
        value: String(d.total_video_files),
        icon: Clapperboard,
        tone: "bg-chart-4/15 text-chart-4",
      },
      {
        label: "外挂字幕",
        value: String(d.total_subtitle_files),
        icon: Subtitles,
        tone: "bg-chart-5/15 text-chart-5",
      },
      {
        label: "发行跨度",
        value: yearSpan,
        icon: Calendar,
        tone: "bg-info/15 text-info",
      },
      {
        label: "近两年新作",
        value: String(d.recent_year_count),
        icon: Sparkles,
        tone: "bg-warning/15 text-warning",
      },
      {
        label: "进行中任务",
        value: String(d.jobs_running + d.downloads_active),
        icon: Activity,
        tone: "bg-primary/15 text-primary",
      },
      {
        label: "字幕覆盖率",
        value: `${d.subtitle_coverage_pct.toFixed(1)}%`,
        icon: ShieldCheck,
        tone: "bg-success/15 text-success",
      },
    ]
  }, [d])

  function handleTreemapSelect(item: DashboardTreemapItem) {
    if (item.filter_sub) {
      navigate(`/library?filter=${encodeURIComponent(item.filter_sub)}`)
      return
    }
    const prefix = item.key.split(":")[0]
    if (
      prefix === "movie" ||
      prefix === "anime_movie" ||
      prefix === "tv" ||
      prefix === "anime_tv"
    ) {
      navigate(`/library?filter=${encodeURIComponent(prefix)}`)
      return
    }
    navigate("/library")
  }

  return (
    <Tabs
      value={activeTab}
      onValueChange={setActiveTab}
      className="flex flex-col gap-5"
    >
      {/* Top BookOrbit-style Atmospheric Header Row */}
      <div className="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
        <div className="flex flex-wrap items-center gap-4">
          <div className="flex items-center gap-3">
            <div className="flex size-10 items-center justify-center rounded-2xl bg-primary/15 text-primary ring-1 ring-primary/30 backdrop-blur-sm">
              <BarChart3 className="size-5" />
            </div>
            <div className="flex flex-col leading-tight">
              <span className="text-[11px] font-medium tracking-wider text-muted-foreground uppercase">
                媒体库概览
              </span>
              <h1 className="text-xl font-semibold tracking-tight sm:text-2xl">
                总览统计
              </h1>
            </div>
          </div>

          <TabsList className="rounded-xl border border-border/70 bg-card/80 p-1 backdrop-blur-sm">
            <TabsTrigger value="library" className="rounded-lg px-3.5 text-xs">
              媒体库统计
            </TabsTrigger>
            <TabsTrigger value="ops" className="rounded-lg px-3.5 text-xs">
              运维与任务
            </TabsTrigger>
          </TabsList>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Select
            value={scope}
            onValueChange={(v) => setScope((v ?? "all") as DashboardScope)}
          >
            <SelectTrigger className="w-32 rounded-xl bg-card/85 backdrop-blur-sm">
              <SelectValue>{SCOPE_LABELS[scope]}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem value="all">所有库</SelectItem>
                <SelectItem value="movie">电影库</SelectItem>
                <SelectItem value="anime_movie">动画电影</SelectItem>
                <SelectItem value="tv">剧集库</SelectItem>
                <SelectItem value="anime_tv">日漫番剧</SelectItem>
                <SelectItem value="anime">全部动画</SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>

          <Button
            variant="outline"
            size="sm"
            disabled={refreshDiskMutation.isPending}
            onClick={() => refreshDiskMutation.mutate()}
            className="rounded-xl bg-card/80 backdrop-blur-sm"
          >
            <RefreshCw
              data-icon="inline-start"
              className={refreshDiskMutation.isPending ? "animate-spin" : undefined}
            />
            刷新
          </Button>

          <Button
            size="sm"
            disabled={syncMutation.isPending}
            onClick={() => syncMutation.mutate()}
            className="rounded-xl"
          >
            <FolderSync data-icon="inline-start" />
            {syncMutation.isPending ? "同步中..." : "同步 Jellyfin"}
          </Button>
        </div>
      </div>

      {notice ? (
        <Alert variant={notice.ok ? "default" : "destructive"} className="rounded-2xl">
          <AlertTitle>{notice.ok ? "操作完成" : "操作失败"}</AlertTitle>
          <AlertDescription>{notice.text}</AlertDescription>
        </Alert>
      ) : null}

      {/* BookOrbit-style Single-Row Horizontal KPI Pill Strip */}
      {statsQuery.isLoading || !d ? (
        <Skeleton className="h-20 w-full rounded-2xl" />
      ) : (
        <div className="rounded-2xl border border-border/80 bg-card/85 px-4 py-3 shadow-sm backdrop-blur-sm">
          <div className="grid grid-cols-2 gap-x-4 gap-y-3 sm:grid-cols-3 md:grid-cols-5 xl:grid-cols-10">
            {kpiItems.map(({ label, value, icon: Icon, tone }) => (
              <div
                key={label}
                className="flex min-w-0 items-center gap-2.5"
              >
                <div
                  className={cn(
                    "flex size-8 shrink-0 items-center justify-center rounded-full",
                    tone
                  )}
                >
                  <Icon className="size-3.5" />
                </div>
                <div className="flex min-w-0 flex-col leading-tight">
                  <span className="truncate text-sm font-semibold tracking-tight tabular-nums">
                    {value}
                  </span>
                  <span className="truncate text-[11px] text-muted-foreground">
                    {label}
                  </span>
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Tab 1: Bento Library Analytics */}
      <TabsContent value="library" className="mt-0 flex flex-col gap-4">
        {statsQuery.isLoading || !d ? (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-4">
            <Skeleton className="h-72 rounded-2xl" />
            <Skeleton className="h-72 rounded-2xl" />
            <Skeleton className="h-72 rounded-2xl" />
            <Skeleton className="h-72 rounded-2xl" />
          </div>
        ) : (
          <>
            {/* Bento Row 1: 4 Primary Analytics Cards */}
            <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-4">
              <RadialGaugeCard
                title="库完整性"
                icon={ShieldCheck}
                iconTone="bg-chart-3/15 text-chart-3"
                percent={d.integrity_pct}
                centerLabel="Integrity"
                pills={[
                  {
                    label: "文件在位",
                    value: `${d.total_media ? Math.round((d.present_count / d.total_media) * 100) : 100}%`,
                    sub: `${d.present_count}/${d.total_media}`,
                  },
                  {
                    label: "命名规范",
                    value: `${d.total_media ? Math.round((d.naming_compliant_count / d.total_media) * 100) : 100}%`,
                    sub: `${d.naming_compliant_count}/${d.total_media}`,
                    onClick: () => navigate("/library?filter=needs_rename"),
                  },
                  {
                    label: "元数据",
                    value: `${d.total_media ? Math.round((d.metadata_complete_count / d.total_media) * 100) : 100}%`,
                    sub: `${d.metadata_complete_count}/${d.total_media}`,
                  },
                ]}
              />

              <FormatDonutCard items={d.format_distribution} />

              <YearHistogramCard items={d.year_distribution} />

              <RadialGaugeCard
                title="中文字幕覆盖"
                icon={Gauge}
                iconTone="bg-chart-5/15 text-chart-5"
                percent={d.subtitle_coverage_pct}
                centerLabel="Subtitles"
                pills={[
                  {
                    label: "外挂中字",
                    value: String(d.sub_external_count),
                    sub: `${d.total_media ? Math.round((d.sub_external_count / d.total_media) * 100) : 0}%`,
                  },
                  {
                    label: "内封 / LLM",
                    value: String(d.sub_embedded_count + d.sub_llm_count),
                    sub: `${d.sub_embedded_count}+${d.sub_llm_count}`,
                  },
                  {
                    label: "缺失待补",
                    value: String(d.sub_missing_count),
                    sub: "点击筛选",
                    onClick: () => navigate("/library?filter=missing_sub"),
                  },
                ]}
              />
            </div>

            {/* Bento Row 2: 2 Wide Detail Visualization Cards */}
            <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
              <TopStorageCard
                items={d.top_largest}
                onSelect={(title) =>
                  navigate(`/library?q=${encodeURIComponent(title)}`)
                }
              />
              <TreemapCard
                items={d.treemap}
                onSelect={handleTreemapSelect}
              />
            </div>
          </>
        )}
      </TabsContent>

      {/* Tab 2: Operations & Tasks */}
      <TabsContent value="ops" className="mt-0 flex flex-col gap-4">
        <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
          <Card className="rounded-2xl border-border/80 bg-card/90">
            <CardContent className="flex items-center justify-between gap-3 pt-5">
              <div className="flex flex-col gap-1">
                <span className="text-sm font-medium">Autopilot 全自动巡检</span>
                <span className="text-xs text-muted-foreground">
                  同步库、重试缺种请求、补全字幕与整理
                </span>
              </div>
              <Button
                size="sm"
                variant="secondary"
                disabled={autopilotMutation.isPending}
                onClick={() => autopilotMutation.mutate()}
              >
                <Wand2 data-icon="inline-start" />
                运行
              </Button>
            </CardContent>
          </Card>

          <Card className="rounded-2xl border-border/80 bg-card/90">
            <CardContent className="flex items-center justify-between gap-3 pt-5">
              <div className="flex flex-col gap-1">
                <span className="text-sm font-medium">批量抓取缺失字幕</span>
                <span className="text-xs text-muted-foreground">
                  并行搜索 SubDL / OpenSubtitles / TsukiHime / R3Sub
                </span>
              </div>
              <Button
                size="sm"
                variant="secondary"
                disabled={autoGrabMutation.isPending}
                onClick={() => autoGrabMutation.mutate()}
              >
                <Subtitles data-icon="inline-start" />
                抓取
              </Button>
            </CardContent>
          </Card>

          <Card className="rounded-2xl border-border/80 bg-card/90">
            <CardContent className="flex items-center justify-between gap-3 pt-5">
              <div className="flex flex-col gap-1">
                <span className="text-sm font-medium">索引源与下载状态</span>
                <span className="text-xs text-muted-foreground">
                  已启用 {d?.indexers_enabled ?? 0} 个索引源 · 活跃下载{" "}
                  {d?.downloads_active ?? 0} 个
                </span>
              </div>
              <Button
                size="sm"
                variant="outline"
                onClick={() => navigate("/downloads")}
              >
                <Download data-icon="inline-start" />
                查看
              </Button>
            </CardContent>
          </Card>
        </div>

        <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
          {/* Recent Background Jobs */}
          <Card className="rounded-2xl border-border/80 bg-card/90">
            <CardHeader className="flex flex-row items-center justify-between pb-3">
              <div className="flex items-center gap-2.5">
                <div className="flex size-7 items-center justify-center rounded-lg bg-primary/15 text-primary">
                  <Activity className="size-4" />
                </div>
                <CardTitle className="text-sm font-medium">最近后台任务</CardTitle>
              </div>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => navigate("/tasks")}
              >
                全部任务
                <ArrowUpRight data-icon="inline-end" />
              </Button>
            </CardHeader>
            <CardContent className="flex flex-col gap-2 pt-0">
              {(d?.recent_jobs ?? []).length === 0 ? (
                <div className="py-8 text-center text-xs text-muted-foreground">
                  暂无后台任务记录
                </div>
              ) : (
                (d?.recent_jobs ?? []).slice(0, 8).map((job) => (
                  <div
                    key={job.id}
                    className="flex items-center justify-between gap-3 rounded-xl border border-border/60 bg-background/45 px-3 py-2 text-xs"
                  >
                    <div className="flex min-w-0 items-center gap-2.5">
                      {job.status === "completed" ? (
                        <CheckCircle2 className="size-4 shrink-0 text-success" />
                      ) : job.status === "failed" ? (
                        <XCircle className="size-4 shrink-0 text-destructive" />
                      ) : (
                        <Clock className="size-4 shrink-0 text-primary" />
                      )}
                      <div className="flex min-w-0 flex-col">
                        <span className="truncate font-medium">{job.title}</span>
                        <span className="truncate text-[11px] text-muted-foreground">
                          {job.summary ?? job.error_message ?? job.updated_at}
                        </span>
                      </div>
                    </div>
                    <Badge
                      variant={
                        job.status === "failed"
                          ? "destructive"
                          : job.status === "running"
                            ? "default"
                            : "secondary"
                      }
                      className="shrink-0"
                    >
                      {job.status === "completed"
                        ? "完成"
                        : job.status === "failed"
                          ? "失败"
                          : job.status === "running"
                            ? `${Math.round(job.progress * 100)}%`
                            : job.status}
                    </Badge>
                  </div>
                ))
              )}
            </CardContent>
          </Card>

          {/* Recent Requests */}
          <Card className="rounded-2xl border-border/80 bg-card/90">
            <CardHeader className="flex flex-row items-center justify-between pb-3">
              <div className="flex items-center gap-2.5">
                <div className="flex size-7 items-center justify-center rounded-lg bg-chart-4/15 text-chart-4">
                  <Inbox className="size-4" />
                </div>
                <CardTitle className="text-sm font-medium">最近影视请求</CardTitle>
              </div>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => navigate("/requests")}
              >
                全部请求
                <ArrowUpRight data-icon="inline-end" />
              </Button>
            </CardHeader>
            <CardContent className="flex flex-col gap-2 pt-0">
              {(d?.recent_requests ?? []).length === 0 ? (
                <div className="py-8 text-center text-xs text-muted-foreground">
                  暂无请求记录，可前往「发现影视」一键发起求片
                </div>
              ) : (
                (d?.recent_requests ?? []).slice(0, 8).map((req) => (
                  <div
                    key={req.id}
                    className="flex items-center justify-between gap-3 rounded-xl border border-border/60 bg-background/45 px-3 py-2 text-xs"
                  >
                    <div className="flex min-w-0 flex-col">
                      <span className="truncate font-medium">
                        {req.note || `请求 #${req.id} (媒体 #${req.media_id})`}
                      </span>
                      <span className="truncate text-[11px] text-muted-foreground">
                        范围：{req.scope} · {req.created_at}
                      </span>
                    </div>
                    <Badge
                      variant={
                        req.status === "available"
                          ? "secondary"
                          : req.status === "no_results"
                            ? "destructive"
                            : "outline"
                      }
                      className="shrink-0"
                    >
                      {req.status}
                    </Badge>
                  </div>
                ))
              )}
            </CardContent>
          </Card>
        </div>
      </TabsContent>
    </Tabs>
  )
}
