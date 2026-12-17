import { useCallback, useEffect, useRef, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Link, useSearchParams } from "react-router-dom"
import {
  AlertCircle,
  ArrowDown,
  ArrowUp,
  Bell,
  Bot,
  Check,
  CheckCircle2,
  Download,
  HelpCircle,
  Loader2,
  Monitor,
  Palette,
  Plug,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  Send,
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
import {
  api,
  DEFAULT_ASS_APPEARANCE,
  DEFAULT_NOTIFICATION_SETTINGS,
  type AppSettings,
  type AssAppearanceConfig,
  type NotificationSettings,
  type QualitySettings,
} from "@/lib/api"
import {
  buildAssClassicPresets,
  isMatchingAssPreset,
  SYSTEM_SUBTITLE_OUTLINE_COLORS,
  SYSTEM_SUBTITLE_TEXT_COLORS,
  type SystemSubtitleSwatch,
} from "@/lib/ass-presets"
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


type SettingsTabId =
  | "services"
  | "downloads"
  | "automation"
  | "subtitles"
  | "notifications"

function normalizeSettingsTab(raw: string | null): SettingsTabId {
  switch (raw) {
    case "services":
      return "services"
    case "downloads":
    case "quality":
    case "downloader":
    case "indexers":
      return "downloads"
    case "automation":
    case "autopilot":
    case "organizer":
      return "automation"
    case "subtitles":
      return "subtitles"
    case "notifications":
    case "telegram":
      return "notifications"
    default:
      return "services"
  }
}

export function SettingsPage() {
  const queryClient = useQueryClient()
  const [searchParams, setSearchParams] = useSearchParams()
  const activeTab: SettingsTabId = normalizeSettingsTab(searchParams.get("tab"))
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
  const [isAutoSaving, setIsAutoSaving] = useState(false)
  const [autoSaveError, setAutoSaveError] = useState<string | null>(null)
  const [showAdvanced, setShowAdvanced] = useState(false)
  const [statusMsg, setStatusMsg] = useState<{ ok: boolean; text: string } | null>(null)

  const latestFormRef = useRef<AppSettings | null>(null)
  const savedSnapshotRef = useRef<string>("")
  const inFlightRef = useRef<boolean>(false)
  const debounceTimerRef = useRef<number | null>(null)

  const [idxName, setIdxName] = useState("")
  const [idxKind, setIdxKind] = useState<"torznab" | "rss">("torznab")
  const [idxUrl, setIdxUrl] = useState("")
  const [idxApiKey, setIdxApiKey] = useState("")
  const [subhdCookieInput, setSubhdCookieInput] = useState("")
  const [assTrackTab, setAssTrackTab] = useState<"chinese" | "original" | "note">("chinese")
  const [assPreviewBg, setAssPreviewBg] = useState<"dark" | "bright" | "split">("dark")
  const [assSampleZh, setAssSampleZh] = useState("祝你今晚演出大获成功！")
  const [assSampleOrig, setAssSampleOrig] = useState("Break a leg out there tonight!")
  const [assSampleNote, setAssSampleNote] = useState(
    "〔注〕“Break a leg” 为英语剧场惯用语，意为祝演出顺利。"
  )

  const [showJfLibs, setShowJfLibs] = useState(false)
  const [showAssFineTune, setShowAssFineTune] = useState(false)
  const [showSubApiKeys, setShowSubApiKeys] = useState(false)
  const subhdStatusQuery = useQuery({
    queryKey: ["subhd-status"],
    queryFn: api.getSubhdStatus,
    enabled: activeTab === "subtitles" && showAdvanced,
    retry: false,
  })

  const cueGuardStatusQuery = useQuery({
    queryKey: ["cue-guard-status"],
    queryFn: api.getCueGuardStatus,
    enabled: activeTab === "subtitles" && showAdvanced,
    retry: false,
  })

  const prepareCueGuardMutation = useMutation({
    mutationFn: api.prepareCueGuard,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["cue-guard-status"] })
      setStatusMsg({ ok: res.ok, text: res.message })
    },
    onError: (err) =>
      setStatusMsg({ ok: false, text: `Cue-Guard 自检失败：${err.message}` }),
  })

  const saveSubhdCookiesMutation = useMutation({
    mutationFn: (cookies: string) => api.saveSubhdCookies(cookies),
    onSuccess: (status) => {
      queryClient.setQueryData(["subhd-status"], status)
      setSubhdCookieInput("")
      setStatusMsg({
        ok: true,
        text: `SubHD Cookie 已写入 ${status.cookie_path}`,
      })
    },
    onError: (err) => setStatusMsg({ ok: false, text: `保存 SubHD Cookie 失败：${err.message}` }),
  })

  useEffect(() => {
    if (settingsQuery.data && !form) {
      const normalized: AppSettings = {
        ...settingsQuery.data,
        subtitles: {
          ...settingsQuery.data.subtitles,
          assrt_token: settingsQuery.data.subtitles.assrt_token ?? "",
          subhd_enabled: settingsQuery.data.subtitles.subhd_enabled ?? true,
          subhd_proxy_url: settingsQuery.data.subtitles.subhd_proxy_url ?? "",
          subhd_cookie_dir: settingsQuery.data.subtitles.subhd_cookie_dir ?? "",
          subhd_notice_url: settingsQuery.data.subtitles.subhd_notice_url ?? "",
          subhd_notice_key: settingsQuery.data.subtitles.subhd_notice_key ?? "",
          subhd_wechat2tg_verify_url:
            settingsQuery.data.subtitles.subhd_wechat2tg_verify_url ?? "",
          r3sub_proxy_url: settingsQuery.data.subtitles.r3sub_proxy_url ?? "",
          r3sub_username: settingsQuery.data.subtitles.r3sub_username ?? "",
          r3sub_password: settingsQuery.data.subtitles.r3sub_password ?? "",
          zimuku_enabled: settingsQuery.data.subtitles.zimuku_enabled ?? true,
          subtitlecat_enabled: settingsQuery.data.subtitles.subtitlecat_enabled ?? true,
          local_sibling_enabled: settingsQuery.data.subtitles.local_sibling_enabled ?? true,
          llm_context_lines: settingsQuery.data.subtitles.llm_context_lines ?? 3,
          llm_target_language: settingsQuery.data.subtitles.llm_target_language ?? "zh-Hans",
          llm_generate_traditional_opencc:
            settingsQuery.data.subtitles.llm_generate_traditional_opencc ?? false,
          llm_omit_hi_cues: settingsQuery.data.subtitles.llm_omit_hi_cues ?? false,
          llm_cue_guard_enabled:
            settingsQuery.data.subtitles.llm_cue_guard_enabled ?? false,
          llm_cue_guard_url: settingsQuery.data.subtitles.llm_cue_guard_url ?? "",
          llm_output_format: settingsQuery.data.subtitles.llm_output_format ?? "ass",
          llm_ass_style: {
            ...DEFAULT_ASS_APPEARANCE,
            ...(settingsQuery.data.subtitles.llm_ass_style ?? {}),
          },
          llm_notify_webhook_url: settingsQuery.data.subtitles.llm_notify_webhook_url ?? "",
          timing_fail_closed: settingsQuery.data.subtitles.timing_fail_closed ?? false,
        },
        quality: settingsQuery.data.quality ?? {
          resolution_priority: ["2160p", "1080p"],
          anime_resolution_priority: [],
          strict_resolution: true,
          allow_unknown_resolution: true,
          prefer_hdr: true,
          min_seeders: 1,
        },
        notifications: {
          ...DEFAULT_NOTIFICATION_SETTINGS,
          ...(settingsQuery.data.notifications ?? {}),
        },
      }
      setForm(normalized)
      const snap = JSON.stringify(normalized)
      setSavedSnapshot(snap)
      latestFormRef.current = normalized
      savedSnapshotRef.current = snap
    }
  }, [settingsQuery.data, form])

  useEffect(() => {
    latestFormRef.current = form
  }, [form])

  const flushAutoSave = useCallback(
    async (keepalive = false) => {
      if (debounceTimerRef.current !== null) {
        window.clearTimeout(debounceTimerRef.current)
        debounceTimerRef.current = null
      }
      const current = latestFormRef.current
      const prevSnap = savedSnapshotRef.current
      if (!current || !prevSnap) return
      const payloadJson = JSON.stringify(current)
      if (payloadJson === prevSnap) return

      if (keepalive) {
        try {
          void fetch("/api/settings", {
            method: "PUT",
            credentials: "include",
            keepalive: true,
            headers: { "Content-Type": "application/json" },
            body: payloadJson,
          })
          savedSnapshotRef.current = payloadJson
        } catch {
          // ignore unload network errors
        }
        return
      }

      if (inFlightRef.current) return
      inFlightRef.current = true
      setIsAutoSaving(true)
      setAutoSaveError(null)
      try {
        const saved = await api.saveSettings(current)
        savedSnapshotRef.current = payloadJson
        setSavedSnapshot(payloadJson)
        queryClient.setQueryData(["settings"], saved)
        queryClient.invalidateQueries({ queryKey: ["media"] })
        queryClient.invalidateQueries({ queryKey: ["cue-guard-status"] })
        queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      } catch (err) {
        setAutoSaveError(err instanceof Error ? err.message : "自动保存失败")
      } finally {
        inFlightRef.current = false
        setIsAutoSaving(false)
        // If user edited more fields while request was in flight, save the newer snapshot too
        const newest = latestFormRef.current
        if (newest && JSON.stringify(newest) !== savedSnapshotRef.current) {
          debounceTimerRef.current = window.setTimeout(() => {
            void flushAutoSave(false)
          }, 500)
        }
      }
    },
    [queryClient]
  )

  // Debounced auto-save after any setting modification
  useEffect(() => {
    if (!form || !savedSnapshotRef.current) return
    const currentJson = JSON.stringify(form)
    if (currentJson === savedSnapshotRef.current) return
    if (debounceTimerRef.current !== null) {
      window.clearTimeout(debounceTimerRef.current)
    }
    debounceTimerRef.current = window.setTimeout(() => {
      void flushAutoSave(false)
    }, 650)
    return () => {
      if (debounceTimerRef.current !== null) {
        window.clearTimeout(debounceTimerRef.current)
        debounceTimerRef.current = null
      }
    }
  }, [form, flushAutoSave])

  // Flush pending changes immediately when navigating away from Settings or closing tab
  useEffect(() => {
    const onPageHide = () => {
      void flushAutoSave(true)
    }
    window.addEventListener("pagehide", onPageHide)
    return () => {
      window.removeEventListener("pagehide", onPageHide)
      void flushAutoSave(false)
    }
  }, [flushAutoSave])

  const testMutation = useMutation({
    mutationFn: (service: "tmdb" | "jellyfin" | "transmission" | "llm" | "telegram") =>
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
  const llmStatusText = (() => {
    if (!form.subtitles.llm_enabled) return "未开启"
    const extra = (form.subtitles.llm_fallback_models ?? []).filter(
      (m) => m.enabled && m.model.trim()
    ).length
    const base = form.subtitles.llm_model || "已开启"
    return extra > 0 ? `${base} +${extra}` : base
  })()

  const telegramConfigured = Boolean(
    form.notifications?.telegram_bot_token?.trim() &&
      form.notifications?.telegram_chat_id?.trim()
  )
  const notifMeta = form.notifications?.telegram_enabled
    ? telegramConfigured
      ? "Telegram 已启用"
      : "待填 Token"
    : "未开启"

  const navItems: ReadonlyArray<{
    id: SettingsTabId
    label: string
    meta: string
    icon: typeof Server
  }> = [
    {
      id: "services",
      label: "媒体服务",
      meta:
        form.tmdb.api_key && form.jellyfin.url
          ? "已连接"
          : form.tmdb.api_key || form.jellyfin.url
            ? "部分配置"
            : "待配置",
      icon: Server,
    },
    {
      id: "downloads",
      label: "搜种与下载",
      meta: `${formatQualityKpi(form.quality)} · ${enabledIndexers} 源`,
      icon: Download,
    },
    {
      id: "automation",
      label: "自动化与整理",
      meta: form.autopilot.enabled ? `每 ${form.autopilot.interval_minutes}m` : "手动模式",
      icon: Bot,
    },
    {
      id: "subtitles",
      label: "字幕与翻译",
      meta: llmStatusText,
      icon: Sparkles,
    },
    {
      id: "notifications",
      label: "通知推送",
      meta: notifMeta,
      icon: Bell,
    },
  ]

  const selectTab = (id: string) => {
    void flushAutoSave(false)
    const resolved = normalizeSettingsTab(id)
    const next = new URLSearchParams(searchParams)
    next.set("tab", resolved)
    setSearchParams(next, { replace: true })
  }

  return (
    <div className="flex flex-col gap-4">
      <PageHeader
        icon={Settings}
        iconTone="bg-chart-3/15 text-chart-3 ring-chart-3/30"
        title="系统设置"
        description="默认按最佳实践运行，所有修改自动保存并即时生效"
        actions={
          <div className="flex flex-wrap items-center gap-2">
            {autoSaveError ? (
              <Button
                type="button"
                size="sm"
                variant="destructive"
                className="rounded-xl"
                onClick={() => void flushAutoSave(false)}
              >
                <AlertCircle data-icon="inline-start" />
                保存失败 · 点击重试
              </Button>
            ) : (
              <span
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs font-medium",
                  isAutoSaving || isDirty
                    ? "border-primary/35 bg-primary/10 text-primary"
                    : "border-border/75 bg-card/75 text-muted-foreground"
                )}
              >
                {isAutoSaving || isDirty ? (
                  <>
                    <Loader2 className="size-3.5 animate-spin" />
                    自动保存中...
                  </>
                ) : (
                  <>
                    <Check className="size-3.5 text-success" />
                    已自动保存
                  </>
                )}
              </span>
            )}
            <label className="inline-flex cursor-pointer items-center gap-2 rounded-xl border border-border/75 bg-card/75 px-3 py-1.5 text-xs font-medium text-muted-foreground transition-colors hover:text-foreground">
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
              运行引导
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

        {/* 1. 媒体服务：TMDB + Jellyfin */}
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
              <div className="flex items-center gap-2">
                {(showJfLibs || form.jellyfin.excluded_library_ids.length > 0) && (
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={jellyfinLibsQuery.isFetching}
                    onClick={() => jellyfinLibsQuery.refetch()}
                  >
                    <RefreshCw data-icon="inline-start" />
                    刷新仓库列表
                  </Button>
                )}
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={() => setShowJfLibs((v) => !v)}
                >
                  {showJfLibs || form.jellyfin.excluded_library_ids.length > 0
                    ? "收起列表"
                    : `展开管理（已启用 ${(jellyfinLibsQuery.data ?? []).length - form.jellyfin.excluded_library_ids.length} / ${(jellyfinLibsQuery.data ?? []).length}）`}
                </Button>
              </div>
            </CardHeader>
            {(showJfLibs || form.jellyfin.excluded_library_ids.length > 0) && (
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
            )}
          </Card>

        </TabsContent>

        {/* 2. 搜种与下载：画质优先级 + Transmission + 索引源 */}
        <TabsContent value="downloads" className="mt-0 flex flex-col gap-4">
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

          <div className="grid gap-4 lg:grid-cols-12">
            <div className="flex flex-col gap-4 lg:col-span-12">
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

            </div>
          </div>
        </TabsContent>

        {/* 3. 自动化与整理：全自动托管 + 媒体库目录与模板 */}
        <TabsContent value="automation" className="mt-0 flex flex-col gap-4">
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

          <div className={cn("grid gap-4", showAdvanced && "lg:grid-cols-2")}>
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

          </div>
        </TabsContent>

        {/* 4. 字幕与翻译：LLM 多模型 + ASS 预览 + 字幕源 */}
        <TabsContent value="subtitles" className="mt-0 flex flex-col gap-4">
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
                  <FieldLabel htmlFor="llm-notes">启用顶部字幕组风格文化/双关注释（独立后处理）</FieldLabel>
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
                <div className="grid gap-4 sm:grid-cols-3">
                  <Field>
                    <FieldLabel htmlFor="llm-context-lines">前后只读上下文行数</FieldLabel>
                    <Input
                      id="llm-context-lines"
                      type="number"
                      min={0}
                      max={10}
                      value={form.subtitles.llm_context_lines ?? 3}
                      onChange={(e) =>
                        setForm({
                          ...form,
                          subtitles: {
                            ...form.subtitles,
                            llm_context_lines: Math.max(0, Math.min(10, Number(e.target.value) || 0)),
                          },
                        })
                      }
                    />
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="llm-target-lang">目标翻译语言</FieldLabel>
                    <Select
                      value={form.subtitles.llm_target_language || "zh-Hans"}
                      onValueChange={(v) =>
                        setForm({
                          ...form,
                          subtitles: {
                            ...form.subtitles,
                            llm_target_language: String(v ?? "zh-Hans"),
                          },
                        })
                      }
                    >
                      <SelectTrigger id="llm-target-lang" className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectGroup>
                          <SelectItem value="zh-Hans">简体中文 (zh-Hans)</SelectItem>
                          <SelectItem value="zh-Hant">繁体中文 (zh-Hant)</SelectItem>
                          <SelectItem value="en">English (en)</SelectItem>
                          <SelectItem value="ja">日本語 (ja)</SelectItem>
                        </SelectGroup>
                      </SelectContent>
                    </Select>
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="llm-output-fmt">输出字幕格式</FieldLabel>
                    <Select
                      value={form.subtitles.llm_output_format || "ass"}
                      onValueChange={(v) =>
                        setForm({
                          ...form,
                          subtitles: {
                            ...form.subtitles,
                            llm_output_format: String(v ?? "ass"),
                          },
                        })
                      }
                    >
                      <SelectTrigger id="llm-output-fmt" className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectGroup>
                          <SelectItem value="ass">双语样式 ASS（推荐）</SelectItem>
                          <SelectItem value="srt">纯文本 SRT</SelectItem>
                        </SelectGroup>
                      </SelectContent>
                    </Select>
                  </Field>
                </div>
                <div className="grid gap-3 sm:grid-cols-2">
                  <Field orientation="horizontal">
                    <div className="flex flex-col gap-0.5">
                      <FieldLabel htmlFor="llm-omit-hi">
                        过滤 HI 听障音效（保留歌词）
                      </FieldLabel>
                      <FieldDescription>
                        翻译前过滤 [sighs]/(applause) 等非对白音效并启用规则 13 标记。
                      </FieldDescription>
                    </div>
                    <Switch
                      id="llm-omit-hi"
                      checked={form.subtitles.llm_omit_hi_cues ?? false}
                      onCheckedChange={(checked) =>
                        setForm({
                          ...form,
                          subtitles: { ...form.subtitles, llm_omit_hi_cues: checked },
                        })
                      }
                    />
                  </Field>
                  <Field orientation="horizontal">
                    <div className="flex flex-col gap-0.5">
                      <FieldLabel htmlFor="llm-opencc-trad">
                        OpenCC 自动衍生繁体字幕
                      </FieldLabel>
                      <FieldDescription>
                        简中翻译落盘后本地执行 s2twp 额外生成 .llm.zh-Hant 字幕。
                      </FieldDescription>
                    </div>
                    <Switch
                      id="llm-opencc-trad"
                      checked={form.subtitles.llm_generate_traditional_opencc ?? false}
                      onCheckedChange={(checked) =>
                        setForm({
                          ...form,
                          subtitles: {
                            ...form.subtitles,
                            llm_generate_traditional_opencc: checked,
                          },
                        })
                      }
                    />
                  </Field>
                </div>
                {/* Built-in / External Cue-Guard Semantic Displacement Verifier */}
                <div className="flex flex-col gap-3 rounded-xl border border-border/70 bg-background/45 p-3.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-col gap-0.5">
                      <span className="text-sm font-medium text-foreground">
                        Cue-Guard 翻译错行质检（内置 ONNX，无需独立容器）
                      </span>
                      <span className="text-xs text-muted-foreground">
                        开启后直接由 Jellint 进程内运行多语言 ONNX 模型检测英译中串行；关闭时自动释放内存，不占用资源。
                      </span>
                    </div>
                    <div className="flex items-center gap-2">
                      <Badge
                        variant={
                          cueGuardStatusQuery.data?.model_ready ||
                          cueGuardStatusQuery.data?.mode === "external"
                            ? "secondary"
                            : "outline"
                        }
                      >
                        {cueGuardStatusQuery.data?.mode === "external"
                          ? "外部 Sidecar 模式"
                          : cueGuardStatusQuery.data?.loaded_in_memory
                            ? "内置引擎已加载"
                            : cueGuardStatusQuery.data?.model_ready
                              ? "本地模型已就绪"
                              : "首次开启自动下载 (~135MB)"}
                      </Badge>
                      <Switch
                        id="llm-cue-guard-enabled"
                        checked={form.subtitles.llm_cue_guard_enabled ?? false}
                        onCheckedChange={(checked) =>
                          setForm({
                            ...form,
                            subtitles: {
                              ...form.subtitles,
                              llm_cue_guard_enabled: checked,
                            },
                          })
                        }
                      />
                    </div>
                  </div>
                  <div className="grid gap-3 sm:grid-cols-2">
                    <Field>
                      <FieldLabel htmlFor="llm-cue-guard">
                        外部 Cue-Guard URL（留空使用内置 ONNX）
                      </FieldLabel>
                      <Input
                        id="llm-cue-guard"
                        placeholder="留空即用内置引擎；兼容 bazarr-cue-guard 地址如 http://127.0.0.1:8088"
                        value={form.subtitles.llm_cue_guard_url ?? ""}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, llm_cue_guard_url: e.target.value },
                          })
                        }
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="llm-notify-url">
                        翻译完成 / 失败通知 Webhook（选填）
                      </FieldLabel>
                      <Input
                        id="llm-notify-url"
                        placeholder="Webhook / Apprise / Telegram 中继地址"
                        value={form.subtitles.llm_notify_webhook_url ?? ""}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: {
                              ...form.subtitles,
                              llm_notify_webhook_url: e.target.value,
                            },
                          })
                        }
                      />
                    </Field>
                  </div>
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="text-xs text-muted-foreground">
                      模型缓存目录：{cueGuardStatusQuery.data?.model_dir ?? "data/cache/cue-guard"}
                    </span>
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={prepareCueGuardMutation.isPending}
                      onClick={() => prepareCueGuardMutation.mutate()}
                    >
                      <ShieldCheck data-icon="inline-start" />
                      {prepareCueGuardMutation.isPending
                        ? "正在下载/自检模型..."
                        : "初始化并自检 Cue-Guard"}
                    </Button>
                  </div>
                </div>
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

          {/* Classic Preset-First ASS Subtitle Appearance Studio (System Colors Only) */}
          {(() => {
            const styleCfg: AssAppearanceConfig = {
              ...DEFAULT_ASS_APPEARANCE,
              ...(form.subtitles.llm_ass_style ?? {}),
            }
            const updateStyle = (patch: Partial<AssAppearanceConfig>) =>
              setForm({
                ...form,
                subtitles: {
                  ...form.subtitles,
                  llm_ass_style: { ...styleCfg, ...patch },
                },
              })

            const classicPresets = buildAssClassicPresets()
            const matchedPreset = classicPresets.find((p) =>
              isMatchingAssPreset(styleCfg, p.style)
            )

            const resolveOklchOrFallback = (
              list: ReadonlyArray<SystemSubtitleSwatch>,
              assVal: string
            ) =>
              list.find((s) => s.assColor.toUpperCase() === assVal.toUpperCase())
                ?.cssOklch ?? assVal

            const makeTextShadow = (
              outline: number,
              shadow: number,
              outlineColor: string
            ) => {
              const o = Math.max(0, Math.min(5, outline * 0.5))
              const s = Math.max(0, Math.min(6, shadow * 0.75))
              const parts: string[] = []
              if (o > 0) {
                parts.push(
                  `${-o}px ${-o}px 0 ${outlineColor}`,
                  `${o}px ${-o}px 0 ${outlineColor}`,
                  `${-o}px ${o}px 0 ${outlineColor}`,
                  `${o}px ${o}px 0 ${outlineColor}`,
                  `0 ${-o}px 0 ${outlineColor}`,
                  `0 ${o}px 0 ${outlineColor}`,
                  `${-o}px 0 0 ${outlineColor}`,
                  `${o}px 0 0 ${outlineColor}`
                )
              }
              if (s > 0) {
                parts.push(`${s}px ${s}px 2px ${outlineColor}`)
              }
              return parts.length > 0 ? parts.join(", ") : "none"
            }

            const canvasStyle: React.CSSProperties =
              assPreviewBg === "bright"
                ? {
                    background:
                      "linear-gradient(160deg, oklch(0.91 0.03 245) 0%, oklch(0.96 0.008 245) 55%, oklch(0.92 0.012 245) 100%)",
                  }
                : assPreviewBg === "split"
                  ? {
                      background:
                        "linear-gradient(90deg, oklch(0.18 0.02 255) 0%, oklch(0.25 0.025 255) 50%, oklch(0.92 0.012 245) 50%, oklch(0.97 0.005 245) 100%)",
                    }
                  : {
                      background:
                        "radial-gradient(circle at 30% 25%, oklch(0.26 0.03 255) 0%, oklch(0.18 0.02 255) 55%, oklch(0.12 0.015 255) 100%)",
                    }

            const renderSwatchGroup = (
              swatches: ReadonlyArray<SystemSubtitleSwatch>,
              currentVal: string,
              onPick: (assColor: string) => void
            ) => {
              const matchedSwatch = swatches.find(
                (s) => s.assColor.toUpperCase() === currentVal.toUpperCase()
              )
              const isCustomColor = !matchedSwatch
              return (
                <div className="flex flex-wrap items-center gap-1.5">
                  {swatches.map((sw) => {
                    const active = sw.id === matchedSwatch?.id
                    return (
                      <button
                        key={sw.id}
                        type="button"
                        onClick={() => onPick(sw.assColor)}
                        className={cn(
                          "inline-flex items-center gap-1.5 rounded-lg border px-2 py-1 text-xs transition-colors",
                          active
                            ? "border-primary/70 bg-primary/12 font-medium text-foreground ring-1 ring-primary/30"
                            : "border-border/70 bg-background/55 text-muted-foreground hover:border-border hover:text-foreground"
                        )}
                      >
                        <span
                          className="size-3.5 shrink-0 rounded-full ring-1 ring-border/80"
                          style={{ backgroundColor: sw.cssOklch }}
                        />
                        <span>{sw.label}</span>
                      </button>
                    )
                  })}
                  <label
                    className={cn(
                      "inline-flex cursor-pointer items-center gap-1.5 rounded-lg border px-2 py-1 text-xs transition-colors",
                      isCustomColor
                        ? "border-primary/70 bg-primary/12 font-medium text-foreground ring-1 ring-primary/30"
                        : "border-dashed border-border/80 bg-background/40 text-muted-foreground hover:border-border hover:text-foreground"
                    )}
                    title="从调色盘自选任意颜色"
                  >
                    <span
                      className="size-3.5 shrink-0 rounded-full ring-1 ring-border/80"
                      style={{
                        backgroundColor: isCustomColor
                          ? currentVal
                          : "var(--primary)",
                      }}
                    />
                    <span>
                      {isCustomColor
                        ? `自定义 (${currentVal.toUpperCase()})`
                        : "自定义色..."}
                    </span>
                    <input
                      type="color"
                      className="sr-only"
                      value={currentVal}
                      onChange={(e) => onPick(e.target.value.toUpperCase())}
                    />
                  </label>
                </div>
              )
            }

            const fineTuneOpen = showAssFineTune || showAdvanced
            const isDefaultStreaming = isMatchingAssPreset(
              styleCfg,
              DEFAULT_ASS_APPEARANCE
            )

            return (
              <Card>
                <CardHeader>
                  <BentoCardHeader
                    icon={Palette}
                    iconTone="bg-chart-6/15 text-chart-6"
                    title="双语字幕外观风格"
                    description="默认采用流媒体纯净白风格，内置 8 套系统色板经典预设；选中任意预设后也可按需展开微调与自定义。"
                    action={
                      <div className="flex flex-wrap items-center gap-1.5">
                        <Badge variant="secondary">
                          {matchedPreset ? matchedPreset.label : "已微调自定义"}
                        </Badge>
                        {!isDefaultStreaming && (
                          <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            className="h-7 px-2 text-xs"
                            onClick={() => updateStyle(DEFAULT_ASS_APPEARANCE)}
                          >
                            <RotateCcw data-icon="inline-start" />
                            恢复默认
                          </Button>
                        )}
                        <Button
                          type="button"
                          size="sm"
                          variant={fineTuneOpen ? "secondary" : "outline"}
                          className="h-7 px-2.5 text-xs"
                          onClick={() => setShowAssFineTune((v) => !v)}
                        >
                          <SlidersHorizontal data-icon="inline-start" />
                          {fineTuneOpen ? "收起微调" : "微调与自定义"}
                        </Button>
                      </div>
                    }
                  />
                </CardHeader>
                <CardContent className="flex flex-col gap-5">
                  <div className="grid gap-5 lg:grid-cols-12">
                    {/* Left: 8 Classic Presets Grid */}
                    <div className="flex flex-col gap-2.5 lg:col-span-7">
                      <span className="text-xs font-medium text-muted-foreground">
                        选择经典字幕预设（点击即切换）
                      </span>
                      <div className="grid gap-2.5 sm:grid-cols-2">
                        {classicPresets.map((preset) => {
                          const isSelected = matchedPreset?.id === preset.id
                          return (
                            <button
                              key={preset.id}
                              type="button"
                              onClick={() => updateStyle(preset.style)}
                              className={cn(
                                "flex flex-col gap-1.5 rounded-xl border p-3 text-left transition-colors",
                                isSelected
                                  ? "border-primary/65 bg-primary/10 ring-1 ring-primary/30"
                                  : "border-border/70 bg-background/45 hover:border-border hover:bg-accent/40"
                              )}
                            >
                              <div className="flex items-center justify-between gap-2">
                                <div className="flex min-w-0 items-center gap-2">
                                  <span className="flex shrink-0 items-center gap-1">
                                    <span
                                      className="size-3.5 rounded-full ring-1 ring-border"
                                      style={{ backgroundColor: preset.targetSwatchOklch }}
                                      title="译文主色"
                                    />
                                    <span
                                      className="size-3.5 rounded-full ring-1 ring-border"
                                      style={{ backgroundColor: preset.originalSwatchOklch }}
                                      title="原文副色"
                                    />
                                  </span>
                                  <span className="truncate text-sm font-medium text-foreground">
                                    {preset.label}
                                  </span>
                                </div>
                                {preset.badge && (
                                  <Badge variant="secondary" className="shrink-0 text-[10px]">
                                    {preset.badge}
                                  </Badge>
                                )}
                              </div>
                              <span className="text-xs leading-relaxed text-muted-foreground">
                                {preset.description}
                              </span>
                            </button>
                          )
                        })}
                      </div>
                    </div>

                    {/* Right: 16:9 Live Preview Canvas */}
                    <div className="flex flex-col gap-2.5 lg:col-span-5">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="text-xs font-medium text-muted-foreground">
                          16:9 实时画面预览
                        </span>
                        <div className="flex items-center gap-1">
                          {(
                            [
                              ["dark", "暗夜"],
                              ["bright", "明亮"],
                              ["split", "明暗分屏"],
                            ] as const
                          ).map(([mode, label]) => (
                            <Button
                              key={mode}
                              type="button"
                              size="sm"
                              variant={assPreviewBg === mode ? "secondary" : "outline"}
                              className="h-7 px-2 text-xs"
                              onClick={() => setAssPreviewBg(mode)}
                            >
                              {label}
                            </Button>
                          ))}
                        </div>
                      </div>

                      <div
                        className="relative flex aspect-video w-full flex-col justify-between overflow-hidden rounded-xl border border-border/80 px-5 shadow-inner"
                        style={{
                          ...canvasStyle,
                          paddingTop: `${Math.max(8, Math.round(styleCfg.note_margin_v * 0.42))}px`,
                          paddingBottom: `${Math.max(8, Math.round(styleCfg.bilingual_margin_v * 0.5))}px`,
                        }}
                      >
                        {form.subtitles.llm_cultural_notes && (
                          <div className="flex justify-center text-center">
                            <span
                              className="leading-snug"
                              style={{
                                fontFamily: styleCfg.note_font_name || "sans-serif",
                                fontSize: `${Math.max(10, Math.round(styleCfg.note_font_size * 0.34))}px`,
                                color: resolveOklchOrFallback(
                                  SYSTEM_SUBTITLE_TEXT_COLORS,
                                  styleCfg.note_primary_color
                                ),
                                fontWeight: styleCfg.note_bold ? 700 : 400,
                                textShadow: makeTextShadow(
                                  styleCfg.note_outline,
                                  styleCfg.note_shadow,
                                  resolveOklchOrFallback(
                                    SYSTEM_SUBTITLE_OUTLINE_COLORS,
                                    styleCfg.note_outline_color
                                  )
                                ),
                              }}
                            >
                              {assSampleNote}
                            </span>
                          </div>
                        )}
                        <div className="mt-auto flex flex-col items-center gap-1 text-center">
                          <span
                            className="leading-snug"
                            style={{
                              fontFamily: styleCfg.chinese_font_name || "sans-serif",
                              fontSize: `${Math.max(12, Math.round(styleCfg.chinese_font_size * 0.36))}px`,
                              color: resolveOklchOrFallback(
                                SYSTEM_SUBTITLE_TEXT_COLORS,
                                styleCfg.chinese_primary_color
                              ),
                              fontWeight: styleCfg.chinese_bold ? 700 : 400,
                              textShadow: makeTextShadow(
                                styleCfg.chinese_outline,
                                styleCfg.chinese_shadow,
                                resolveOklchOrFallback(
                                  SYSTEM_SUBTITLE_OUTLINE_COLORS,
                                  styleCfg.chinese_outline_color
                                )
                              ),
                            }}
                          >
                            {assSampleZh}
                          </span>
                          {form.subtitles.llm_bilingual_ass && (
                            <span
                              className="leading-snug"
                              style={{
                                fontFamily: styleCfg.original_font_name || "sans-serif",
                                fontSize: `${Math.max(10, Math.round(styleCfg.original_font_size * 0.34))}px`,
                                color: resolveOklchOrFallback(
                                  SYSTEM_SUBTITLE_TEXT_COLORS,
                                  styleCfg.original_primary_color
                                ),
                                fontWeight: styleCfg.original_bold ? 700 : 400,
                                textShadow: makeTextShadow(
                                  styleCfg.original_outline,
                                  styleCfg.original_shadow,
                                  resolveOklchOrFallback(
                                    SYSTEM_SUBTITLE_OUTLINE_COLORS,
                                    styleCfg.original_outline_color
                                  )
                                ),
                              }}
                            >
                              {assSampleOrig}
                            </span>
                          )}
                        </div>
                      </div>

                      <p className="text-xs text-muted-foreground">
                        默认使用「流媒体纯净白」，点击任意预设后可点右上角「微调与自定义」调整字号、边距或自选颜色。
                      </p>
                    </div>
                  </div>

                  {/* On-demand Fine-Tuning & Custom Color Drawer (closed by default) */}
                  {fineTuneOpen && (
                    <div className="flex flex-col gap-4 rounded-xl border border-border/70 bg-background/45 p-4">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex items-center gap-1.5">
                          {(
                            [
                              ["chinese", "译文轨道"],
                              ["original", "原文轨道"],
                              ["note", "顶部注释"],
                            ] as const
                          ).map(([key, label]) => (
                            <Button
                              key={key}
                              type="button"
                              size="sm"
                              variant={assTrackTab === key ? "default" : "outline"}
                              className="h-8 text-xs"
                              onClick={() => setAssTrackTab(key)}
                            >
                              {label}
                            </Button>
                          ))}
                        </div>
                        <div className="grid flex-1 gap-2 sm:max-w-lg sm:grid-cols-3">
                          <Input
                            className="h-8 text-xs"
                            placeholder="预览译文"
                            value={assSampleZh}
                            onChange={(e) => setAssSampleZh(e.target.value)}
                          />
                          <Input
                            className="h-8 text-xs"
                            placeholder="预览原文"
                            value={assSampleOrig}
                            onChange={(e) => setAssSampleOrig(e.target.value)}
                          />
                          <Input
                            className="h-8 text-xs"
                            placeholder="预览注释"
                            value={assSampleNote}
                            onChange={(e) => setAssSampleNote(e.target.value)}
                          />
                        </div>
                      </div>

                      {assTrackTab === "chinese" && (
                        <div className="grid gap-4 md:grid-cols-2">
                          <div className="flex flex-col gap-3">
                            <Field>
                              <FieldLabel>译文系统字色</FieldLabel>
                              {renderSwatchGroup(
                                SYSTEM_SUBTITLE_TEXT_COLORS,
                                styleCfg.chinese_primary_color,
                                (c) => updateStyle({ chinese_primary_color: c })
                              )}
                            </Field>
                            <Field>
                              <FieldLabel>描边系统底色</FieldLabel>
                              {renderSwatchGroup(
                                SYSTEM_SUBTITLE_OUTLINE_COLORS,
                                styleCfg.chinese_outline_color,
                                (c) => updateStyle({ chinese_outline_color: c })
                              )}
                            </Field>
                          </div>
                          <div className="flex flex-col gap-3">
                            <Field>
                              <FieldLabel htmlFor="ass-zh-font">字体名称</FieldLabel>
                              <Input
                                id="ass-zh-font"
                                className="h-8 text-xs"
                                value={styleCfg.chinese_font_name}
                                onChange={(e) =>
                                  updateStyle({ chinese_font_name: e.target.value })
                                }
                              />
                            </Field>
                            <div className="grid grid-cols-4 gap-2">
                              <Field>
                                <FieldLabel htmlFor="ass-zh-size">字号</FieldLabel>
                                <Input
                                  id="ass-zh-size"
                                  type="number"
                                  min={28}
                                  max={110}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.chinese_font_size}
                                  onChange={(e) =>
                                    updateStyle({
                                      chinese_font_size: Number(e.target.value) || 64,
                                    })
                                  }
                                />
                              </Field>
                              <Field>
                                <FieldLabel htmlFor="ass-zh-outline">描边</FieldLabel>
                                <Input
                                  id="ass-zh-outline"
                                  type="number"
                                  min={0}
                                  max={8}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.chinese_outline}
                                  onChange={(e) =>
                                    updateStyle({
                                      chinese_outline: Math.max(0, Number(e.target.value) || 0),
                                    })
                                  }
                                />
                              </Field>
                              <Field>
                                <FieldLabel htmlFor="ass-zh-shadow">阴影</FieldLabel>
                                <Input
                                  id="ass-zh-shadow"
                                  type="number"
                                  min={0}
                                  max={8}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.chinese_shadow}
                                  onChange={(e) =>
                                    updateStyle({
                                      chinese_shadow: Math.max(0, Number(e.target.value) || 0),
                                    })
                                  }
                                />
                              </Field>
                              <Field>
                                <FieldLabel htmlFor="ass-zh-margin">底边距</FieldLabel>
                                <Input
                                  id="ass-zh-margin"
                                  type="number"
                                  min={0}
                                  max={200}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.bilingual_margin_v}
                                  onChange={(e) =>
                                    updateStyle({
                                      bilingual_margin_v: Math.max(0, Number(e.target.value) || 0),
                                    })
                                  }
                                />
                              </Field>
                            </div>
                            <Field orientation="horizontal">
                              <FieldLabel htmlFor="ass-zh-bold">译文加粗</FieldLabel>
                              <Switch
                                id="ass-zh-bold"
                                checked={styleCfg.chinese_bold}
                                onCheckedChange={(checked) =>
                                  updateStyle({ chinese_bold: checked })
                                }
                              />
                            </Field>
                          </div>
                        </div>
                      )}

                      {assTrackTab === "original" && (
                        <div className="grid gap-4 md:grid-cols-2">
                          <div className="flex flex-col gap-3">
                            <Field>
                              <FieldLabel>原文系统字色</FieldLabel>
                              {renderSwatchGroup(
                                SYSTEM_SUBTITLE_TEXT_COLORS,
                                styleCfg.original_primary_color,
                                (c) => updateStyle({ original_primary_color: c })
                              )}
                            </Field>
                            <Field>
                              <FieldLabel>描边系统底色</FieldLabel>
                              {renderSwatchGroup(
                                SYSTEM_SUBTITLE_OUTLINE_COLORS,
                                styleCfg.original_outline_color,
                                (c) => updateStyle({ original_outline_color: c })
                              )}
                            </Field>
                          </div>
                          <div className="flex flex-col gap-3">
                            <Field>
                              <FieldLabel htmlFor="ass-orig-font">原文字体名称</FieldLabel>
                              <Input
                                id="ass-orig-font"
                                className="h-8 text-xs"
                                value={styleCfg.original_font_name}
                                onChange={(e) =>
                                  updateStyle({ original_font_name: e.target.value })
                                }
                              />
                            </Field>
                            <div className="grid grid-cols-4 gap-2">
                              <Field>
                                <FieldLabel htmlFor="ass-orig-size">字号</FieldLabel>
                                <Input
                                  id="ass-orig-size"
                                  type="number"
                                  min={20}
                                  max={96}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.original_font_size}
                                  onChange={(e) =>
                                    updateStyle({
                                      original_font_size: Number(e.target.value) || 46,
                                    })
                                  }
                                />
                              </Field>
                              <Field>
                                <FieldLabel htmlFor="ass-orig-outline">描边</FieldLabel>
                                <Input
                                  id="ass-orig-outline"
                                  type="number"
                                  min={0}
                                  max={8}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.original_outline}
                                  onChange={(e) =>
                                    updateStyle({
                                      original_outline: Math.max(0, Number(e.target.value) || 0),
                                    })
                                  }
                                />
                              </Field>
                              <Field>
                                <FieldLabel htmlFor="ass-orig-shadow">阴影</FieldLabel>
                                <Input
                                  id="ass-orig-shadow"
                                  type="number"
                                  min={0}
                                  max={8}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.original_shadow}
                                  onChange={(e) =>
                                    updateStyle({
                                      original_shadow: Math.max(0, Number(e.target.value) || 0),
                                    })
                                  }
                                />
                              </Field>
                              <Field>
                                <FieldLabel htmlFor="ass-orig-margin">底边距</FieldLabel>
                                <Input
                                  id="ass-orig-margin"
                                  type="number"
                                  min={0}
                                  max={200}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.bilingual_margin_v}
                                  onChange={(e) =>
                                    updateStyle({
                                      bilingual_margin_v: Math.max(0, Number(e.target.value) || 0),
                                    })
                                  }
                                />
                              </Field>
                            </div>
                            <Field orientation="horizontal">
                              <FieldLabel htmlFor="ass-orig-bold">原文加粗</FieldLabel>
                              <Switch
                                id="ass-orig-bold"
                                checked={styleCfg.original_bold}
                                onCheckedChange={(checked) =>
                                  updateStyle({ original_bold: checked })
                                }
                              />
                            </Field>
                          </div>
                        </div>
                      )}

                      {assTrackTab === "note" && (
                        <div className="grid gap-4 md:grid-cols-2">
                          <div className="flex flex-col gap-3">
                            <Field>
                              <FieldLabel>注释系统字色</FieldLabel>
                              {renderSwatchGroup(
                                SYSTEM_SUBTITLE_TEXT_COLORS,
                                styleCfg.note_primary_color,
                                (c) => updateStyle({ note_primary_color: c })
                              )}
                            </Field>
                            <Field>
                              <FieldLabel>描边系统底色</FieldLabel>
                              {renderSwatchGroup(
                                SYSTEM_SUBTITLE_OUTLINE_COLORS,
                                styleCfg.note_outline_color,
                                (c) => updateStyle({ note_outline_color: c })
                              )}
                            </Field>
                          </div>
                          <div className="flex flex-col gap-3">
                            <Field>
                              <FieldLabel htmlFor="ass-note-font">注释字体名称</FieldLabel>
                              <Input
                                id="ass-note-font"
                                className="h-8 text-xs"
                                value={styleCfg.note_font_name}
                                onChange={(e) =>
                                  updateStyle({ note_font_name: e.target.value })
                                }
                              />
                            </Field>
                            <div className="grid grid-cols-4 gap-2">
                              <Field>
                                <FieldLabel htmlFor="ass-note-size">字号</FieldLabel>
                                <Input
                                  id="ass-note-size"
                                  type="number"
                                  min={20}
                                  max={96}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.note_font_size}
                                  onChange={(e) =>
                                    updateStyle({
                                      note_font_size: Number(e.target.value) || 46,
                                    })
                                  }
                                />
                              </Field>
                              <Field>
                                <FieldLabel htmlFor="ass-note-outline">描边</FieldLabel>
                                <Input
                                  id="ass-note-outline"
                                  type="number"
                                  min={0}
                                  max={8}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.note_outline}
                                  onChange={(e) =>
                                    updateStyle({
                                      note_outline: Math.max(0, Number(e.target.value) || 0),
                                    })
                                  }
                                />
                              </Field>
                              <Field>
                                <FieldLabel htmlFor="ass-note-shadow">阴影</FieldLabel>
                                <Input
                                  id="ass-note-shadow"
                                  type="number"
                                  min={0}
                                  max={8}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.note_shadow}
                                  onChange={(e) =>
                                    updateStyle({
                                      note_shadow: Math.max(0, Number(e.target.value) || 0),
                                    })
                                  }
                                />
                              </Field>
                              <Field>
                                <FieldLabel htmlFor="ass-note-margin">顶边距</FieldLabel>
                                <Input
                                  id="ass-note-margin"
                                  type="number"
                                  min={0}
                                  max={200}
                                  className="h-8 text-xs tabular-nums"
                                  value={styleCfg.note_margin_v}
                                  onChange={(e) =>
                                    updateStyle({
                                      note_margin_v: Math.max(0, Number(e.target.value) || 0),
                                    })
                                  }
                                />
                              </Field>
                            </div>
                            <Field orientation="horizontal">
                              <FieldLabel htmlFor="ass-note-bold">注释加粗</FieldLabel>
                              <Switch
                                id="ass-note-bold"
                                checked={styleCfg.note_bold}
                                onCheckedChange={(checked) =>
                                  updateStyle({ note_bold: checked })
                                }
                              />
                            </Field>
                          </div>
                        </div>
                      )}
                    </div>
                  )}
                </CardContent>
              </Card>
            )
          })()}

          {!showAdvanced && (
            <Card>
              <CardHeader>
                <BentoCardHeader
                  icon={ShieldCheck}
                  iconTone="bg-success/15 text-success"
                  title="在线字幕源（免配置开箱即用）"
                  description="已内置启用 SubHD、字幕库、R3Sub、TsukiHime、Kitsunekko、AnimeTosho、迅雷与离线时间轴验轴纠偏。"
                  action={
                    <Button
                      type="button"
                      size="sm"
                      variant={showSubApiKeys ? "secondary" : "outline"}
                      onClick={() => setShowSubApiKeys((v) => !v)}
                    >
                      <Plus data-icon="inline-start" />
                      {showSubApiKeys ? "收起扩展 Key" : "填写可选平台 API Key"}
                    </Button>
                  }
                />
              </CardHeader>
              {(showSubApiKeys ||
                Boolean(form.subtitles.opensubtitles_api_key?.trim()) ||
                Boolean(form.subtitles.subdl_api_key?.trim()) ||
                Boolean(form.subtitles.assrt_token?.trim())) && (
                <CardContent>
                  <div className="grid gap-4 md:grid-cols-3">
                    <Field>
                      <FieldLabel htmlFor="sub-opensub-quick">OpenSubtitles API Key（选填）</FieldLabel>
                      <Input
                        id="sub-opensub-quick"
                        type="password"
                        placeholder="opensubtitles.com 免费申请"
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
                      <FieldLabel htmlFor="sub-subdl-quick">SubDL API Key（选填）</FieldLabel>
                      <Input
                        id="sub-subdl-quick"
                        type="password"
                        placeholder="subdl.com 免费申请"
                        value={form.subtitles.subdl_api_key}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, subdl_api_key: e.target.value },
                          })
                        }
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="sub-assrt-quick">伪射手 Assrt Token（选填）</FieldLabel>
                      <Input
                        id="sub-assrt-quick"
                        type="password"
                        placeholder="assrt.net 密钥"
                        value={form.subtitles.assrt_token ?? ""}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, assrt_token: e.target.value },
                          })
                        }
                      />
                    </Field>
                  </div>
                </CardContent>
              )}
            </Card>
          )}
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
                <Field orientation="horizontal">
                  <div className="flex flex-col gap-0.5">
                    <FieldLabel htmlFor="sub-timing-fail-closed">
                      严格验轴 Fail-Closed（无参考轨或验轴不确定时拒绝落盘）
                    </FieldLabel>
                    <FieldDescription>
                      对齐 finalpi/bazarr：当参考轨提取失败或人声不清晰导致验轴不确定时，拒绝保存未经校验的字幕，且不误拉黑候选。
                    </FieldDescription>
                  </div>
                  <Switch
                    id="sub-timing-fail-closed"
                    checked={form.subtitles.timing_fail_closed ?? false}
                    onCheckedChange={(checked) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, timing_fail_closed: checked },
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
                </Field>
                <Field>
                  <FieldLabel htmlFor="sub-assrt">伪射手（Assrt）API Token</FieldLabel>
                  <Input
                    id="sub-assrt"
                    type="password"
                    placeholder="填写后启用伪射手（含番剧整季 pack_season 与 5次/分钟限流保护）"
                    value={form.subtitles.assrt_token ?? ""}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        subtitles: { ...form.subtitles, assrt_token: e.target.value },
                      })
                    }
                  />
                  <FieldDescription>
                    SubHD、字幕库（Zimuku）、R3Sub、TsukiHime、迅雷、AnimeTosho、SubtitleCat（仅人工）均已内置免 Key 开箱即用。
                  </FieldDescription>
                </Field>

                {/* Built-in Chinese & Community Provider Toggles */}
                <div className="flex flex-col gap-2.5 rounded-xl border border-border/70 bg-background/45 p-3.5">
                  <span className="text-xs font-medium text-muted-foreground">
                    内置免 Key 字幕源与本地同片复用开关
                  </span>
                  <div className="grid gap-2.5 sm:grid-cols-2">
                    <Field orientation="horizontal">
                      <FieldLabel htmlFor="sub-src-subhd">SubHD（多镜像 + 嵌套解压）</FieldLabel>
                      <Switch
                        id="sub-src-subhd"
                        checked={form.subtitles.subhd_enabled ?? true}
                        onCheckedChange={(checked) =>
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, subhd_enabled: checked },
                          })
                        }
                      />
                    </Field>
                    <Field orientation="horizontal">
                      <FieldLabel htmlFor="sub-src-zimuku">字幕库（Zimuku）</FieldLabel>
                      <Switch
                        id="sub-src-zimuku"
                        checked={form.subtitles.zimuku_enabled ?? true}
                        onCheckedChange={(checked) =>
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, zimuku_enabled: checked },
                          })
                        }
                      />
                    </Field>
                    <Field orientation="horizontal">
                      <FieldLabel htmlFor="sub-src-subcat">SubtitleCat（仅人工上传）</FieldLabel>
                      <Switch
                        id="sub-src-subcat"
                        checked={form.subtitles.subtitlecat_enabled ?? true}
                        onCheckedChange={(checked) =>
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, subtitlecat_enabled: checked },
                          })
                        }
                      />
                    </Field>
                    <Field orientation="horizontal">
                      <FieldLabel htmlFor="sub-src-sibling">LocalSibling（同片长本地复用）</FieldLabel>
                      <Switch
                        id="sub-src-sibling"
                        checked={form.subtitles.local_sibling_enabled ?? true}
                        onCheckedChange={(checked) =>
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, local_sibling_enabled: checked },
                          })
                        }
                      />
                    </Field>
                  </div>
                </div>

                {/* Per-site Proxy & R3Sub Auth */}
                <div className="flex flex-col gap-3 rounded-xl border border-border/70 bg-background/45 p-3.5">
                  <div className="flex flex-col gap-0.5">
                    <span className="text-sm font-medium text-foreground">
                      站点级代理回落与 R3Sub 登录（直连优先）
                    </span>
                    <span className="text-xs text-muted-foreground">
                      平时全部直连，仅当目标站点返回 HTTP 403/429 风控或 Cloudflare 质询时才切换对应站点代理。
                    </span>
                  </div>
                  <div className="grid gap-3 sm:grid-cols-2">
                    <Field>
                      <FieldLabel htmlFor="sub-subhd-proxy">SubHD 备用代理 URL</FieldLabel>
                      <Input
                        id="sub-subhd-proxy"
                        placeholder="http://127.0.0.1:7890"
                        value={form.subtitles.subhd_proxy_url ?? ""}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, subhd_proxy_url: e.target.value },
                          })
                        }
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="sub-r3sub-proxy">R3Sub 备用代理 URL</FieldLabel>
                      <Input
                        id="sub-r3sub-proxy"
                        placeholder="http://127.0.0.1:7890"
                        value={form.subtitles.r3sub_proxy_url ?? ""}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, r3sub_proxy_url: e.target.value },
                          })
                        }
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="sub-r3sub-user">R3Sub 论坛账号（选填）</FieldLabel>
                      <Input
                        id="sub-r3sub-user"
                        placeholder="登录邮箱（获取 R3_Vid Cookie）"
                        value={form.subtitles.r3sub_username ?? ""}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, r3sub_username: e.target.value },
                          })
                        }
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="sub-r3sub-pass">R3Sub 论坛密码（选填）</FieldLabel>
                      <Input
                        id="sub-r3sub-pass"
                        type="password"
                        value={form.subtitles.r3sub_password ?? ""}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: { ...form.subtitles, r3sub_password: e.target.value },
                          })
                        }
                      />
                    </Field>
                  </div>
                </div>

                {/* SubHD WeChat Session & Cookie Management */}
                <div className="flex flex-col gap-3 rounded-xl border border-border/70 bg-background/45 p-3.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-col gap-0.5">
                      <span className="text-sm font-medium text-foreground">
                        SubHD 微信验证会话复用与通知
                      </span>
                      <span className="text-xs text-muted-foreground">
                        仅向 SubHD 域名发送 subhd.me.cookies.txt，遇到 6 位微信验证码时可限频通知并引导人工完成验证。
                      </span>
                    </div>
                    <Badge
                      variant={
                        subhdStatusQuery.data?.has_cookie_file ? "secondary" : "outline"
                      }
                    >
                      {subhdStatusQuery.data?.has_cookie_file
                        ? "已加载 Cookie 会话"
                        : "未导入 Cookie"}
                    </Badge>
                  </div>
                  <div className="flex flex-wrap gap-2">
                    <Input
                      className="min-w-0 flex-1 text-xs"
                      type="password"
                      placeholder="粘贴浏览器已过微信验证的 SubHD Cookie（如 PHPSESSID=...; ...）"
                      value={subhdCookieInput}
                      onChange={(e) => setSubhdCookieInput(e.target.value)}
                    />
                    <Button
                      type="button"
                      size="sm"
                      variant="secondary"
                      disabled={
                        !subhdCookieInput.trim() || saveSubhdCookiesMutation.isPending
                      }
                      onClick={() => saveSubhdCookiesMutation.mutate(subhdCookieInput)}
                    >
                      <Save data-icon="inline-start" />
                      {saveSubhdCookiesMutation.isPending ? "写入中..." : "写入会话 Cookie"}
                    </Button>
                  </div>
                  <div className="grid gap-3 sm:grid-cols-2">
                    <Field>
                      <FieldLabel htmlFor="sub-subhd-verify-url">
                        wechat2tg 验证辅助链接（选填）
                      </FieldLabel>
                      <Input
                        id="sub-subhd-verify-url"
                        placeholder="https://your-wechat2tg/verify"
                        value={form.subtitles.subhd_wechat2tg_verify_url ?? ""}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: {
                              ...form.subtitles,
                              subhd_wechat2tg_verify_url: e.target.value,
                            },
                          })
                        }
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="sub-subhd-cookie-dir">
                        Cookie 存储目录（留空默认 cache/subhd）
                      </FieldLabel>
                      <Input
                        id="sub-subhd-cookie-dir"
                        placeholder="留空使用 data/cache/subhd"
                        value={form.subtitles.subhd_cookie_dir ?? ""}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: {
                              ...form.subtitles,
                              subhd_cookie_dir: e.target.value,
                            },
                          })
                        }
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="sub-subhd-notice-url">
                        微信验证通知 Webhook（5 分钟限频）
                      </FieldLabel>
                      <Input
                        id="sub-subhd-notice-url"
                        placeholder="https://notify.example.com/hook"
                        value={form.subtitles.subhd_notice_url ?? ""}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: {
                              ...form.subtitles,
                              subhd_notice_url: e.target.value,
                            },
                          })
                        }
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="sub-subhd-notice-key">通知密钥（Bearer）</FieldLabel>
                      <Input
                        id="sub-subhd-notice-key"
                        type="password"
                        value={form.subtitles.subhd_notice_key ?? ""}
                        onChange={(e) =>
                          setForm({
                            ...form,
                            subtitles: {
                              ...form.subtitles,
                              subhd_notice_key: e.target.value,
                            },
                          })
                        }
                      />
                    </Field>
                  </div>
                </div>
              </FieldGroup>
            </CardContent>
          </Card>
          )}

        </TabsContent>

        {/* 5. 通知推送：Telegram 机器人 + 自定义 Webhook */}
        <TabsContent value="notifications" className="mt-0 flex flex-col gap-4">
          {/* Native Telegram Bot Notifications Card */}
          {(() => {
            const notif: NotificationSettings = {
              ...DEFAULT_NOTIFICATION_SETTINGS,
              ...(form.notifications ?? {}),
            }
            const updateNotif = (patch: Partial<NotificationSettings>) =>
              setForm({
                ...form,
                notifications: { ...notif, ...patch },
              })
            return (
              <Card>
                <CardHeader>
                  <BentoCardHeader
                    icon={Bell}
                    iconTone="bg-chart-3/15 text-chart-3"
                    title="Telegram 机器人通知"
                    description="原生对接 Telegram Bot API：下载到中文字幕、LLM 翻译完成/失败、SubHD 触发微信验证时即时推送提醒（自动脱敏隐藏 Token）。"
                    action={
                      <Switch
                        id="tg-enabled"
                        checked={notif.telegram_enabled}
                        onCheckedChange={(checked) =>
                          updateNotif({ telegram_enabled: checked })
                        }
                        aria-label="启用 Telegram 通知"
                      />
                    }
                  />
                </CardHeader>
                <CardContent className="flex flex-col gap-4">
                  <div className="grid gap-4 md:grid-cols-2">
                    <Field>
                      <FieldLabel htmlFor="tg-token">Bot Token</FieldLabel>
                      <Input
                        id="tg-token"
                        type="password"
                        placeholder="从 @BotFather 获取的 123456:ABC-DEF..."
                        value={notif.telegram_bot_token}
                        onChange={(e) =>
                          updateNotif({ telegram_bot_token: e.target.value })
                        }
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="tg-chat-id">Chat ID</FieldLabel>
                      <Input
                        id="tg-chat-id"
                        placeholder="个人 ID（如 123456789）或群组 ID（如 -100...）"
                        value={notif.telegram_chat_id}
                        onChange={(e) =>
                          updateNotif({ telegram_chat_id: e.target.value })
                        }
                      />
                    </Field>
                  </div>

                  <div className="flex flex-col gap-2.5 rounded-xl border border-border/70 bg-background/45 p-3.5">
                    <span className="text-xs font-medium text-muted-foreground">
                      推送事件开关
                    </span>
                    <div className="grid gap-3 sm:grid-cols-3">
                      <Field orientation="horizontal">
                        <FieldLabel htmlFor="tg-ev-sub">字幕下载成功</FieldLabel>
                        <Switch
                          id="tg-ev-sub"
                          checked={notif.notify_on_subtitle_download}
                          onCheckedChange={(checked) =>
                            updateNotif({ notify_on_subtitle_download: checked })
                          }
                        />
                      </Field>
                      <Field orientation="horizontal">
                        <FieldLabel htmlFor="tg-ev-llm">LLM 翻译完成/失败</FieldLabel>
                        <Switch
                          id="tg-ev-llm"
                          checked={notif.notify_on_llm_translate}
                          onCheckedChange={(checked) =>
                            updateNotif({ notify_on_llm_translate: checked })
                          }
                        />
                      </Field>
                      <Field orientation="horizontal">
                        <FieldLabel htmlFor="tg-ev-subhd">SubHD 微信验证</FieldLabel>
                        <Switch
                          id="tg-ev-subhd"
                          checked={notif.notify_on_subhd_verify}
                          onCheckedChange={(checked) =>
                            updateNotif({ notify_on_subhd_verify: checked })
                          }
                        />
                      </Field>
                    </div>
                  </div>

                  {(showAdvanced ||
                    (notif.telegram_api_base &&
                      notif.telegram_api_base !== "https://api.telegram.org") ||
                    Boolean(notif.telegram_proxy_url?.trim())) ? (
                  <div className="grid gap-4 md:grid-cols-2">
                    <Field>
                      <FieldLabel htmlFor="tg-api-base">
                        Bot API 地址（支持自建反代，默认官方）
                      </FieldLabel>
                      <Input
                        id="tg-api-base"
                        placeholder="https://api.telegram.org"
                        value={notif.telegram_api_base}
                        onChange={(e) =>
                          updateNotif({ telegram_api_base: e.target.value })
                        }
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="tg-proxy">
                        Telegram 专用代理 URL（选填）
                      </FieldLabel>
                      <Input
                        id="tg-proxy"
                        placeholder="如 http://127.0.0.1:7890（直连或已反代可留空）"
                        value={notif.telegram_proxy_url}
                        onChange={(e) =>
                          updateNotif({ telegram_proxy_url: e.target.value })
                        }
                      />
                    </Field>
                  </div>
                  ) : (
                    <p className="text-xs text-muted-foreground">
                      默认直连官方接口（api.telegram.org）。如需配置国内自建反代或本地 HTTP/SOCKS 代理，
                      <button
                        type="button"
                        onClick={() => setShowAdvanced(true)}
                        className="ml-1 cursor-pointer text-primary underline-offset-4 hover:underline"
                      >
                        展开网络与代理选项
                      </button>
                    </p>
                  )}
                </CardContent>
                <CardFooter className="flex flex-wrap items-center justify-between gap-2">
                  <Button
                    type="button"
                    variant="outline"
                    disabled={testMutation.isPending}
                    onClick={() => testMutation.mutate("telegram")}
                  >
                    <Send data-icon="inline-start" />
                    发送测试消息
                  </Button>
                  <span className="text-xs text-muted-foreground">
                    修改后自动保存生效，也可随时点击左侧按钮发送测试通知。
                  </span>
                </CardFooter>
              </Card>
            )
          })()}

          {showAdvanced && (
            <Card>
              <CardHeader>
                <BentoCardHeader
                  icon={SlidersHorizontal}
                  iconTone="bg-chart-4/15 text-chart-4"
                  title="自定义 Webhook 通知（高级可选）"
                  description="如需接入企业微信、飞书、Bark、Apprise 或自建中继服务，可在此统一填写通知回调地址。"
                />
              </CardHeader>
              <CardContent className="grid gap-4 md:grid-cols-3">
                <Field>
                  <FieldLabel htmlFor="notif-llm-hook">LLM 翻译完成 / 失败 Webhook</FieldLabel>
                  <Input
                    id="notif-llm-hook"
                    placeholder="https://notify.example.com/llm"
                    value={form.subtitles.llm_notify_webhook_url ?? ""}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        subtitles: {
                          ...form.subtitles,
                          llm_notify_webhook_url: e.target.value,
                        },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="notif-subhd-hook">SubHD 微信验证提醒 Webhook</FieldLabel>
                  <Input
                    id="notif-subhd-hook"
                    placeholder="https://notify.example.com/subhd"
                    value={form.subtitles.subhd_notice_url ?? ""}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        subtitles: {
                          ...form.subtitles,
                          subhd_notice_url: e.target.value,
                        },
                      })
                    }
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor="notif-subhd-key">Webhook Bearer 密钥（选填）</FieldLabel>
                  <Input
                    id="notif-subhd-key"
                    type="password"
                    value={form.subtitles.subhd_notice_key ?? ""}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        subtitles: {
                          ...form.subtitles,
                          subhd_notice_key: e.target.value,
                        },
                      })
                    }
                  />
                </Field>
              </CardContent>
            </Card>
          )}
        </TabsContent>
      </Tabs>
    </div>
  )
}
