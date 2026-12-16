import { useEffect, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Link, useSearchParams } from "react-router-dom"
import {
  ArrowDown,
  ArrowUp,
  Bot,
  Check,
  CheckCircle2,
  Download,
  FolderTree,
  HelpCircle,
  Monitor,
  Plug,
  Plus,
  RefreshCw,
  RotateCcw,
  Rss,
  Save,
  Server,
  Settings,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Trash2,
} from "lucide-react"

import {
  BentoCardHeader,
  PageHeader,
  UnderlineTabsBar,
} from "@/components/page-chrome"

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field"
import { Input } from "@/components/ui/input"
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
import { api, type AppSettings, type QualitySettings } from "@/lib/api"
import { cn } from "@/lib/utils"

const ALL_RESOLUTIONS = [
  { id: "2160p", label: "4K (2160p)", hint: "超高清 / UHD / Remux" },
  { id: "1080p", label: "1080p", hint: "全高清 / 蓝光主流" },
  { id: "720p", label: "720p", hint: "高清 / 冷门老片回落" },
  { id: "480p", label: "480p", hint: "标清 / 极老片源" },
] as const

const QUALITY_PRESETS: Array<{
  id: string
  title: string
  badge?: string
  description: string
  resolution_priority: string[]
  strict_resolution: boolean
}> = [
  {
    id: "4k_to_1080p",
    title: "4K 优先 → 回落 1080p",
    badge: "推荐",
    description: "有合格 4K 直接下 4K，没有则自动回落 1080p，屏蔽 720p/480p",
    resolution_priority: ["2160p", "1080p"],
    strict_resolution: true,
  },
  {
    id: "4k_1080p_720p",
    title: "4K → 1080p → 720p",
    description: "优先高画质，遇到冷门老片时允许继续回落至 720p",
    resolution_priority: ["2160p", "1080p", "720p"],
    strict_resolution: true,
  },
  {
    id: "1080p_only",
    title: "仅 1080p（省空间）",
    description: "不拉占空间的 4K，也不降级到 720p",
    resolution_priority: ["1080p"],
    strict_resolution: true,
  },
  {
    id: "1080p_to_720p",
    title: "1080p 优先 → 回落 720p",
    description: "日常下载 1080p，无 1080p 时自动回落 720p",
    resolution_priority: ["1080p", "720p"],
    strict_resolution: true,
  },
  {
    id: "4k_only",
    title: "仅 4K（不回落）",
    description: "宁缺毋滥，没有合格 4K 种源时暂不降级下载",
    resolution_priority: ["2160p"],
    strict_resolution: true,
  },
  {
    id: "any_highest",
    title: "不限清晰度（从高到低择优）",
    description: "按 4K → 1080p → 720p → 480p 择优，接受任意可用画质",
    resolution_priority: ["2160p", "1080p", "720p", "480p"],
    strict_resolution: false,
  },
]

function resolutionShortLabel(res: string): string {
  switch (res.toLowerCase()) {
    case "2160p":
      return "4K"
    case "1080p":
      return "1080p"
    case "720p":
      return "720p"
    case "480p":
      return "480p"
    default:
      return res
  }
}

function formatQualityKpi(q?: QualitySettings): string {
  const list = q?.resolution_priority?.length ? q.resolution_priority : ["2160p", "1080p"]
  const chain = list.map(resolutionShortLabel).join(" → ")
  return list.length === 1 && q?.strict_resolution ? `仅 ${chain}` : chain
}

function sameResolutionList(a: string[], b: string[]): boolean {
  return a.length === b.length && a.every((v, idx) => v === b[idx])
}

const DEFAULT_TEMPLATES = {
  movie_folder_template: "{title}({year})[tmdbid-{tmdb_id}]",
  movie_file_template: "{title}({year})",
  series_folder_template: "{title}({year})[tmdbid-{tmdb_id}]",
  season_folder_template: "Season{season:02}",
  episode_file_template: "{title}.S{season:02}E{episode:02}",
}

function previewTemplate(
  tpl: string,
  sample: {
    title: string
    original_title: string
    year: string
    tmdb_id: string
    season: number
    episode: number
  }
) {
  return tpl
    .replaceAll("{title}", sample.title)
    .replaceAll("{original_title}", sample.original_title)
    .replaceAll("{year}", sample.year)
    .replaceAll("{tmdb_id}", sample.tmdb_id)
    .replaceAll("{season:02}", String(sample.season).padStart(2, "0"))
    .replaceAll("{season}", String(sample.season))
    .replaceAll("{episode:02}", String(sample.episode).padStart(2, "0"))
    .replaceAll("{episode}", String(sample.episode))
}

export function SettingsPage() {
  const queryClient = useQueryClient()
  const [searchParams, setSearchParams] = useSearchParams()
  const validTabs = new Set([
    "autopilot",
    "services",
    "downloader",
    "indexers",
    "quality",
    "organizer",
    "subtitles",
  ])
  const tabParam = searchParams.get("tab") ?? "autopilot"
  const activeTab = validTabs.has(tabParam) ? tabParam : "autopilot"
  const settingsQuery = useQuery({
    queryKey: ["settings"],
    queryFn: api.getSettings,
  })
  const indexersQuery = useQuery({
    queryKey: ["indexers"],
    queryFn: api.listIndexers,
  })
  const jellyfinLibsQuery = useQuery({
    queryKey: ["jellyfin-libraries"],
    queryFn: api.listJellyfinLibraries,
    retry: false,
  })

  const [form, setForm] = useState<AppSettings | null>(null)
  const [savedSnapshot, setSavedSnapshot] = useState<string>("")
  const [showAdvanced, setShowAdvanced] = useState(false)
  const [statusMsg, setStatusMsg] = useState<{ ok: boolean; text: string } | null>(null)

  const [idxName, setIdxName] = useState("")
  const [idxKind, setIdxKind] = useState<"torznab" | "rss">("torznab")
  const [idxUrl, setIdxUrl] = useState("")
  const [idxApiKey, setIdxApiKey] = useState("")

  useEffect(() => {
    if (settingsQuery.data && !form) {
      const normalized: AppSettings = {
        ...settingsQuery.data,
        quality: settingsQuery.data.quality ?? {
          resolution_priority: ["2160p", "1080p"],
          anime_resolution_priority: [],
          strict_resolution: true,
          allow_unknown_resolution: true,
          prefer_hdr: true,
          min_seeders: 1,
        },
      }
      setForm(normalized)
      setSavedSnapshot(JSON.stringify(normalized))
    }
  }, [settingsQuery.data, form])

  const saveMutation = useMutation({
    mutationFn: (next: AppSettings) => api.saveSettings(next),
    onSuccess: (saved) => {
      setForm(saved)
      setSavedSnapshot(JSON.stringify(saved))
      queryClient.setQueryData(["settings"], saved)
      queryClient.invalidateQueries({ queryKey: ["media"] })
      setStatusMsg({ ok: true, text: "全部设置已保存并立即生效" })
    },
    onError: (err) => setStatusMsg({ ok: false, text: err.message }),
  })

  const testMutation = useMutation({
    mutationFn: (service: "tmdb" | "jellyfin" | "transmission" | "llm") =>
      api.testConnection(service, form ?? undefined),
    onSuccess: (res) => setStatusMsg({ ok: res.ok, text: res.message }),
    onError: (err) => setStatusMsg({ ok: false, text: err.message }),
  })

  const createIndexerMutation = useMutation({
    mutationFn: () =>
      api.createIndexer({
        name: idxName.trim(),
        kind: idxKind,
        url: idxUrl.trim(),
        api_key: idxApiKey.trim() || null,
      }),
    onSuccess: () => {
      setIdxName("")
      setIdxUrl("")
      setIdxApiKey("")
      queryClient.invalidateQueries({ queryKey: ["indexers"] })
      setStatusMsg({ ok: true, text: "索引源已添加" })
    },
    onError: (err) => setStatusMsg({ ok: false, text: err.message }),
  })

  const deleteIndexerMutation = useMutation({
    mutationFn: (id: number) => api.deleteIndexer(id),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["indexers"] }),
  })

  if (!form) {
    return <p className="text-sm text-muted-foreground">正在加载设置...</p>
  }

  const isDirty = savedSnapshot !== "" && JSON.stringify(form) !== savedSnapshot
  const enabledIndexers = (indexersQuery.data ?? []).filter((i) => i.enabled).length
  const totalIndexers = (indexersQuery.data ?? []).length
  const llmStatusText = (() => {
    if (!form.subtitles.llm_enabled) return "未开启"
    const extra = (form.subtitles.llm_fallback_models ?? []).filter(
      (m) => m.enabled && m.model.trim()
    ).length
    const base = form.subtitles.llm_model || "已开启"
    return extra > 0 ? `${base} +${extra}` : base
  })()

  const navItems = [
    {
      id: "autopilot",
      label: "全自动托管",
      meta: form.autopilot.enabled ? `每 ${form.autopilot.interval_minutes}m` : "已关闭",
      icon: Bot,
      tone: form.autopilot.enabled
        ? "bg-success/15 text-success"
        : "bg-muted text-muted-foreground",
    },
    {
      id: "quality",
      label: "画质偏好",
      meta: formatQualityKpi(form.quality),
      icon: Monitor,
      tone: "bg-chart-2/15 text-chart-2",
    },
    {
      id: "services",
      label: "TMDB & Jellyfin",
      meta:
        form.tmdb.api_key && form.jellyfin.url
          ? "已配置"
          : form.tmdb.api_key || form.jellyfin.url
            ? "部分配置"
            : "待配置",
      icon: Server,
      tone: "bg-chart-3/15 text-chart-3",
    },
    {
      id: "downloader",
      label: "Transmission",
      meta: form.transmission.url ? "已配置" : "待配置",
      icon: Download,
      tone: "bg-chart-5/15 text-chart-5",
    },
    {
      id: "indexers",
      label: "索引源",
      meta: `${enabledIndexers} / ${totalIndexers}`,
      icon: Rss,
      tone: "bg-chart-1/15 text-chart-1",
    },
    {
      id: "organizer",
      label: "整理与模板",
      meta: "命名与路径",
      icon: FolderTree,
      tone: "bg-chart-4/15 text-chart-4",
    },
    {
      id: "subtitles",
      label: "字幕 & LLM",
      meta: llmStatusText,
      icon: Sparkles,
      tone: form.subtitles.llm_enabled
        ? "bg-chart-6/15 text-chart-6"
        : "bg-muted text-muted-foreground",
    },
  ] as const

  const selectTab = (id: string) => {
    const next = new URLSearchParams(searchParams)
    next.set("tab", id)
    setSearchParams(next, { replace: true })
  }

  return (
    <div className="flex flex-col gap-4">
      <PageHeader
        icon={Settings}
        iconTone="bg-chart-3/15 text-chart-3 ring-chart-3/30"
        title="系统设置"
        description="统一管理全自动托管、清晰度回落、服务连接与字幕翻译引擎"
        actions={
          <div className="flex flex-wrap items-center gap-2">
            {isDirty && (
              <Badge
                variant="outline"
                className="border-warning/40 bg-warning/15 text-warning"
              >
                有未保存修改
              </Badge>
            )}
            <label className="inline-flex cursor-pointer items-center gap-2 rounded-xl border border-border/75 bg-card/75 px-3 py-1.5 text-xs font-medium text-muted-foreground backdrop-blur-sm transition-colors hover:text-foreground">
              <SlidersHorizontal className="size-3.5" />
              <span>高级配置</span>
              <Switch
                checked={showAdvanced}
                onCheckedChange={setShowAdvanced}
              />
            </label>
            <Button
              size="sm"
              variant="outline"
              className="rounded-xl"
              render={<Link to="/guide" />}
            >
              <HelpCircle data-icon="inline-start" />
              运行原理与引导
            </Button>
            <Button
              size="sm"
              variant={isDirty ? "default" : "secondary"}
              className="rounded-xl"
              disabled={saveMutation.isPending || !isDirty}
              onClick={() => saveMutation.mutate(form)}
            >
              {isDirty || saveMutation.isPending ? (
                <Save data-icon="inline-start" />
              ) : (
                <Check data-icon="inline-start" />
              )}
              {saveMutation.isPending
                ? "保存中..."
                : isDirty
                  ? "保存全部设置"
                  : "已保存"}
            </Button>
          </div>
        }
      />

      {statusMsg && (
        <Alert variant={statusMsg.ok ? "default" : "destructive"} className="rounded-2xl">
          <CheckCircle2 className="size-4" />
          <AlertTitle>{statusMsg.ok ? "操作成功" : "错误"}</AlertTitle>
          <AlertDescription>{statusMsg.text}</AlertDescription>
        </Alert>
      )}

      <Tabs
        value={activeTab}
        onValueChange={(v) => selectTab(String(v))}
        className="flex flex-col gap-4"
      >
        <UnderlineTabsBar
          value={activeTab}
          onValueChange={selectTab}
          items={navItems.map((item) => ({
            value: item.id,
            label: item.label,
            meta: item.meta,
            icon: item.icon,
          }))}
        />

        <TabsContent value="autopilot" className="mt-0">
          <Card>
            <CardHeader>
              <BentoCardHeader
                icon={Bot}
                iconTone="bg-success/15 text-success"
                title="全自动无人值守托管（Autopilot）"
                description="开启后后台按设定周期自动完成：同步 Jellyfin → 清理死种并换源重搜 → 清理重复编号字幕垃圾 → 抓缺失中字 → LLM 双语翻译兜底。"
              />
            </CardHeader>
            <CardContent className="flex flex-col gap-5">
              <div className="flex items-start gap-3 rounded-xl border border-success/30 bg-success/10 px-4 py-3">
                <ShieldCheck className="mt-0.5 size-4 shrink-0 text-success" />
                <div className="flex flex-col gap-0.5 text-xs">
                  <span className="font-medium text-foreground">
                    死种自动清理与换源重试（默认开启，无需配置）
                  </span>
                  <span className="text-muted-foreground">
                    后台每 30 秒巡检 Jellint 管理的下载任务：磁力无元数据超 30 分钟、0% 卡死超 45 分钟、中途断种超 3 小时或下载器持续报错时，自动清理并拉黑该死种哈希、顺延重搜健康种源（最多自动换源 3 次，绝不触碰已完成/做种/暂停任务）。
                  </span>
                </div>
              </div>

              <div className="grid gap-4 md:grid-cols-2">
                <div className="rounded-xl border border-border/70 bg-background/45 p-4">
                  <Field orientation="horizontal">
                    <FieldLabel htmlFor="ap-enabled">开启后台定时全自动巡检</FieldLabel>
                    <Switch
                      id="ap-enabled"
                      checked={form.autopilot.enabled}
                      onCheckedChange={(checked) =>
                        setForm({
                          ...form,
                          autopilot: { ...form.autopilot, enabled: checked },
                        })
                      }
                    />
                  </Field>
                </div>
                <div className="rounded-xl border border-border/70 bg-background/45 p-4">
                  <Field>
                    <FieldLabel htmlFor="ap-interval">巡检周期（分钟）</FieldLabel>
                    <Input
                      id="ap-interval"
                      type="number"
                      min={10}
                      max={1440}
                      value={form.autopilot.interval_minutes}
                      onChange={(e) =>
                        setForm({
                          ...form,
                          autopilot: {
                            ...form.autopilot,
                            interval_minutes: Number(e.target.value) || 60,
                          },
                        })
                      }
                    />
                    <FieldDescription>默认每 60 分钟自动跑一轮（最低 10 分钟）。</FieldDescription>
                  </Field>
                </div>
              </div>

              {showAdvanced ? (
              <div className="grid gap-3 md:grid-cols-2">
                <div className="rounded-xl border border-border/70 bg-background/45 p-4">
                  <Field orientation="horizontal">
                    <FieldLabel htmlFor="ap-sync">自动同步 Jellyfin 已有库</FieldLabel>
                    <Switch
                      id="ap-sync"
                      checked={form.autopilot.auto_sync_jellyfin}
                      onCheckedChange={(checked) =>
                        setForm({
                          ...form,
                          autopilot: { ...form.autopilot, auto_sync_jellyfin: checked },
                        })
                      }
                    />
                  </Field>
                </div>
                <div className="rounded-xl border border-border/70 bg-background/45 p-4">
                  <Field orientation="horizontal">
                    <FieldLabel htmlFor="ap-retry">自动重搜「无可用种子 / 待搜种」请求</FieldLabel>
                    <Switch
                      id="ap-retry"
                      checked={form.autopilot.auto_retry_requests}
                      onCheckedChange={(checked) =>
                        setForm({
                          ...form,
                          autopilot: { ...form.autopilot, auto_retry_requests: checked },
                        })
                      }
                    />
                  </Field>
                </div>
                <div className="rounded-xl border border-border/70 bg-background/45 p-4">
                  <Field orientation="horizontal">
                    <FieldLabel htmlFor="ap-cleanup">自动清理重复编号字幕垃圾（≥5 个）</FieldLabel>
                    <Switch
                      id="ap-cleanup"
                      checked={form.autopilot.auto_cleanup_dup_subtitles}
                      onCheckedChange={(checked) =>
                        setForm({
                          ...form,
                          autopilot: {
                            ...form.autopilot,
                            auto_cleanup_dup_subtitles: checked,
                          },
                        })
                      }
                    />
                  </Field>
                </div>
                <div className="rounded-xl border border-border/70 bg-background/45 p-4">
                  <Field orientation="horizontal">
                    <FieldLabel htmlFor="ap-sub">自动抓取缺失中文字幕（高分直过 / 灰区交 LLM）</FieldLabel>
                    <Switch
                      id="ap-sub"
                      checked={form.autopilot.auto_grab_subtitles}
                      onCheckedChange={(checked) =>
                        setForm({
                          ...form,
                          autopilot: { ...form.autopilot, auto_grab_subtitles: checked },
                        })
                      }
                    />
                  </Field>
                </div>
                <div className="rounded-xl border border-border/70 bg-background/45 p-4">
                  <Field orientation="horizontal">
                    <FieldLabel htmlFor="ap-llm">无中字时自动 LLM 双语翻译兜底（每轮 1 部）</FieldLabel>
                    <Switch
                      id="ap-llm"
                      checked={form.autopilot.auto_llm_translate_fallback}
                      onCheckedChange={(checked) =>
                        setForm({
                          ...form,
                          autopilot: {
                            ...form.autopilot,
                            auto_llm_translate_fallback: checked,
                          },
                        })
                      }
                    />
                  </Field>
                </div>
                <div className="rounded-xl border border-border/70 bg-background/45 p-4">
                  <Field orientation="horizontal">
                    <FieldLabel htmlFor="ap-organize">自动按模板整理未规范命名的已有媒体</FieldLabel>
                    <Switch
                      id="ap-organize"
                      checked={form.autopilot.auto_organize_library}
                      onCheckedChange={(checked) =>
                        setForm({
                          ...form,
                          autopilot: {
                            ...form.autopilot,
                            auto_organize_library: checked,
                          },
                        })
                      }
                    />
                  </Field>
                </div>
              </div>
              ) : (
                <p className="text-xs text-muted-foreground">
                  已按默认约定自动开启：同步 Jellyfin、重搜无种请求、清理重复编号字幕、抓取缺失中字与 LLM 兜底（自动批量整理保持关闭防误动）。
                  <button
                    type="button"
                    onClick={() => setShowAdvanced(true)}
                    className="ml-1.5 cursor-pointer text-primary underline-offset-4 hover:underline"
                  >
                    展开单项开关
                  </button>
                </p>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="services" className="mt-0 grid gap-4 md:grid-cols-2">
          <Card>
            <CardHeader>
              <CardTitle>TMDB 元数据</CardTitle>
              <CardDescription>用于发现页、海报、中文简介及剧集/番剧季信息。</CardDescription>
            </CardHeader>
            <CardContent>
              <FieldGroup>
                <Field>
                  <FieldLabel htmlFor="tmdb-key">API Key (v3)</FieldLabel>
                  <Input
                    id="tmdb-key"
                    type="password"
                    value={form.tmdb.api_key}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        tmdb: { ...form.tmdb, api_key: e.target.value },
                      })
                    }
                  />
                </Field>
                {showAdvanced && (
                <Field>
                  <FieldLabel htmlFor="tmdb-lang">语言</FieldLabel>
                  <Input
                    id="tmdb-lang"
                    value={form.tmdb.language}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        tmdb: { ...form.tmdb, language: e.target.value },
                      })
                    }
                  />
                </Field>
                )}
              </FieldGroup>
            </CardContent>
            <CardFooter>
              <Button
                variant="outline"
                onClick={() => testMutation.mutate("tmdb")}
              >
                <Plug data-icon="inline-start" />
                测试 TMDB 连接
              </Button>
            </CardFooter>
          </Card>

          <Card>
            <CardHeader>
              <CardTitle>Jellyfin 播放器</CardTitle>
              <CardDescription>同步已有媒体库状态，入库与字幕完成后自动刷新。</CardDescription>
            </CardHeader>
            <CardContent>
              <FieldGroup>
                <Field>
                  <FieldLabel htmlFor="jf-url">服务器地址</FieldLabel>
                  <Input
                    id="jf-url"
                    placeholder="http://127.0.0.1:8096"
                    value={form.jellyfin.url}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        jellyfin: { ...form.jellyfin, url: e.target.value },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="jf-key">API Key</FieldLabel>
                  <Input
                    id="jf-key"
                    type="password"
                    value={form.jellyfin.api_key}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        jellyfin: { ...form.jellyfin, api_key: e.target.value },
                      })
                    }
                  />
                </Field>
                {showAdvanced && (
                <>
                <Field>
                  <FieldLabel htmlFor="jf-prefix">Jellyfin 路径前缀（容器内）</FieldLabel>
                  <Input
                    id="jf-prefix"
                    placeholder="/media"
                    value={form.jellyfin.path_prefix}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        jellyfin: { ...form.jellyfin, path_prefix: e.target.value },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="jf-local-prefix">本机对应路径前缀</FieldLabel>
                  <Input
                    id="jf-local-prefix"
                    placeholder="/mnt/NAS/media"
                    value={form.jellyfin.local_path_prefix}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        jellyfin: {
                          ...form.jellyfin,
                          local_path_prefix: e.target.value,
                        },
                      })
                    }
                  />
                  <FieldDescription>
                    用于将 Jellyfin 报告的容器路径自动映射为本机挂载路径，以便预览和执行整理。
                  </FieldDescription>
                </Field>
                <Field orientation="horizontal">
                  <FieldLabel htmlFor="jf-refresh">整理完成后自动刷新媒体库</FieldLabel>
                  <Switch
                    id="jf-refresh"
                    checked={form.jellyfin.auto_refresh}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        jellyfin: { ...form.jellyfin, auto_refresh: checked },
                      })
                    }
                  />
                </Field>
                </>
                )}
              </FieldGroup>
            </CardContent>
            <CardFooter>
              <Button
                variant="outline"
                onClick={() => testMutation.mutate("jellyfin")}
              >
                <Plug data-icon="inline-start" />
                测试 Jellyfin 连接
              </Button>
            </CardFooter>
          </Card>

          <Card className="md:col-span-2">
            <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
              <div className="flex flex-col gap-1">
                <CardTitle>Jellyfin 媒体库排除范围</CardTitle>
                <CardDescription>
                  关闭不想同步或整理的仓库（如家庭录像、特定收藏等）。保存后重新点击「从 Jellyfin 同步已有库」，被排除仓库的条目会自动移出列表。
                </CardDescription>
              </div>
              <Button
                variant="outline"
                size="sm"
                disabled={jellyfinLibsQuery.isFetching}
                onClick={() => jellyfinLibsQuery.refetch()}
              >
                <RefreshCw data-icon="inline-start" />
                刷新仓库列表
              </Button>
            </CardHeader>
            <CardContent>
              {jellyfinLibsQuery.data && jellyfinLibsQuery.data.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>仓库名称</TableHead>
                      <TableHead>类型</TableHead>
                      <TableHead>目录路径</TableHead>
                      <TableHead className="text-right">参与同步与整理</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {jellyfinLibsQuery.data.map((lib) => {
                      const excluded = form.jellyfin.excluded_library_ids.includes(lib.id)
                      return (
                        <TableRow key={lib.id}>
                          <TableCell className="font-medium">{lib.name}</TableCell>
                          <TableCell>
                            <Badge variant="secondary">
                              {lib.collection_type ?? "mixed"}
                            </Badge>
                          </TableCell>
                          <TableCell className="max-w-md truncate font-mono text-xs text-muted-foreground">
                            {lib.locations.join(", ") || "-"}
                          </TableCell>
                          <TableCell className="text-right">
                            <div className="flex items-center justify-end gap-2">
                              <Badge variant={excluded ? "destructive" : "outline"}>
                                {excluded ? "已排除" : "已启用"}
                              </Badge>
                              <Switch
                                checked={!excluded}
                                onCheckedChange={(included) => {
                                  const prev = form.jellyfin.excluded_library_ids
                                  const next = included
                                    ? prev.filter((id) => id !== lib.id)
                                    : prev.includes(lib.id)
                                      ? prev
                                      : [...prev, lib.id]
                                  setForm({
                                    ...form,
                                    jellyfin: {
                                      ...form.jellyfin,
                                      excluded_library_ids: next,
                                    },
                                  })
                                }}
                                aria-label={`切换仓库 ${lib.name}`}
                              />
                            </div>
                          </TableCell>
                        </TableRow>
                      )
                    })}
                  </TableBody>
                </Table>
              ) : (
                <p className="text-sm text-muted-foreground">
                  {jellyfinLibsQuery.isError
                    ? `无法拉取 Jellyfin 仓库列表：${jellyfinLibsQuery.error.message}`
                    : "正在加载或尚未配置 Jellyfin。"}
                </p>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="downloader" className="mt-0">
          <Card>
            <CardHeader>
              <BentoCardHeader
                icon={Download}
                iconTone="bg-chart-5/15 text-chart-5"
                title="Transmission RPC"
                description="配置下载器连接与 Docker / 远程挂载路径映射，完成后自动硬链接入库，死种自动清理重搜。"
              />
            </CardHeader>
            <CardContent className="flex flex-col gap-4">
              <div className={cn("grid gap-4", showAdvanced ? "md:grid-cols-2" : "md:grid-cols-3")}>
                <Field>
                  <FieldLabel htmlFor="tr-url">RPC 地址</FieldLabel>
                  <Input
                    id="tr-url"
                    value={form.transmission.url}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        transmission: { ...form.transmission, url: e.target.value },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="tr-user">用户名（可选）</FieldLabel>
                  <Input
                    id="tr-user"
                    value={form.transmission.username}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        transmission: { ...form.transmission, username: e.target.value },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="tr-pass">密码（可选）</FieldLabel>
                  <Input
                    id="tr-pass"
                    type="password"
                    value={form.transmission.password}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        transmission: { ...form.transmission, password: e.target.value },
                      })
                    }
                  />
                </Field>
                {showAdvanced && (
                <>
                <Field>
                  <FieldLabel htmlFor="tr-dir">默认下载目录（Transmission 容器内路径）</FieldLabel>
                  <Input
                    id="tr-dir"
                    placeholder="/downloads/complete/jellint"
                    value={form.transmission.download_dir}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        transmission: {
                          ...form.transmission,
                          download_dir: e.target.value,
                        },
                      })
                    }
                  />
                  <FieldDescription>
                    填写 Transmission 视角下的保存目录（如 Docker 容器内的 /downloads/complete/jellint）。
                  </FieldDescription>
                </Field>
                <Field>
                  <FieldLabel htmlFor="tr-remote-prefix">Transmission 路径前缀（容器内）</FieldLabel>
                  <Input
                    id="tr-remote-prefix"
                    placeholder="/downloads"
                    value={form.transmission.remote_path_prefix ?? ""}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        transmission: {
                          ...form.transmission,
                          remote_path_prefix: e.target.value,
                        },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="tr-local-prefix">本机对应下载路径前缀</FieldLabel>
                  <Input
                    id="tr-local-prefix"
                    placeholder="/mnt/NAS/download/tr"
                    value={form.transmission.local_path_prefix ?? ""}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        transmission: {
                          ...form.transmission,
                          local_path_prefix: e.target.value,
                        },
                      })
                    }
                  />
                  <FieldDescription>
                    用于把 Transmission 报告的下载目录映射为本机挂载路径，完成后自动硬链接或复制入库。
                  </FieldDescription>
                </Field>
                </>
                )}
              </div>
              {!showAdvanced && (
                <p className="text-xs text-muted-foreground">
                  下载目录与容器路径映射已按当前配置生效（{form.transmission.download_dir || "默认目录"}）。
                  <button
                    type="button"
                    onClick={() => setShowAdvanced(true)}
                    className="ml-1.5 cursor-pointer text-primary underline-offset-4 hover:underline"
                  >
                    修改路径映射
                  </button>
                </p>
              )}
            </CardContent>
            <CardFooter>
              <Button
                variant="outline"
                onClick={() => testMutation.mutate("transmission")}
              >
                <Plug data-icon="inline-start" />
                测试 Transmission 连接
              </Button>
            </CardFooter>
          </Card>
        </TabsContent>

        <TabsContent value="indexers" className="mt-0 flex flex-col gap-4">
          <Card>
            <CardHeader>
              <CardTitle>添加索引源</CardTitle>
              <CardDescription>
                支持 Prowlarr / Jackett 的 Torznab 地址，或直接添加蜜柑计划 (Mikan) / Nyaa / 动漫花园的 RSS 订阅链接。
              </CardDescription>
            </CardHeader>
            <CardContent>
              <FieldGroup className="grid gap-4 md:grid-cols-2">
                <Field>
                  <FieldLabel htmlFor="idx-name">名称</FieldLabel>
                  <Input
                    id="idx-name"
                    placeholder="例如：Prowlarr All / Mikan 番剧"
                    value={idxName}
                    onChange={(e) => setIdxName(e.target.value)}
                  />
                </Field>
                <Field>
                  <FieldLabel>类型</FieldLabel>
                  <Select
                    value={idxKind}
                    onValueChange={(v) => {
                      if (v === "torznab" || v === "rss") setIdxKind(v)
                    }}
                  >
                    <SelectTrigger className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectGroup>
                        <SelectItem value="torznab">Torznab (Prowlarr / Jackett)</SelectItem>
                        <SelectItem value="rss">RSS Feed (Mikan / Nyaa / DMHY)</SelectItem>
                      </SelectGroup>
                    </SelectContent>
                  </Select>
                </Field>
                <Field>
                  <FieldLabel htmlFor="idx-url">URL</FieldLabel>
                  <Input
                    id="idx-url"
                    placeholder="http://prowlarr:9696/1/api"
                    value={idxUrl}
                    onChange={(e) => setIdxUrl(e.target.value)}
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="idx-key">API Key（仅 Torznab 需要）</FieldLabel>
                  <Input
                    id="idx-key"
                    type="password"
                    value={idxApiKey}
                    onChange={(e) => setIdxApiKey(e.target.value)}
                  />
                </Field>
              </FieldGroup>
            </CardContent>
            <CardFooter>
              <Button
                disabled={!idxName.trim() || !idxUrl.trim() || createIndexerMutation.isPending}
                onClick={() => createIndexerMutation.mutate()}
              >
                <Plus data-icon="inline-start" />
                添加索引源
              </Button>
            </CardFooter>
          </Card>

          <Card>
            <CardHeader>
              <CardTitle>已配置的索引源</CardTitle>
            </CardHeader>
            <CardContent>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>名称</TableHead>
                    <TableHead>类型</TableHead>
                    <TableHead>地址</TableHead>
                    <TableHead className="text-right">操作</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {(indexersQuery.data ?? []).map((idx) => (
                    <TableRow key={idx.id}>
                      <TableCell className="font-medium">{idx.name}</TableCell>
                      <TableCell>
                        <Badge variant="secondary">{idx.kind}</Badge>
                      </TableCell>
                      <TableCell className="max-w-md truncate font-mono text-xs text-muted-foreground">
                        {idx.url}
                      </TableCell>
                      <TableCell className="text-right">
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          onClick={() => deleteIndexerMutation.mutate(idx.id)}
                          aria-label="删除索引源"
                        >
                          <Trash2 />
                        </Button>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent
          value="organizer"
          className={cn("mt-0 grid gap-4", showAdvanced && "lg:grid-cols-2")}
        >
          <Card>
            <CardHeader>
              <CardTitle>媒体库目录</CardTitle>
              <CardDescription>
                默认启用硬链接整理并按 Jellyfin 推荐命名（[tmdbid-xxx] / Season01）归档，不占双倍空间。
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-4">
              <FieldGroup>
                <Field>
                  <FieldLabel htmlFor="dir-movies">电影目录</FieldLabel>
                  <Input
                    id="dir-movies"
                    value={form.organizer.movies_dir}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        organizer: { ...form.organizer, movies_dir: e.target.value },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="dir-series">剧集目录</FieldLabel>
                  <Input
                    id="dir-series"
                    value={form.organizer.series_dir}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        organizer: { ...form.organizer, series_dir: e.target.value },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="dir-anime">日漫目录</FieldLabel>
                  <Input
                    id="dir-anime"
                    value={form.organizer.anime_dir}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        organizer: { ...form.organizer, anime_dir: e.target.value },
                      })
                    }
                  />
                </Field>
                {showAdvanced && (
                <Field orientation="horizontal">
                  <FieldLabel htmlFor="opt-hardlink">优先使用硬链接（不占双倍空间且不影响保种）</FieldLabel>
                  <Switch
                    id="opt-hardlink"
                    checked={form.organizer.prefer_hardlink}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        organizer: { ...form.organizer, prefer_hardlink: checked },
                      })
                    }
                  />
                </Field>
                )}
              </FieldGroup>
              {!showAdvanced && (
                <p className="text-xs text-muted-foreground">
                  已启用默认约定：硬链接优先 + 标准 Jellyfin 目录/集号命名模板。
                  <button
                    type="button"
                    onClick={() => setShowAdvanced(true)}
                    className="ml-1.5 cursor-pointer text-primary underline-offset-4 hover:underline"
                  >
                    自定义命名模板
                  </button>
                </p>
              )}
            </CardContent>
          </Card>

          {showAdvanced && (
          <Card>
            <CardHeader>
              <CardTitle>自定义命名模板</CardTitle>
              <CardDescription>
                可用变量：{"{title}"}、{"{original_title}"}、{"{year}"}、{"{tmdb_id}"}、{"{season:02}"}、{"{episode:02}"}。保存后立即刷新全部建议路径。
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-4">
              <FieldGroup>
                <Field>
                  <FieldLabel htmlFor="tpl-movie-folder">电影文件夹模板</FieldLabel>
                  <Input
                    id="tpl-movie-folder"
                    value={form.organizer.movie_folder_template}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        organizer: {
                          ...form.organizer,
                          movie_folder_template: e.target.value,
                        },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="tpl-movie-file">电影文件名模板（不含扩展名）</FieldLabel>
                  <Input
                    id="tpl-movie-file"
                    value={form.organizer.movie_file_template}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        organizer: {
                          ...form.organizer,
                          movie_file_template: e.target.value,
                        },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="tpl-series-folder">剧集 / 日漫文件夹模板</FieldLabel>
                  <Input
                    id="tpl-series-folder"
                    value={form.organizer.series_folder_template}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        organizer: {
                          ...form.organizer,
                          series_folder_template: e.target.value,
                        },
                      })
                    }
                  />
                </Field>
                <div className="grid gap-4 sm:grid-cols-2">
                  <Field>
                    <FieldLabel htmlFor="tpl-season-folder">季目录模板</FieldLabel>
                    <Input
                      id="tpl-season-folder"
                      value={form.organizer.season_folder_template}
                      onChange={(e) =>
                        setForm({
                          ...form,
                          organizer: {
                            ...form.organizer,
                            season_folder_template: e.target.value,
                          },
                        })
                      }
                    />
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="tpl-ep-file">单集文件名模板</FieldLabel>
                    <Input
                      id="tpl-ep-file"
                      value={form.organizer.episode_file_template}
                      onChange={(e) =>
                        setForm({
                          ...form,
                          organizer: {
                            ...form.organizer,
                            episode_file_template: e.target.value,
                          },
                        })
                      }
                    />
                  </Field>
                </div>
              </FieldGroup>

              <div className="flex flex-col gap-1.5 rounded-lg border bg-muted/40 p-3 font-mono text-xs">
                <span className="font-sans text-xs font-medium text-muted-foreground">
                  实时效果预览
                </span>
                <span className="break-all">
                  电影：{form.organizer.movies_dir}/
                  {previewTemplate(form.organizer.movie_folder_template, {
                    title: "龙猫",
                    original_title: "となりのトトロ",
                    year: "1988",
                    tmdb_id: "8392",
                    season: 1,
                    episode: 1,
                  })}
                  /
                  {previewTemplate(form.organizer.movie_file_template, {
                    title: "龙猫",
                    original_title: "となりのトトロ",
                    year: "1988",
                    tmdb_id: "8392",
                    season: 1,
                    episode: 1,
                  })}
                  .mkv
                </span>
                <span className="break-all">
                  剧集：{form.organizer.series_dir}/
                  {previewTemplate(form.organizer.series_folder_template, {
                    title: "黑镜",
                    original_title: "Black Mirror",
                    year: "2011",
                    tmdb_id: "42009",
                    season: 1,
                    episode: 1,
                  })}
                  /
                  {previewTemplate(form.organizer.season_folder_template, {
                    title: "黑镜",
                    original_title: "Black Mirror",
                    year: "2011",
                    tmdb_id: "42009",
                    season: 1,
                    episode: 1,
                  })}
                  /
                  {previewTemplate(form.organizer.episode_file_template, {
                    title: "黑镜",
                    original_title: "Black Mirror",
                    year: "2011",
                    tmdb_id: "42009",
                    season: 1,
                    episode: 1,
                  })}
                  .mkv
                </span>
              </div>
            </CardContent>
            <CardFooter>
              <Button
                variant="outline"
                onClick={() =>
                  setForm({
                    ...form,
                    organizer: { ...form.organizer, ...DEFAULT_TEMPLATES },
                  })
                }
              >
                <RotateCcw data-icon="inline-start" />
                恢复默认模板
              </Button>
            </CardFooter>
          </Card>
          )}
        </TabsContent>

        <TabsContent
          value="subtitles"
          className={cn("mt-0 grid gap-4", showAdvanced && "md:grid-cols-2")}
        >
          {showAdvanced && (
          <Card>
            <CardHeader>
              <CardTitle>内置字幕源（替代 Bazarr）</CardTitle>
              <CardDescription>
                优先检测内封中字避免覆盖特效番剧字幕，缺失时再调用中文与动漫字幕源。
              </CardDescription>
            </CardHeader>
            <CardContent>
              <FieldGroup>
                <Field orientation="horizontal">
                  <FieldLabel htmlFor="sub-auto">定时自动搜索并抓取缺失字幕</FieldLabel>
                  <Switch
                    id="sub-auto"
                    checked={form.subtitles.auto_download}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, auto_download: checked },
                      })
                    }
                  />
                </Field>
                <Field orientation="horizontal">
                  <FieldLabel htmlFor="sub-timing-check">
                    下载前离线时间轴对比校验（5.1 中置人声 / PGS 并发赛马）
                  </FieldLabel>
                  <Switch
                    id="sub-timing-check"
                    checked={form.subtitles.timing_validation_enabled ?? true}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        subtitles: {
                          ...form.subtitles,
                          timing_validation_enabled: checked,
                        },
                      })
                    }
                  />
                </Field>
                <Field orientation="horizontal">
                  <FieldLabel htmlFor="sub-timing-shift">
                    自动纠偏（全局平移 / 帧率缩放 / 剪辑跳变分段对齐）
                  </FieldLabel>
                  <Switch
                    id="sub-timing-shift"
                    checked={form.subtitles.timing_auto_shift ?? true}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, timing_auto_shift: checked },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="sub-min-score">自动抓取最低分数阈值</FieldLabel>
                  <Input
                    id="sub-min-score"
                    type="number"
                    min={0}
                    max={200}
                    value={form.subtitles.min_auto_score}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        subtitles: {
                          ...form.subtitles,
                          min_auto_score: Number(e.target.value) || 0,
                        },
                      })
                    }
                  />
                  <FieldDescription>
                    仅自动下载评分达到或超过此分数的最高分字幕（默认 80 分；后台每 30 分钟自动巡检，也可在媒体库一键触发）。
                  </FieldDescription>
                </Field>
                <Field orientation="horizontal">
                  <FieldLabel htmlFor="sub-skip-embedded">
                    检测到内封中字时跳过外挂下载
                  </FieldLabel>
                  <Switch
                    id="sub-skip-embedded"
                    checked={form.subtitles.skip_if_embedded_chinese}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        subtitles: {
                          ...form.subtitles,
                          skip_if_embedded_chinese: checked,
                        },
                      })
                    }
                  />
                </Field>
                <Field orientation="horizontal">
                  <FieldLabel htmlFor="sub-opencc">
                    繁中字幕自动转简中（OpenCC，特别适合 R3Sub 港台官中）
                  </FieldLabel>
                  <Switch
                    id="sub-opencc"
                    checked={form.subtitles.convert_trad_to_simp ?? true}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        subtitles: {
                          ...form.subtitles,
                          convert_trad_to_simp: checked,
                        },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="sub-opensub">
                    OpenSubtitles REST v1 API Key（自动排除 AI/机翻字幕）
                  </FieldLabel>
                  <Input
                    id="sub-opensub"
                    type="password"
                    placeholder="在 opensubtitles.com 免费申请 API Key"
                    value={form.subtitles.opensubtitles_api_key}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        subtitles: {
                          ...form.subtitles,
                          opensubtitles_api_key: e.target.value,
                        },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="sub-subdl">SubDL API Key</FieldLabel>
                  <Input
                    id="sub-subdl"
                    type="password"
                    value={form.subtitles.subdl_api_key}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, subdl_api_key: e.target.value },
                      })
                    }
                  />
                  <FieldDescription>
                    TsukiHime（日漫字幕组原轨）、R3Sub（港台蓝光/流媒体官中）、AnimeTosho 均已内置且免 Key 开箱即用。
                  </FieldDescription>
                </Field>
              </FieldGroup>
            </CardContent>
          </Card>
          )}

          <Card>
            <CardHeader>
              <CardTitle>LLM 上下文双语 ASS 翻译</CardTitle>
              <CardDescription>
                借鉴 finalpi/bazarr：自动清洗日漫 ASS 矢量/特效标牌，输出 1080p 双语 .llm.zh-Hans.ass 与顶部文化注释。
              </CardDescription>
            </CardHeader>
            <CardContent>
              <FieldGroup>
                <Field orientation="horizontal">
                  <FieldLabel htmlFor="llm-enabled">启用 LLM 兜底翻译</FieldLabel>
                  <Switch
                    id="llm-enabled"
                    checked={form.subtitles.llm_enabled}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, llm_enabled: checked },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="llm-url">OpenAI 兼容 / Ollama Base URL</FieldLabel>
                  <Input
                    id="llm-url"
                    value={form.subtitles.llm_base_url}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, llm_base_url: e.target.value },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="llm-key">API Key</FieldLabel>
                  <Input
                    id="llm-key"
                    type="password"
                    value={form.subtitles.llm_api_key}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, llm_api_key: e.target.value },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="llm-model">主力模型名称</FieldLabel>
                  <Input
                    id="llm-model"
                    placeholder="如 gpt-4o-mini / auto:translate（多个同源模型可用逗号分隔）"
                    value={form.subtitles.llm_model}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, llm_model: e.target.value },
                      })
                    }
                  />
                  <FieldDescription>
                    支持逗号分隔多个同源模型，或在下方「多模型翻译池」添加带独立地址或 API Key 的备用模型。
                  </FieldDescription>
                </Field>

                {/* Multi-model Translation Pool */}
                <div className="flex flex-col gap-3 rounded-xl border border-border/70 bg-background/45 p-3.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-col gap-0.5">
                      <span className="text-sm font-medium text-foreground">
                        多模型翻译池（{(form.subtitles.llm_fallback_models ?? []).length} 个扩展模型）
                      </span>
                      <span className="text-xs text-muted-foreground">
                        每个模型独立计算 429 限流冷却；单个模型限流或报错时自动无缝切换下一个可用模型。
                      </span>
                    </div>
                    <div className="flex flex-wrap items-center gap-2">
                      <Select
                        value={form.subtitles.llm_routing_strategy || "failover"}
                        onValueChange={(v) =>
                          setForm({
                            ...form,
                            subtitles: {
                              ...form.subtitles,
                              llm_routing_strategy: String(v ?? "failover"),
                            },
                          })
                        }
                      >
                        <SelectTrigger className="h-8 w-36 rounded-lg bg-card/80 text-xs">
                          <SelectValue>
                            {form.subtitles.llm_routing_strategy === "round_robin"
                              ? "轮询分摊 RPM"
                              : "主备自动切换"}
                          </SelectValue>
                        </SelectTrigger>
                        <SelectContent>
                          <SelectGroup>
                            <SelectItem value="failover">主备自动切换（推荐）</SelectItem>
                            <SelectItem value="round_robin">轮询分摊 RPM</SelectItem>
                          </SelectGroup>
                        </SelectContent>
                      </Select>
                      <Button
                        type="button"
                        size="sm"
                        variant="secondary"
                        className="rounded-lg"
                        onClick={() =>
                          setForm({
                            ...form,
                            subtitles: {
                              ...form.subtitles,
                              llm_fallback_models: [
                                ...(form.subtitles.llm_fallback_models ?? []),
                                {
                                  name: "",
                                  base_url: "",
                                  api_key: "",
                                  model: "",
                                  enabled: true,
                                },
                              ],
                            },
                          })
                        }
                      >
                        <Plus data-icon="inline-start" />
                        添加模型
                      </Button>
                    </div>
                  </div>

                  {(form.subtitles.llm_fallback_models ?? []).length > 0 ? (
                    <div className="flex flex-col gap-2.5">
                      {(form.subtitles.llm_fallback_models ?? []).map((prof, idx) => {
                        const list = form.subtitles.llm_fallback_models ?? []
                        const updateItem = (patch: Partial<typeof prof>) => {
                          const next = list.map((it, i) =>
                            i === idx ? { ...it, ...patch } : it
                          )
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, llm_fallback_models: next },
                          })
                        }
                        const moveItem = (delta: -1 | 1) => {
                          const target = idx + delta
                          if (target < 0 || target >= list.length) return
                          const next = [...list]
                          const [picked] = next.splice(idx, 1)
                          next.splice(target, 0, picked)
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, llm_fallback_models: next },
                          })
                        }
                        const removeItem = () => {
                          setForm({
                            ...form,
                            subtitles: {
                              ...form.subtitles,
                              llm_fallback_models: list.filter((_, i) => i !== idx),
                            },
                          })
                        }
                        return (
                          <div
                            key={idx}
                            className="flex flex-col gap-2.5 rounded-xl border border-border/70 bg-card/85 p-3"
                          >
                            <div className="flex flex-wrap items-center justify-between gap-2">
                              <div className="flex min-w-0 flex-1 items-center gap-2">
                                <Badge variant="secondary" className="shrink-0 tabular-nums">
                                  备用 #{idx + 1}
                                </Badge>
                                <Input
                                  placeholder="备注名称（选填，如 DeepSeek / 本地 Ollama）"
                                  value={prof.name}
                                  onChange={(e) => updateItem({ name: e.target.value })}
                                  className="h-8 max-w-xs text-xs"
                                />
                              </div>
                              <div className="flex items-center gap-1">
                                <Switch
                                  checked={prof.enabled}
                                  onCheckedChange={(checked) =>
                                    updateItem({ enabled: checked })
                                  }
                                  aria-label="启用该模型"
                                />
                                <Button
                                  type="button"
                                  size="icon-sm"
                                  variant="ghost"
                                  disabled={idx === 0}
                                  aria-label="上移优先级"
                                  onClick={() => moveItem(-1)}
                                >
                                  <ArrowUp />
                                </Button>
                                <Button
                                  type="button"
                                  size="icon-sm"
                                  variant="ghost"
                                  disabled={idx === list.length - 1}
                                  aria-label="下移优先级"
                                  onClick={() => moveItem(1)}
                                >
                                  <ArrowDown />
                                </Button>
                                <Button
                                  type="button"
                                  size="icon-sm"
                                  variant="ghost"
                                  aria-label="删除模型"
                                  onClick={removeItem}
                                >
                                  <Trash2 />
                                </Button>
                              </div>
                            </div>
                            <div className="grid gap-2.5 sm:grid-cols-3">
                              <div className="flex flex-col gap-1">
                                <span className="text-[11px] font-medium text-muted-foreground">
                                  模型名称 *
                                </span>
                                <Input
                                  placeholder="如 deepseek-chat / gemini-2.5-flash"
                                  value={prof.model}
                                  onChange={(e) => updateItem({ model: e.target.value })}
                                  className="h-8 text-xs"
                                />
                              </div>
                              <div className="flex flex-col gap-1">
                                <span className="text-[11px] font-medium text-muted-foreground">
                                  独立 Base URL（留空沿用主力）
                                </span>
                                <Input
                                  placeholder="留空则沿用上方主力 Base URL"
                                  value={prof.base_url}
                                  onChange={(e) => updateItem({ base_url: e.target.value })}
                                  className="h-8 text-xs"
                                />
                              </div>
                              <div className="flex flex-col gap-1">
                                <span className="text-[11px] font-medium text-muted-foreground">
                                  独立 API Key（留空沿用主力）
                                </span>
                                <Input
                                  type="password"
                                  placeholder="留空则沿用上方主力 API Key"
                                  value={prof.api_key}
                                  onChange={(e) => updateItem({ api_key: e.target.value })}
                                  className="h-8 text-xs"
                                />
                              </div>
                            </div>
                          </div>
                        )
                      })}
                    </div>
                  ) : (
                    <p className="text-xs text-muted-foreground">
                      暂未添加额外模型。点击右上角「添加模型」即可接入多个免费/备用模型，避免单个模型限流中断翻译。
                    </p>
                  )}
                </div>
                {showAdvanced ? (
                <>
                <Field orientation="horizontal">
                  <FieldLabel htmlFor="llm-bilingual">输出 1080p 双语样式化 ASS</FieldLabel>
                  <Switch
                    id="llm-bilingual"
                    checked={form.subtitles.llm_bilingual_ass}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, llm_bilingual_ass: checked },
                      })
                    }
                  />
                </Field>
                <Field orientation="horizontal">
                  <FieldLabel htmlFor="llm-notes">启用顶部字幕组风格文化/双关注释</FieldLabel>
                  <Switch
                    id="llm-notes"
                    checked={form.subtitles.llm_cultural_notes}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, llm_cultural_notes: checked },
                      })
                    }
                  />
                </Field>
                <Field orientation="horizontal">
                  <FieldLabel htmlFor="llm-review">启用模糊灰区 LLM 智能审核（搜种 / 字幕）</FieldLabel>
                  <Switch
                    id="llm-review"
                    checked={form.subtitles.llm_review_enabled}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, llm_review_enabled: checked },
                      })
                    }
                  />
                </Field>
                <div className="grid gap-4 sm:grid-cols-2">
                  <Field>
                    <FieldLabel htmlFor="llm-min-score">灰区最低送审阈值</FieldLabel>
                    <Input
                      id="llm-min-score"
                      type="number"
                      min={0}
                      max={100}
                      value={form.subtitles.llm_review_min_score}
                      onChange={(e) =>
                        setForm({
                          ...form,
                          subtitles: {
                            ...form.subtitles,
                            llm_review_min_score: Number(e.target.value) || 0,
                          },
                        })
                      }
                    />
                    <FieldDescription>低于此分代码直接淘汰，不调用 LLM</FieldDescription>
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="llm-accept-score">高置信免审放行阈值</FieldLabel>
                    <Input
                      id="llm-accept-score"
                      type="number"
                      min={0}
                      max={100}
                      value={form.subtitles.llm_auto_accept_score}
                      onChange={(e) =>
                        setForm({
                          ...form,
                          subtitles: {
                            ...form.subtitles,
                            llm_auto_accept_score: Number(e.target.value) || 0,
                          },
                        })
                      }
                    />
                    <FieldDescription>达到此分代码直接放行，0 次 LLM 调用</FieldDescription>
                  </Field>
                </div>

                <Field orientation="horizontal">
                  <FieldLabel htmlFor="llm-cb-enabled">开启 LLM 429 熔断保护</FieldLabel>
                  <Switch
                    id="llm-cb-enabled"
                    checked={form.subtitles.llm_circuit_breaker_enabled}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        subtitles: {
                          ...form.subtitles,
                          llm_circuit_breaker_enabled: checked,
                        },
                      })
                    }
                  />
                </Field>
                <div className="grid gap-4 sm:grid-cols-2">
                  <Field>
                    <FieldLabel htmlFor="llm-cooldown">429 默认熔断冷却（秒）</FieldLabel>
                    <Input
                      id="llm-cooldown"
                      type="number"
                      min={15}
                      max={3600}
                      value={form.subtitles.llm_cooldown_seconds}
                      onChange={(e) =>
                        setForm({
                          ...form,
                          subtitles: {
                            ...form.subtitles,
                            llm_cooldown_seconds: Number(e.target.value) || 300,
                          },
                        })
                      }
                    />
                    <FieldDescription>
                      若上游返回 Retry-After / retryAtMs 将自动采用精确恢复时间；冷却期自动降级离线验轴或保存翻译断点
                    </FieldDescription>
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="llm-interval">LLM 请求最小间隔（毫秒）</FieldLabel>
                    <Input
                      id="llm-interval"
                      type="number"
                      min={0}
                      max={30000}
                      step={500}
                      value={form.subtitles.llm_min_interval_ms}
                      onChange={(e) =>
                        setForm({
                          ...form,
                          subtitles: {
                            ...form.subtitles,
                            llm_min_interval_ms: Math.max(0, Number(e.target.value) || 0),
                          },
                        })
                      }
                    />
                    <FieldDescription>
                      相邻两次 LLM 调用的限流间隔（默认 2000ms），设为 0 关闭节流
                    </FieldDescription>
                  </Field>
                </div>
                </>
                ) : (
                  <p className="text-xs text-muted-foreground">
                    已启用内置字幕约定：自动搜索多平台中字 + Kitsunekko 日语源、离线时间轴验轴纠偏、保留繁体不转换、双语样式 ASS 输出与 429 自动熔断保护。
                    <button
                      type="button"
                      onClick={() => setShowAdvanced(true)}
                      className="ml-1.5 cursor-pointer text-primary underline-offset-4 hover:underline"
                    >
                      展开字幕源与阈值微调
                    </button>
                  </p>
                )}
              </FieldGroup>
            </CardContent>
            <CardFooter className="flex flex-wrap gap-2">
              <Button
                variant="outline"
                onClick={() => testMutation.mutate("llm")}
              >
                <Plug data-icon="inline-start" />
                测试 LLM 接口
              </Button>
            </CardFooter>
          </Card>
        </TabsContent>

        <TabsContent value="quality" className="mt-0">
          {(() => {
            const quality = form.quality
            const updateQuality = (patch: Partial<QualitySettings>) =>
              setForm({
                ...form,
                quality: { ...quality, ...patch },
              })

            const toggleRes = (
              field: "resolution_priority" | "anime_resolution_priority",
              resId: string,
              enabled: boolean
            ) => {
              const curr = quality[field]
              if (enabled) {
                if (curr.includes(resId)) return
                updateQuality({ [field]: [...curr, resId] })
              } else {
                const next = curr.filter((r) => r !== resId)
                // Main list must keep at least 1 resolution
                if (field === "resolution_priority" && next.length === 0) return
                updateQuality({ [field]: next })
              }
            }

            const moveRes = (
              field: "resolution_priority" | "anime_resolution_priority",
              resId: string,
              dir: -1 | 1
            ) => {
              const curr = [...quality[field]]
              const idx = curr.indexOf(resId)
              if (idx < 0) return
              const target = idx + dir
              if (target < 0 || target >= curr.length) return
              const tmp = curr[idx]
              curr[idx] = curr[target]
              curr[target] = tmp
              updateQuality({ [field]: curr })
            }

            const animeCustomEnabled = quality.anime_resolution_priority.length > 0

            const renderPriorityEditor = (
              field: "resolution_priority" | "anime_resolution_priority"
            ) => {
              const activeList = quality[field]
              const ordered = [
                ...activeList
                  .map((id) => ALL_RESOLUTIONS.find((r) => r.id === id))
                  .filter((x): x is (typeof ALL_RESOLUTIONS)[number] => Boolean(x)),
                ...ALL_RESOLUTIONS.filter((r) => !activeList.includes(r.id)),
              ]

              return (
                <div className="flex flex-col gap-2">
                  {ordered.map((res) => {
                    const rank = activeList.indexOf(res.id)
                    const isEnabled = rank >= 0
                    return (
                      <div
                        key={res.id}
                        className={cn(
                          "flex items-center justify-between gap-3 rounded-xl border px-3.5 py-2.5 transition-colors",
                          isEnabled
                            ? "border-border/80 bg-background/55"
                            : "border-border/45 bg-muted/20 opacity-70"
                        )}
                      >
                        <div className="flex min-w-0 items-center gap-3">
                          <Badge
                            variant={isEnabled ? "default" : "outline"}
                            className="w-12 justify-center tabular-nums"
                          >
                            {isEnabled ? `#${rank + 1}` : "禁用"}
                          </Badge>
                          <div className="flex min-w-0 flex-col">
                            <span className="text-sm font-medium">{res.label}</span>
                            <span className="truncate text-xs text-muted-foreground">
                              {res.hint}
                            </span>
                          </div>
                        </div>
                        <div className="flex shrink-0 items-center gap-1.5">
                          <Button
                            type="button"
                            size="icon-sm"
                            variant="ghost"
                            disabled={!isEnabled || rank === 0}
                            aria-label={`提高 ${res.label} 优先级`}
                            onClick={() => moveRes(field, res.id, -1)}
                          >
                            <ArrowUp />
                          </Button>
                          <Button
                            type="button"
                            size="icon-sm"
                            variant="ghost"
                            disabled={!isEnabled || rank === activeList.length - 1}
                            aria-label={`降低 ${res.label} 优先级`}
                            onClick={() => moveRes(field, res.id, 1)}
                          >
                            <ArrowDown />
                          </Button>
                          <Switch
                            checked={isEnabled}
                            disabled={
                              field === "resolution_priority" &&
                              isEnabled &&
                              activeList.length <= 1
                            }
                            onCheckedChange={(checked) =>
                              toggleRes(field, res.id, checked)
                            }
                          />
                        </div>
                      </div>
                    )
                  })}
                </div>
              )
            }

            return (
              <div className={cn("grid gap-5", showAdvanced && "lg:grid-cols-12")}>
                <Card className={cn(showAdvanced && "lg:col-span-7")}>
                  <CardHeader>
                    <BentoCardHeader
                      icon={Monitor}
                      iconTone="bg-chart-2/15 text-chart-2"
                      title="清晰度优先级与自动回落"
                      description="搜种与自动推种按优先级择优：首选清晰度不存在或死种时，自动顺延到下一档位。"
                      action={
                        <Badge variant="secondary" className="tabular-nums">
                          {formatQualityKpi(quality)}
                        </Badge>
                      }
                    />
                  </CardHeader>
                  <CardContent className="flex flex-col gap-5">
                    <div className="flex flex-col gap-2">
                      <span className="text-xs font-medium text-muted-foreground">
                        快捷方案（点击即切换）
                      </span>
                      <div
                        className={cn(
                          "grid gap-2.5 sm:grid-cols-2",
                          !showAdvanced && "lg:grid-cols-3"
                        )}
                      >
                        {QUALITY_PRESETS.map((preset) => {
                          const isSelected =
                            sameResolutionList(
                              quality.resolution_priority,
                              preset.resolution_priority
                            ) && quality.strict_resolution === preset.strict_resolution
                          return (
                            <button
                              key={preset.id}
                              type="button"
                              onClick={() =>
                                updateQuality({
                                  resolution_priority: [...preset.resolution_priority],
                                  strict_resolution: preset.strict_resolution,
                                })
                              }
                              className={cn(
                                "flex flex-col gap-1 rounded-xl border p-3 text-left transition-colors",
                                isSelected
                                  ? "border-primary/60 bg-primary/10 ring-1 ring-primary/30"
                                  : "border-border/70 bg-background/45 hover:border-border hover:bg-accent/40"
                              )}
                            >
                              <div className="flex items-center justify-between gap-2">
                                <span className="text-sm font-medium">{preset.title}</span>
                                {preset.badge && (
                                  <Badge variant="secondary" className="text-[10px]">
                                    {preset.badge}
                                  </Badge>
                                )}
                              </div>
                              <span className="text-xs text-muted-foreground">
                                {preset.description}
                              </span>
                            </button>
                          )
                        })}
                      </div>
                    </div>

                    {showAdvanced ? (
                    <div className="flex flex-col gap-2">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-xs font-medium text-muted-foreground">
                          自定义清晰度顺延顺序（上方优先，没有则依次向下回落）
                        </span>
                        <span className="text-xs text-muted-foreground tabular-nums">
                          已选 {quality.resolution_priority.length} 档
                        </span>
                      </div>
                      {renderPriorityEditor("resolution_priority")}
                    </div>
                    ) : (
                      <p className="text-xs text-muted-foreground">
                        已按默认约定启用：同清晰度优先 HDR/DV、最低做种 ≥1（死种自动回落下一档）、允许老片无标分辨率保底。
                        <button
                          type="button"
                          onClick={() => setShowAdvanced(true)}
                          className="ml-1.5 cursor-pointer text-primary underline-offset-4 hover:underline"
                        >
                          自定义排序与日漫单独设置
                        </button>
                      </p>
                    )}
                  </CardContent>
                </Card>

                {showAdvanced && (
                <div className="flex flex-col gap-5 lg:col-span-5">
                  <Card>
                    <CardHeader>
                      <BentoCardHeader
                        icon={SlidersHorizontal}
                        iconTone="bg-chart-4/15 text-chart-4"
                        title="筛选与健康度细则"
                        description="控制是否拒绝列表外低画质、HDR 偏好与死种自动回落阈值。"
                      />
                    </CardHeader>
                    <CardContent>
                      <FieldGroup>
                        <Field orientation="horizontal">
                          <div className="flex flex-col gap-0.5">
                            <FieldLabel htmlFor="q-strict">严格拒绝列表外清晰度</FieldLabel>
                            <FieldDescription>
                              开启后只接受左侧启用的清晰度（例如选 4K → 1080p 时自动过滤 720p/480p）
                            </FieldDescription>
                          </div>
                          <Switch
                            id="q-strict"
                            checked={quality.strict_resolution}
                            onCheckedChange={(checked) =>
                              updateQuality({ strict_resolution: checked })
                            }
                          />
                        </Field>

                        <Field orientation="horizontal">
                          <div className="flex flex-col gap-0.5">
                            <FieldLabel htmlFor="q-unknown">允许未标注清晰度的老片保底</FieldLabel>
                            <FieldDescription>
                              部分老电影/全季蓝光合集标题未写 1080p，开启后排在已选清晰度之后作为保底
                            </FieldDescription>
                          </div>
                          <Switch
                            id="q-unknown"
                            checked={quality.allow_unknown_resolution}
                            onCheckedChange={(checked) =>
                              updateQuality({ allow_unknown_resolution: checked })
                            }
                          />
                        </Field>

                        <Field orientation="horizontal">
                          <div className="flex flex-col gap-0.5">
                            <FieldLabel htmlFor="q-hdr">同清晰度优先 HDR / 杜比视界</FieldLabel>
                            <FieldDescription>
                              同为 4K 时优先挑带 HDR / DV 的片源
                            </FieldDescription>
                          </div>
                          <Switch
                            id="q-hdr"
                            checked={quality.prefer_hdr}
                            onCheckedChange={(checked) =>
                              updateQuality({ prefer_hdr: checked })
                            }
                          />
                        </Field>

                        <Field>
                          <FieldLabel htmlFor="q-seeders">最低做种人数</FieldLabel>
                          <Input
                            id="q-seeders"
                            type="number"
                            min={0}
                            max={100}
                            value={quality.min_seeders}
                            onChange={(e) =>
                              updateQuality({
                                min_seeders: Math.max(0, Number(e.target.value) || 0),
                              })
                            }
                          />
                          <FieldDescription>
                            默认 1：若 4K 种源做种数为 0（死种），自动跳过并回落至健康的 1080p
                          </FieldDescription>
                        </Field>
                      </FieldGroup>
                    </CardContent>
                  </Card>

                  <Card>
                    <CardHeader>
                      <BentoCardHeader
                        icon={Sparkles}
                        iconTone="bg-chart-6/15 text-chart-6"
                        title="日漫独立清晰度（可选）"
                        description="大多数番剧原生为 1080p，可单独设置日漫优先级而不影响电影/剧集。"
                      />
                    </CardHeader>
                    <CardContent className="flex flex-col gap-4">
                      <Field orientation="horizontal">
                        <div className="flex flex-col gap-0.5">
                          <FieldLabel htmlFor="q-anime-override">为日漫单独设置清晰度</FieldLabel>
                          <FieldDescription>
                            关闭时跟随左侧通用清晰度（{formatQualityKpi(quality)}）
                          </FieldDescription>
                        </div>
                        <Switch
                          id="q-anime-override"
                          checked={animeCustomEnabled}
                          onCheckedChange={(checked) =>
                            updateQuality({
                              anime_resolution_priority: checked ? ["1080p", "2160p"] : [],
                            })
                          }
                        />
                      </Field>

                      {animeCustomEnabled && renderPriorityEditor("anime_resolution_priority")}
                    </CardContent>
                  </Card>
                </div>
                )}
              </div>
            )
          })()}
        </TabsContent>
      </Tabs>
    </div>
  )
}
