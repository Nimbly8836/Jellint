import { useEffect, useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { useNavigate } from "react-router-dom"
import {
  Activity,
  ArrowRight,
  Bell,
  Compass,
  Download,
  Film,
  FolderSync,
  HelpCircle,
  Inbox,
  LayoutDashboard,
  Library,
  Search,
  Settings,
  Sparkles,
  Subtitles,
  Tv,
  Wand2,
} from "lucide-react"

import { Badge } from "@/components/ui/badge"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { ScrollArea } from "@/components/ui/scroll-area"
import { Separator } from "@/components/ui/separator"
import { api } from "@/lib/api"

interface CommandPaletteProps {
  open: boolean
  onOpenChange: (open: boolean) => void
}

const QUICK_ROUTES = [
  { label: "总览仪表盘", desc: "媒体库完整度、存储与分布统计", to: "/", icon: LayoutDashboard },
  { label: "发现影视", desc: "浏览 TMDB 热门电影、剧集与日漫", to: "/discover", icon: Compass },
  { label: "媒体库与字幕", desc: "管理本地库、命名整理、字幕验轴与 LLM 翻译", to: "/library", icon: Library },
  { label: "缺失中文字幕", desc: "直接筛查尚未配齐中文字幕的影片", to: "/library?filter=missing_sub", icon: Subtitles },
  { label: "请求与下载", desc: "追剧请求队列、Transmission 任务与硬链接入库", to: "/downloads", icon: Download },
  { label: "聚合搜种", desc: "向 Prowlarr / Jackett / RSS 手动搜种挑种", to: "/downloads?tab=search", icon: Inbox },
  { label: "任务中心", desc: "实时日志、取消/重试后台任务", to: "/tasks", icon: Activity },
  { label: "LLM 翻译任务", desc: "查看正在运行或历史 LLM 双语翻译队列与断点续翻", to: "/tasks?tab=llm", icon: Sparkles },
  { label: "运行原理与配置引导", desc: "动态流程动画、开箱即用能力与实时配置自检", to: "/guide", icon: HelpCircle },
  { label: "系统设置", desc: "媒体服务、搜种下载、自动化整理、字幕翻译与通知推送", to: "/settings", icon: Settings },
  { label: "通知推送设置", desc: "配置 Telegram Bot 机器人提醒与自定义 Webhook", to: "/settings?tab=notifications", icon: Bell },
] as const

export function CommandPalette({ open, onOpenChange }: CommandPaletteProps) {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [query, setQuery] = useState("")

  const mediaQuery = useQuery({
    queryKey: ["media"],
    queryFn: api.listMedia,
    enabled: open,
    staleTime: 60_000,
  })

  const syncMutation = useMutation({
    mutationFn: api.syncJellyfin,
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      onOpenChange(false)
    },
  })

  const autopilotMutation = useMutation({
    mutationFn: api.runAutopilot,
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      onOpenChange(false)
      navigate("/tasks")
    },
  })

  useEffect(() => {
    if (!open) setQuery("")
  }, [open])

  const trimmed = query.trim().toLowerCase()

  const filteredRoutes = useMemo(() => {
    if (!trimmed) return QUICK_ROUTES
    return QUICK_ROUTES.filter(
      (r) =>
        r.label.toLowerCase().includes(trimmed) ||
        r.desc.toLowerCase().includes(trimmed)
    )
  }, [trimmed])

  const matchedMedia = useMemo(() => {
    const items = mediaQuery.data ?? []
    if (!trimmed) return items.slice(0, 6)
    return items
      .filter(
        (m) =>
          m.title.toLowerCase().includes(trimmed) ||
          (m.original_title?.toLowerCase().includes(trimmed) ?? false) ||
          String(m.year ?? "").includes(trimmed)
      )
      .slice(0, 8)
  }, [mediaQuery.data, trimmed])

  function handleNavigate(to: string) {
    onOpenChange(false)
    navigate(to)
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="gap-0 overflow-hidden p-0 sm:max-w-xl">
        <DialogHeader className="sr-only">
          <DialogTitle>全局快捷搜索</DialogTitle>
          <DialogDescription>搜索本地媒体库、跳转页面或触发快捷操作</DialogDescription>
        </DialogHeader>

        <div className="flex items-center gap-2.5 border-b border-border px-4 py-3">
          <Search className="size-4 shrink-0 text-muted-foreground" />
          <Input
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索片名、原名、年份、页面或快捷动作..."
            className="h-8 border-0 bg-transparent px-0 text-sm shadow-none focus-visible:ring-0"
          />
          <kbd className="hidden rounded border border-border bg-muted px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground sm:inline-block">
            ESC
          </kbd>
        </div>

        <ScrollArea className="max-h-[65dvh]">
          <div className="flex flex-col gap-3 p-3">
            {/* Local Library Matches */}
            <div className="flex flex-col gap-1">
              <div className="flex items-center justify-between px-2 py-1 text-[11px] font-medium tracking-wider text-muted-foreground uppercase">
                <span>{trimmed ? "媒体库匹配" : "本地媒体库"}</span>
                {mediaQuery.data ? (
                  <span className="tabular-nums">{mediaQuery.data.length} 部</span>
                ) : null}
              </div>
              {matchedMedia.length === 0 ? (
                <div className="px-2 py-2 text-xs text-muted-foreground">
                  本地库未匹配到 “{query}”，可按下方前往 TMDB 发现搜索
                </div>
              ) : (
                matchedMedia.map((item) => (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() =>
                      handleNavigate(`/library?q=${encodeURIComponent(item.title)}`)
                    }
                    className="flex w-full items-center justify-between gap-3 rounded-lg px-2.5 py-2 text-left text-sm transition-colors hover:bg-accent"
                  >
                    <div className="flex min-w-0 items-center gap-2.5">
                      <div className="flex size-7 shrink-0 items-center justify-center rounded-md bg-primary/12 text-primary">
                        {item.media_type === "tv" ? (
                          <Tv className="size-3.5" />
                        ) : (
                          <Film className="size-3.5" />
                        )}
                      </div>
                      <div className="flex min-w-0 flex-col">
                        <span className="truncate font-medium">{item.title}</span>
                        <span className="truncate text-xs text-muted-foreground">
                          {item.year ?? "未知年份"} ·{" "}
                          {item.is_anime
                            ? item.media_type === "tv"
                              ? "日漫剧集"
                              : "动画电影"
                            : item.media_type === "tv"
                              ? "剧集"
                              : "电影"}
                        </span>
                      </div>
                    </div>
                    <Badge
                      variant={
                        item.subtitle_status === "missing"
                          ? "destructive"
                          : "secondary"
                      }
                      className="shrink-0"
                    >
                      {item.subtitle_status === "external"
                        ? "外挂中字"
                        : item.subtitle_status === "embedded"
                          ? "内封中字"
                          : item.subtitle_status === "llm"
                            ? "LLM 双语"
                            : item.subtitle_status === "missing"
                              ? "缺中字"
                              : "待检测"}
                    </Badge>
                  </button>
                ))
              )}

              {trimmed ? (
                <button
                  type="button"
                  onClick={() =>
                    handleNavigate(`/discover?q=${encodeURIComponent(query.trim())}`)
                  }
                  className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-2 text-left text-sm text-primary transition-colors hover:bg-primary/10"
                >
                  <span className="flex items-center gap-2">
                    <Sparkles className="size-4" />
                    去 TMDB 发现页搜索 “{query.trim()}”
                  </span>
                  <ArrowRight className="size-4" />
                </button>
              ) : null}
            </div>

            <Separator />

            {/* Quick Navigation */}
            <div className="flex flex-col gap-1">
              <div className="px-2 py-1 text-[11px] font-medium tracking-wider text-muted-foreground uppercase">
                页面导航
              </div>
              {filteredRoutes.map(({ label, desc, to, icon: Icon }) => (
                <button
                  key={to}
                  type="button"
                  onClick={() => handleNavigate(to)}
                  className="flex w-full items-center justify-between gap-3 rounded-lg px-2.5 py-2 text-left transition-colors hover:bg-accent"
                >
                  <div className="flex min-w-0 items-center gap-2.5">
                    <Icon className="size-4 shrink-0 text-muted-foreground" />
                    <div className="flex min-w-0 flex-col">
                      <span className="truncate text-sm font-medium">{label}</span>
                      <span className="truncate text-xs text-muted-foreground">
                        {desc}
                      </span>
                    </div>
                  </div>
                  <ArrowRight className="size-3.5 shrink-0 text-muted-foreground" />
                </button>
              ))}
            </div>

            <Separator />

            {/* Quick Actions */}
            <div className="flex flex-col gap-1">
              <div className="px-2 py-1 text-[11px] font-medium tracking-wider text-muted-foreground uppercase">
                快捷动作
              </div>
              <button
                type="button"
                disabled={syncMutation.isPending}
                onClick={() => syncMutation.mutate()}
                className="flex w-full items-center justify-between gap-3 rounded-lg px-2.5 py-2 text-left text-sm transition-colors hover:bg-accent disabled:opacity-50"
              >
                <span className="flex items-center gap-2.5">
                  <FolderSync className="size-4 text-primary" />
                  <span>
                    {syncMutation.isPending
                      ? "正在同步 Jellyfin 媒体库..."
                      : "立即同步 Jellyfin 媒体库"}
                  </span>
                </span>
                <Badge variant="outline">Sync</Badge>
              </button>
              <button
                type="button"
                disabled={autopilotMutation.isPending}
                onClick={() => autopilotMutation.mutate()}
                className="flex w-full items-center justify-between gap-3 rounded-lg px-2.5 py-2 text-left text-sm transition-colors hover:bg-accent disabled:opacity-50"
              >
                <span className="flex items-center gap-2.5">
                  <Wand2 className="size-4 text-primary" />
                  <span>
                    {autopilotMutation.isPending
                      ? "正在触发 Autopilot..."
                      : "手动运行一轮 Autopilot 全自动巡检"}
                  </span>
                </span>
                <Badge variant="outline">Auto</Badge>
              </button>
            </div>
          </div>
        </ScrollArea>
      </DialogContent>
    </Dialog>
  )
}
