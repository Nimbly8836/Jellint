import { useEffect, useMemo, useState } from "react"
import { useQuery } from "@tanstack/react-query"
import { Link, useLocation } from "react-router-dom"
import {
  Activity,
  ArrowRight,
  Bot,
  CheckCircle2,
  Circle,
  Compass,
  Download,
  Film,
  FolderKanban,
  FolderSync,
  HelpCircle,
  ListChecks,
  Pause,
  Play,
  Rss,
  Settings,
  ShieldCheck,
  Sparkles,
  Subtitles,
  Tv,
  Zap,
} from "lucide-react"

import { BentoCardHeader, KpiStrip, PageHeader } from "@/components/page-chrome"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent } from "@/components/ui/card"
import { Skeleton } from "@/components/ui/skeleton"
import { api } from "@/lib/api"
import { cn } from "@/lib/utils"

type StageId = "discover" | "download" | "organize" | "subtitle" | "jellyfin"

type StageHealth = "ready" | "optional" | "needed"

interface PipelineStage {
  id: StageId
  num: string
  title: string
  shortTitle: string
  subtitle: string
  colorVar: string
  badgeClass: string
  health: StageHealth
  healthLabel: string
  howItWorks: string[]
  builtIn: string[]
  userConfigLabel: string
  settingsTab: string
  featureRoute: string
  featureLabel: string
}

interface ConfigChecklistItem {
  key: string
  title: string
  category: "required" | "optional"
  configured: boolean
  detail: string
  purpose: string
  settingsTab: string
}

const BUILT_IN_FEATURES = [
  {
    title: "5 大免 Key 字幕源 + 多语言路由",
    desc: "内置 TsukiHime（日漫原轨）、R3Sub（港台官中）、迅雷字幕、OpenSubtitles-v3 与 AnimeTosho；英文模式自动使用官方英文片名检索，中英日别名全并发聚合。",
    icon: Subtitles,
    tone: "bg-chart-1/15 text-chart-1",
  },
  {
    title: "FFT 离线声学验轴 & 分段校准",
    desc: "优先抽样内封文本字幕作为零噪声参考轴，无内封时自动回退至音频 VAD / PGS 抽样；识别整段偏移与剪辑换段，拒绝错版与错集字幕。",
    icon: Zap,
    tone: "bg-chart-3/15 text-chart-3",
  },
  {
    title: "错轴字幕持久化黑名单（负缓存）",
    desc: "验轴淘汰或手动拉黑的字幕按「视频指纹 × 候选 Key / 内容哈希」持久化；后续自动抓字幕和巡检自动跳过并顺延测试后续候选，换源洗版后自动失效。",
    icon: ShieldCheck,
    tone: "bg-chart-6/15 text-chart-6",
  },
  {
    title: "错片/错季体检与 tvshow.nfo 锁定",
    desc: "自动发现文件名与刮削片名严重不符、旧版集数溢出、根目录散落第 2+ 季剧集等问题，支持一键写 tvshow.nfo 锁定或安全归位至 Season XX/。",
    icon: FolderKanban,
    tone: "bg-chart-2/15 text-chart-2",
  },
  {
    title: "单进程低占用架构 + 实时任务流",
    desc: "Rust 单进程直接托管前端页面与 API，SQLite 本地持久化，内置磁盘缓存与后台任务取消/原地重试，无需折腾多容器编排全家桶。",
    icon: Activity,
    tone: "bg-chart-5/15 text-chart-5",
  },
] as const

const TASK_TYPE_GUIDE = [
  {
    kind: "sync",
    badge: "同步 · sync",
    title: "媒体库同步与全自动巡检",
    icon: FolderSync,
    tone: "bg-chart-3/15 text-chart-3",
    examples: ["从 Jellyfin 增量同步已有库", "Autopilot 全自动定时巡检"],
    trigger: "手动点击「同步 / 全自动巡检」，或由 Autopilot 定时触发",
    behavior:
      "只读拉取 Jellyfin 资料库（自动忽略排除库），刷新本地缺字幕与命名状态；Autopilot 会按顺序依次串联下方 6 个巡检子步骤。",
    safety: "不改动任何视频文件，可随时重复运行。",
  },
  {
    kind: "download",
    badge: "下载 · download",
    title: "自动搜种、推种与入库追踪",
    icon: Download,
    tone: "bg-chart-1/15 text-chart-1",
    examples: ["求片自动搜种推种", "下载页手动推送种子", "完成后硬链接入库"],
    trigger: "发现页求片、请求队列重试、下载页手动推种",
    behavior:
      "并发检索已启用的 Torznab / 番剧 RSS → 按规则打分（模糊灰区交 LLM 复核防错片）→ 推送 Transmission 并打上 jellint 标签，完成后自动硬链接入库。",
    safety: "任务中心默认只展示 Jellint 自身发起的任务，不干扰外部做种。",
  },
  {
    kind: "organize",
    badge: "整理 · organize",
    title: "硬链重命名、体检与字幕去重",
    icon: FolderKanban,
    tone: "bg-chart-2/15 text-chart-2",
    examples: ["单部/批量规范整理", "剧集分季文件整理", "LLM 目录体检", "重复字幕字节去重"],
    trigger: "媒体库「预览整理 / 整理剧集文件」、文件检查页清理、Autopilot 自动整理",
    behavior:
      "先 dry-run 预览路径变更再执行；优先硬链接零空间整理不伤保种；自动避开 OP/ED/映像特典，清理重复字幕副本时永远保留主字幕。",
    safety: "不覆盖同名文件，所有危险删除操作均有二次确认。",
  },
  {
    kind: "subtitle",
    badge: "字幕 · subtitle",
    title: "多语抓字幕、验轴与 LLM 翻译",
    icon: Subtitles,
    tone: "bg-chart-6/15 text-chart-6",
    examples: ["单条字幕下载验轴", "剧集整季包拆解", "批量/巡检补中字", "LLM 双语 ASS 翻译"],
    trigger: "搜字幕手动下载、媒体库批量自动抓字幕、LLM 一键翻译、Autopilot 补字",
    behavior:
      "TMDB 多语言片名 7 源并发检索 → 离线参考轴 FFT 对齐（自动移轴/分段校准）→ 错轴自动记入黑名单并顺延测试后续候选；LLM 翻译带断点缓存与 429 限流熔断。",
    safety: "运行中随时可点「取消」（连带终止 ffmpeg 子进程），失败可「原地重试」不堆叠新任务。",
  },
] as const

export function GuidePage() {
  const location = useLocation()
  const [selectedStage, setSelectedStage] = useState<StageId>("discover")
  const [autoPlay, setAutoPlay] = useState(true)

  useEffect(() => {
    if (location.hash === "#tasks") {
      const el = document.getElementById("tasks")
      if (el) {
        el.scrollIntoView({ behavior: "smooth", block: "start" })
      }
    }
  }, [location.hash])

  const settingsQuery = useQuery({
    queryKey: ["settings"],
    queryFn: api.getSettings,
  })
  const indexersQuery = useQuery({
    queryKey: ["indexers"],
    queryFn: api.listIndexers,
  })
  const statsQuery = useQuery({
    queryKey: ["dashboard-stats", "all"],
    queryFn: () => api.dashboardStats("all"),
  })

  const s = settingsQuery.data
  const indexers = indexersQuery.data ?? []
  const enabledIndexers = indexers.filter((i) => i.enabled).length

  const stages = useMemo<PipelineStage[]>(() => {
    const hasTmdb = Boolean(s?.tmdb.api_key?.trim())
    const hasJellyfin = Boolean(s?.jellyfin.url?.trim() && s?.jellyfin.api_key?.trim())
    const hasMapping = Boolean(
      s?.jellyfin.path_prefix?.trim() && s?.jellyfin.local_path_prefix?.trim()
    )
    const hasDirs = Boolean(
      s?.organizer.movies_dir?.trim() && s?.organizer.series_dir?.trim()
    )
    const hasTr = Boolean(s?.transmission.url?.trim())
    const hasExtraSubKeys = Boolean(
      s?.subtitles.opensubtitles_api_key?.trim() || s?.subtitles.subdl_api_key?.trim()
    )
    const hasLlm = Boolean(
      s?.subtitles.llm_enabled && s?.subtitles.llm_base_url?.trim() && s?.subtitles.llm_model?.trim()
    )

    return [
      {
        id: "discover",
        num: "01",
        title: "发现影视与一键求片",
        shortTitle: "发现求片",
        subtitle: "TMDB 趋势墙 · 演职员联动 · 已入库标记",
        colorVar: "var(--chart-1)",
        badgeClass: "bg-chart-1/15 text-chart-1",
        health: hasTmdb ? "ready" : "needed",
        healthLabel: hasTmdb ? "已就绪" : "待填 TMDB Key",
        howItWorks: [
          "通过 TMDB 拉取热门趋势、高分推荐与多维筛选海报墙，实时比对本地媒体库标记「已在库」。",
          "点开任意作品可查看简介、演职员表与同导演/演员作品，一键提交求片请求进入自动追剧队列。",
          "同一份 TMDB 元数据同时服务于后续的「多语言片名字幕检索」和「错片/错季身份体检」。",
        ],
        builtIn: ["Seerr 风格详情弹窗", "已入库状态自动去重", "本地海报代理缓存"],
        userConfigLabel: hasTmdb ? "TMDB API Key 已配置" : "需填写 TMDB API Key",
        settingsTab: "services",
        featureRoute: "/discover",
        featureLabel: "前往发现页",
      },
      {
        id: "download",
        num: "02",
        title: "择优搜种与自动推种",
        shortTitle: "搜种推种",
        subtitle: "Torznab / 番剧 RSS → 评分审核 → Transmission",
        colorVar: "var(--chart-5)",
        badgeClass: "bg-chart-5/15 text-chart-5",
        health: enabledIndexers > 0 && hasTr ? "ready" : "optional",
        healthLabel:
          enabledIndexers > 0 && hasTr
            ? `${enabledIndexers} 索引源已连通`
            : "按需配置（追剧用）",
        howItWorks: [
          "求片入队后并发检索已启用的 Prowlarr/Jackett Torznab 索引器与番剧 RSS 源。",
          "内置解析与评分引擎按分辨率、压制组、中字标签与做种数打分；模糊灰区可自动交由 LLM 复核防错片。",
          "高分命中的种子自动推送至 Transmission，下载任务页仅聚焦 Jellint 发起的任务并实时追踪进度。",
        ],
        builtIn: ["正则标题与集数解析", "三区间代码打分引擎", "只盯自家任务防刷屏"],
        userConfigLabel:
          enabledIndexers > 0 && hasTr
            ? `已启用 ${enabledIndexers} 个索引源 · Transmission 已配置`
            : "仅自动下载追剧时需要配置索引源与 Transmission",
        settingsTab: enabledIndexers > 0 ? "downloader" : "indexers",
        featureRoute: "/downloads",
        featureLabel: "查看下载任务",
      },
      {
        id: "organize",
        num: "03",
        title: "硬链接整理与身份体检",
        shortTitle: "硬链体检",
        subtitle: "零空间硬链 · 自定义模板 · 错片错季自愈",
        colorVar: "var(--chart-2)",
        badgeClass: "bg-chart-2/15 text-chart-2",
        health: hasDirs && hasMapping ? "ready" : hasDirs ? "optional" : "needed",
        healthLabel: hasDirs && hasMapping ? "已就绪" : "待完善目录/映射",
        howItWorks: [
          "下载完成后优先使用硬链接（Hardlink）将影片按自定义模板整理进电影/剧集/日漫目录，零额外占用且不伤保种。",
          "支持进入已有剧集目录规范化分季与文件名，自动过滤 OP/ED/映像特典防止误伤。",
          "「错片/错季体检」扫描目录内真实文件名与 TMDB 分集标题，一键修正错刮片名、写入 tvshow.nfo 锁定或移入正确 Season 目录。",
        ],
        builtIn: ["硬链接零空间整理", "错片/错季自动检测", "tvshow.nfo 原子写入"],
        userConfigLabel:
          hasDirs && hasMapping
            ? "目标目录与路径映射均已配置"
            : "请确认目标目录及 Jellyfin 宿主机路径前缀映射",
        settingsTab: hasDirs ? "services" : "organizer",
        featureRoute: "/library",
        featureLabel: "前往媒体库",
      },
      {
        id: "subtitle",
        num: "04",
        title: "7 源多语字幕 · 验轴 · LLM 翻译",
        shortTitle: "字幕验轴",
        subtitle: "5 源免 Key · FFT 对轴 · 黑名单 · 双语 ASS",
        colorVar: "var(--chart-6)",
        badgeClass: "bg-chart-6/15 text-chart-6",
        health: "ready",
        healthLabel: hasLlm
          ? "全功能就绪（含 LLM）"
          : hasExtraSubKeys
            ? "增强模式就绪"
            : "内置 5 源开箱即用",
        howItWorks: [
          "自动拉取 TMDB 简中/繁中/英文/原名多语别名，按站点语言习惯并发检索（英文模式强制用英文片名搜索）。",
          "下载落盘前通过内封文本轨或音频 VAD/PGS 抽样建立参考轴，用 FFT 互相关与分段校准拦截错版/错集，失败项自动写入黑名单防重复踩坑。",
          "若无中文字幕且已开启 LLM，自动提取内封文本轨或拉取已验轴的在线英文字幕，分批生成带文化注释的双语 ASS。",
        ],
        builtIn: [
          "5 大免 Key 字幕源",
          "FFT 离线验轴与分段校准",
          "验轴黑名单与跨站哈希去重",
        ],
        userConfigLabel: hasLlm
          ? `LLM 已启用 (${s?.subtitles.llm_model}) · 额外字幕 Key ${hasExtraSubKeys ? "已配" : "未填"}`
          : "内置 5 源零配置可用；OpenSubtitles/SubDL Key 与 LLM 均为按需增强",
        settingsTab: "subtitles",
        featureRoute: "/library?filter=missing_sub",
        featureLabel: "查看缺字幕影片",
      },
      {
        id: "jellyfin",
        num: "05",
        title: "Jellyfin 联动与无人值守巡检",
        shortTitle: "Jellyfin 闭环",
        subtitle: "增量同步 · 自动刷新 · Autopilot 定时巡检",
        colorVar: "var(--chart-3)",
        badgeClass: "bg-chart-3/15 text-chart-3",
        health: hasJellyfin ? "ready" : "needed",
        healthLabel: hasJellyfin
          ? s?.autopilot.enabled
            ? `托管中 · 每 ${s.autopilot.interval_minutes}m`
            : "已连接 Jellyfin"
          : "待连接 Jellyfin",
        howItWorks: [
          "一键同步现有 Jellyfin 媒体库（支持排除指定资料库），实时统计存储占用、字幕覆盖率与命名规范度。",
          "每当整理入库、修正身份或补齐字幕后，自动触发 Jellyfin 局部/全库刷新，无需手动点扫描。",
          "开启 Autopilot 后，后台按设定周期自动循环执行：同步库 → 下载入库 → 清理重复垃圾字幕 → 轮询补中字 → LLM 兜底。",
        ],
        builtIn: ["实时仪表盘与侧边栏计数", "任务中心实时日志", "可随时取消/原地重试"],
        userConfigLabel: hasJellyfin
          ? s?.autopilot.enabled
            ? `Jellyfin 已连接 · Autopilot 每 ${s.autopilot.interval_minutes} 分钟巡检`
            : "Jellyfin 已连接 · 可在「全自动托管」开启定时巡检"
          : "需填写 Jellyfin 地址与 API Key",
        settingsTab: hasJellyfin ? "autopilot" : "services",
        featureRoute: "/tasks",
        featureLabel: "查看任务中心",
      },
    ]
  }, [s, enabledIndexers])

  // Gentle auto-walkthrough cycling through stages every 4.5s until user interacts
  useEffect(() => {
    if (!autoPlay) return
    const order: StageId[] = ["discover", "download", "organize", "subtitle", "jellyfin"]
    const timer = window.setInterval(() => {
      setSelectedStage((curr) => {
        const idx = order.indexOf(curr)
        return order[(idx + 1) % order.length]
      })
    }, 4500)
    return () => window.clearInterval(timer)
  }, [autoPlay])

  const checklist = useMemo<ConfigChecklistItem[]>(() => {
    if (!s) return []
    const hasTmdb = Boolean(s.tmdb.api_key?.trim())
    const hasJf = Boolean(s.jellyfin.url?.trim() && s.jellyfin.api_key?.trim())
    const hasJfMap = Boolean(
      s.jellyfin.path_prefix?.trim() && s.jellyfin.local_path_prefix?.trim()
    )
    const hasDirs = Boolean(
      s.organizer.movies_dir?.trim() && s.organizer.series_dir?.trim()
    )
    const hasTr = Boolean(s.transmission.url?.trim())
    const hasSubKeys = Boolean(
      s.subtitles.opensubtitles_api_key?.trim() || s.subtitles.subdl_api_key?.trim()
    )
    const hasLlm = Boolean(
      s.subtitles.llm_enabled && s.subtitles.llm_base_url?.trim() && s.subtitles.llm_model?.trim()
    )

    return [
      {
        key: "tmdb",
        title: "TMDB API Key",
        category: "required",
        configured: hasTmdb,
        detail: hasTmdb ? `已配置（语言 ${s.tmdb.language || "zh-CN"}）` : "尚未填写",
        purpose: "驱动发现页海报墙、演职员关联、多语言字幕片名与错片/错季体检。",
        settingsTab: "services",
      },
      {
        key: "jellyfin",
        title: "Jellyfin 地址与 API Key",
        category: "required",
        configured: hasJf,
        detail: hasJf ? s.jellyfin.url : "尚未填写",
        purpose: "同步现有媒体库并追踪缺字幕/命名状态，整理后自动刷新 Jellyfin。",
        settingsTab: "services",
      },
      {
        key: "mapping",
        title: "容器 → 宿主机路径前缀映射",
        category: "required",
        configured: hasJfMap,
        detail: hasJfMap
          ? `${s.jellyfin.path_prefix} → ${s.jellyfin.local_path_prefix}`
          : "未设置映射（若与 Jellyfin 同机同路径可留空）",
        purpose: "让本机 Rust 服务能直接读写 Jellyfin 报告的 NAS 路径，完成验轴与重命名。",
        settingsTab: "services",
      },
      {
        key: "dirs",
        title: "媒体库目标目录（电影/剧集/日漫）",
        category: "required",
        configured: hasDirs,
        detail: hasDirs
          ? `${s.organizer.movies_dir} · ${s.organizer.series_dir}`
          : "尚未配置目标目录",
        purpose: "决定硬链接入库与规范重命名的最终归档路径及命名模板。",
        settingsTab: "organizer",
      },
      {
        key: "indexers",
        title: "Torznab / 番剧 RSS 索引源",
        category: "optional",
        configured: enabledIndexers > 0,
        detail:
          enabledIndexers > 0
            ? `已启用 ${enabledIndexers} / ${indexers.length} 个索引源`
            : "未启用（仅求片自动搜种需要）",
        purpose: "对接 Prowlarr、Jackett 或蜜柑等番剧 RSS，用于求片自动搜种。",
        settingsTab: "indexers",
      },
      {
        key: "transmission",
        title: "Transmission RPC 下载器",
        category: "optional",
        configured: hasTr,
        detail: hasTr ? s.transmission.url : "未配置（仅自动下载需要）",
        purpose: "接收推送的种子并监听下载完成状态，完成后自动硬链入库。",
        settingsTab: "downloader",
      },
      {
        key: "subkeys",
        title: "OpenSubtitles / SubDL API Key",
        category: "optional",
        configured: hasSubKeys,
        detail: hasSubKeys
          ? [
              s.subtitles.opensubtitles_api_key?.trim() ? "OpenSubtitles" : null,
              s.subtitles.subdl_api_key?.trim() ? "SubDL" : null,
            ]
              .filter(Boolean)
              .join(" + ") + " 已配置"
          : "未填写（已内置 5 个免 Key 源可直接用）",
        purpose: "补充欧美冷门剧集与英文字幕源，提高冷门片命中率。",
        settingsTab: "subtitles",
      },
      {
        key: "llm",
        title: "OpenAI 兼容 LLM 翻译与审核引擎",
        category: "optional",
        configured: hasLlm,
        detail: hasLlm
          ? `已启用 · 模型 ${s.subtitles.llm_model}`
          : "未开启（缺中字时自动翻译双语 ASS 用）",
        purpose: "将内封或已验轴的英文字幕翻译为双语 ASS，并可在灰区审核种子/字幕。",
        settingsTab: "subtitles",
      },
      {
        key: "autopilot",
        title: "Autopilot 无人值守定时巡检",
        category: "optional",
        configured: Boolean(s.autopilot.enabled),
        detail: s.autopilot.enabled
          ? `已开启 · 每 ${s.autopilot.interval_minutes} 分钟自动巡检`
          : "已关闭（可随时手动一键触发）",
        purpose: "定时自动同步库、入库下载、清理重复垃圾字幕并轮询补齐缺失中字。",
        settingsTab: "autopilot",
      },
    ]
  }, [s, enabledIndexers, indexers.length])

  const requiredItems = checklist.filter((i) => i.category === "required")
  const optionalItems = checklist.filter((i) => i.category === "optional")
  const requiredDone = requiredItems.filter((i) => i.configured).length
  const optionalDone = optionalItems.filter((i) => i.configured).length
  const activeStage = stages.find((st) => st.id === selectedStage) ?? stages[0]
  const autopilotActive = Boolean(s?.autopilot.enabled)
  const autopilotSteps = useMemo(
    () => [
      {
        num: "1",
        label: "同步 Jellyfin 媒体库",
        enabled: Boolean(s?.autopilot.auto_sync_jellyfin),
        desc: "增量拉取新片并更新字幕覆盖率与命名规范状态",
      },
      {
        num: "2",
        label: "重试待搜种求片请求",
        enabled: Boolean(s?.autopilot.auto_retry_requests),
        desc: "对未找到种子的求片自动复搜 Torznab / RSS",
      },
      {
        num: "3",
        label: "清理重复垃圾字幕",
        enabled: Boolean(s?.autopilot.auto_cleanup_dup_subtitles),
        desc: "字节去重冗余字幕编号副本，始终保留主字幕",
      },
      {
        num: "4",
        label: "自动整理规范命名",
        enabled: Boolean(s?.autopilot.auto_organize_library),
        desc: "按模板硬链/重命名待整理条目并补充 tmdbid",
      },
      {
        num: "5",
        label: "轮询抓取缺失中字",
        enabled: Boolean(s?.autopilot.auto_grab_subtitles),
        desc: "多语言 7 源并发检索 + FFT 验轴 + 跳过黑名单",
      },
      {
        num: "6",
        label: "LLM 双语翻译兜底",
        enabled: Boolean(s?.autopilot.auto_llm_translate_fallback && s?.subtitles.llm_enabled),
        desc: "无中字时提取内封或拉取已验轴英字生成双语 ASS",
      },
    ],
    [s]
  )

  // Node X centers inside viewBox 0..1080
  const nodePositions: Array<{ id: StageId; cx: number }> = [
    { id: "discover", cx: 112 },
    { id: "download", cx: 326 },
    { id: "organize", cx: 540 },
    { id: "subtitle", cx: 754 },
    { id: "jellyfin", cx: 968 },
  ]

  const statusDotColor = (health: StageHealth) => {
    if (health === "ready") return "var(--success)"
    if (health === "needed") return "var(--destructive)"
    return "var(--warning)"
  }

  return (
    <div className="flex flex-col gap-5">
      <PageHeader
        eyebrow="ARCHITECTURE & SETUP"
        title="运行原理与配置引导"
        description="一图看懂 Jellint 全链路如何自动运行，实时检查哪些能力开箱即用、哪些项目需要你自行配置。"
        icon={HelpCircle}
        iconTone="bg-chart-1/15 text-chart-1 ring-chart-1/25"
        actions={
          <>
            <Button
              size="sm"
              variant="outline"
              className="rounded-xl"
              onClick={() => setAutoPlay((v) => !v)}
            >
              {autoPlay ? (
                <Pause data-icon="inline-start" />
              ) : (
                <Play data-icon="inline-start" />
              )}
              {autoPlay ? "暂停演示" : "自动演示"}
            </Button>
            <Button
              size="sm"
              className="rounded-xl"
              render={<Link to="/settings?tab=services" />}
            >
              <Settings data-icon="inline-start" />
              前往系统设置
            </Button>
          </>
        }
      />

      <KpiStrip
        items={[
          {
            label: "核心必填配置",
            value: settingsQuery.isLoading
              ? "—"
              : `${requiredDone} / ${requiredItems.length}`,
            icon: CheckCircle2,
            tone:
              requiredDone === requiredItems.length
                ? "bg-success/15 text-success"
                : "bg-warning/15 text-warning",
          },
          {
            label: "可选增强扩展",
            value: settingsQuery.isLoading
              ? "—"
              : `${optionalDone} / ${optionalItems.length}`,
            icon: Sparkles,
            tone: "bg-chart-6/15 text-chart-6",
          },
          {
            label: "内置免 Key 字幕源",
            value: "5 源可用",
            icon: Subtitles,
            tone: "bg-chart-1/15 text-chart-1",
          },
          {
            label: "Autopilot 巡检",
            value: autopilotActive
              ? `每 ${s?.autopilot.interval_minutes}m`
              : "手动模式",
            icon: Bot,
            tone: autopilotActive
              ? "bg-success/15 text-success"
              : "bg-muted text-muted-foreground",
          },
          {
            label: "当前纳管媒体",
            value: statsQuery.data ? `${statsQuery.data.total_media} 部` : "—",
            icon: Film,
            tone: "bg-chart-2/15 text-chart-2",
          },
        ]}
      />

      {/* Interactive Animated Pipeline Diagram */}
      <Card className="overflow-hidden rounded-2xl border-0 bg-card/90 shadow-xs ring-1 ring-border/80">
        <CardContent className="flex flex-col gap-5 p-5">
          <BentoCardHeader
            icon={Zap}
            iconTone="bg-primary/15 text-primary"
            title="全自动影视与字幕运行闭环"
            description="点击任意环节查看内部执行机制与对应配置入口；节点圆点实时反映当前系统配置状态"
            action={
              <div className="flex flex-wrap items-center gap-3 text-xs text-muted-foreground">
                <span className="flex items-center gap-1.5">
                  <span className="size-2 rounded-full bg-success" />
                  已就绪
                </span>
                <span className="flex items-center gap-1.5">
                  <span className="size-2 rounded-full bg-warning" />
                  按需可选
                </span>
                <span className="flex items-center gap-1.5">
                  <span className="size-2 rounded-full bg-destructive" />
                  待配置
                </span>
              </div>
            }
          />

          {/* Responsive Animated SVG Pipeline (100% OKLch CSS Variable Driven) */}
          <div className="w-full overflow-x-auto pb-1">
            <div className="min-w-[760px] rounded-2xl border border-border/70 bg-background/55 p-3">
              <svg
                viewBox="0 0 1080 286"
                className="block h-auto w-full select-none"
                role="img"
                aria-label="Jellint 实时运行架构动画图"
              >
                <defs>
                  <linearGradient id="jellint-rail-grad" x1="0" y1="0" x2="1" y2="0">
                    <stop offset="0%" stopColor="var(--chart-1)" />
                    <stop offset="35%" stopColor="var(--chart-5)" />
                    <stop offset="68%" stopColor="var(--chart-6)" />
                    <stop offset="100%" stopColor="var(--chart-3)" />
                  </linearGradient>
                  <filter id="jellint-pulse-glow" x="-50%" y="-50%" width="200%" height="200%">
                    <feGaussianBlur stdDeviation="3.5" result="blur" />
                    <feMerge>
                      <feMergeNode in="blur" />
                      <feMergeNode in="SourceGraphic" />
                    </feMerge>
                  </filter>
                </defs>

                {/* Main Forward Pipeline Rail */}
                <path
                  d="M 112 104 L 968 104"
                  fill="none"
                  stroke="url(#jellint-rail-grad)"
                  strokeWidth="2.5"
                  strokeOpacity="0.45"
                  strokeDasharray="6 6"
                  className="jellint-dash-flow"
                />

                {/* Animated Flowing Light Packets along Main Rail */}
                <circle r="4.5" fill="var(--primary)" filter="url(#jellint-pulse-glow)">
                  <animateMotion dur="4.2s" repeatCount="indefinite" path="M 112 104 L 968 104" />
                </circle>
                <circle r="3.5" fill="var(--chart-3)" filter="url(#jellint-pulse-glow)">
                  <animateMotion
                    dur="4.2s"
                    begin="2.1s"
                    repeatCount="indefinite"
                    path="M 112 104 L 968 104"
                  />
                </circle>

                {/* Return Autopilot Feedback Arc */}
                <path
                  d="M 968 164 C 968 242, 112 242, 112 164"
                  fill="none"
                  stroke={autopilotActive ? "var(--success)" : "var(--border)"}
                  strokeWidth="2"
                  strokeOpacity={autopilotActive ? "0.55" : "0.6"}
                  strokeDasharray="5 6"
                  className={autopilotActive ? "jellint-dash-flow-reverse" : undefined}
                />
                {autopilotActive && (
                  <circle r="3.5" fill="var(--success)" filter="url(#jellint-pulse-glow)">
                    <animateMotion
                      dur="6s"
                      repeatCount="indefinite"
                      path="M 968 164 C 968 242, 112 242, 112 164"
                    />
                  </circle>
                )}

                {/* 5 Interactive Stage Nodes */}
                {nodePositions.map(({ id, cx }) => {
                  const st = stages.find((item) => item.id === id)!
                  const isActive = st.id === selectedStage
                  const x = cx - 90
                  const y = 40
                  return (
                    <g
                      key={st.id}
                      transform={`translate(${x}, ${y})`}
                      className="cursor-pointer"
                      onClick={() => {
                        setAutoPlay(false)
                        setSelectedStage(st.id)
                      }}
                    >
                      {/* Active highlight halo */}
                      {isActive && (
                        <rect
                          x="-4"
                          y="-4"
                          width="188"
                          height="132"
                          rx="19"
                          fill="none"
                          stroke={st.colorVar}
                          strokeWidth="2"
                          strokeOpacity="0.65"
                        >
                          <animate
                            attributeName="stroke-opacity"
                            values="0.35;0.9;0.35"
                            dur="2.2s"
                            repeatCount="indefinite"
                          />
                        </rect>
                      )}
                      <rect
                        width="180"
                        height="124"
                        rx="16"
                        fill="var(--card)"
                        stroke={isActive ? st.colorVar : "var(--border)"}
                        strokeWidth={isActive ? "1.6" : "1.1"}
                      />
                      {/* Stage Number Chip */}
                      <rect
                        x="12"
                        y="12"
                        width="28"
                        height="22"
                        rx="7"
                        fill={st.colorVar}
                        fillOpacity="0.16"
                      />
                      <text
                        x="26"
                        y="27"
                        textAnchor="middle"
                        fill={st.colorVar}
                        fontSize="11"
                        fontWeight="700"
                        className="font-mono"
                      >
                        {st.num}
                      </text>

                      {/* Live Health Pulse Dot */}
                      <circle
                        cx="162"
                        cy="23"
                        r="4.5"
                        fill={statusDotColor(st.health)}
                      >
                        {st.health === "ready" && (
                          <animate
                            attributeName="opacity"
                            values="0.5;1;0.5"
                            dur="2.4s"
                            repeatCount="indefinite"
                          />
                        )}
                      </circle>

                      <text
                        x="14"
                        y="56"
                        fill="var(--foreground)"
                        fontSize="14"
                        fontWeight="600"
                      >
                        {st.shortTitle}
                      </text>
                      <text
                        x="14"
                        y="76"
                        fill="var(--muted-foreground)"
                        fontSize="10.5"
                      >
                        {st.subtitle.length > 21
                          ? `${st.subtitle.slice(0, 21)}…`
                          : st.subtitle}
                      </text>

                      {/* Bottom status pill inside SVG node */}
                      <rect
                        x="12"
                        y="90"
                        width="156"
                        height="22"
                        rx="7"
                        fill="var(--secondary)"
                      />
                      <text
                        x="90"
                        y="105"
                        textAnchor="middle"
                        fill={statusDotColor(st.health)}
                        fontSize="10.5"
                        fontWeight="600"
                      >
                        {st.healthLabel}
                      </text>
                    </g>
                  )
                })}

                {/* Bottom Autopilot Capsule */}
                <g transform="translate(260, 224)">
                  <rect
                    width="560"
                    height="40"
                    rx="20"
                    fill="var(--card)"
                    stroke={autopilotActive ? "var(--success)" : "var(--border)"}
                    strokeOpacity={autopilotActive ? "0.55" : "0.9"}
                    strokeWidth="1.2"
                  />
                  <circle
                    cx="24"
                    cy="20"
                    r="4.5"
                    fill={autopilotActive ? "var(--success)" : "var(--muted-foreground)"}
                  >
                    {autopilotActive && (
                      <animate
                        attributeName="r"
                        values="3.5;5.5;3.5"
                        dur="2.2s"
                        repeatCount="indefinite"
                      />
                    )}
                  </circle>
                  <text
                    x="40"
                    y="24"
                    fill="var(--foreground)"
                    fontSize="11.5"
                    fontWeight="500"
                  >
                    {autopilotActive
                      ? `Autopilot 巡检运行中（每 ${s?.autopilot.interval_minutes} 分钟）：同步库 → 入库 → 清垃圾字幕 → 补中字 → LLM 兜底`
                      : "Autopilot 定时巡检当前未开启（可随时一键手动巡检，或在「设置 → 全自动托管」开启）"}
                  </text>
                </g>
              </svg>
            </div>
          </div>

          {/* Active Stage Deep-Dive Panel */}
          <div
            key={activeStage.id}
            className="jellint-fade-up grid gap-4 rounded-xl border border-border/70 bg-background/45 p-4 lg:grid-cols-3"
          >
            <div className="flex flex-col gap-2.5 lg:col-span-2">
              <div className="flex flex-wrap items-center gap-2">
                <Badge className={cn("border-0 font-mono", activeStage.badgeClass)}>
                  STAGE {activeStage.num}
                </Badge>
                <h3 className="text-sm font-semibold">{activeStage.title}</h3>
                <Badge
                  variant="outline"
                  className={cn(
                    "border-0",
                    activeStage.health === "ready"
                      ? "bg-success/15 text-success"
                      : activeStage.health === "needed"
                        ? "bg-destructive/15 text-destructive"
                        : "bg-warning/15 text-warning"
                  )}
                >
                  {activeStage.healthLabel}
                </Badge>
              </div>
              <div className="flex flex-col gap-1.5 text-xs leading-relaxed text-muted-foreground">
                {activeStage.howItWorks.map((line, i) => (
                  <div key={i} className="flex items-start gap-2">
                    <span className="mt-1 size-1.5 shrink-0 rounded-full bg-primary" />
                    <span>{line}</span>
                  </div>
                ))}
              </div>
            </div>

            <div className="flex flex-col justify-between gap-3 rounded-xl border border-border/60 bg-card/75 p-3.5">
              <div className="flex flex-col gap-2">
                <span className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                  内置免配置能力
                </span>
                <div className="flex flex-wrap gap-1.5">
                  {activeStage.builtIn.map((cap) => (
                    <Badge key={cap} variant="secondary" className="text-[11px]">
                      {cap}
                    </Badge>
                  ))}
                </div>
                <span className="pt-1 text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                  当前配置状态
                </span>
                <p className="text-xs text-foreground">{activeStage.userConfigLabel}</p>
              </div>
              <div className="flex flex-wrap gap-2">
                <Button
                  size="sm"
                  className="flex-1 rounded-xl"
                  render={<Link to={`/settings?tab=${activeStage.settingsTab}`} />}
                >
                  <Settings data-icon="inline-start" />
                  去配置
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  className="flex-1 rounded-xl"
                  render={<Link to={activeStage.featureRoute} />}
                >
                  {activeStage.featureLabel}
                  <ArrowRight data-icon="inline-end" />
                </Button>
              </div>
            </div>
          </div>
        </CardContent>
      </Card>

      {/* Task Types & Autopilot Execution Reference */}
      <Card
        id="tasks"
        className="scroll-mt-6 rounded-2xl border-0 bg-card/90 shadow-xs ring-1 ring-border/80"
      >
        <CardContent className="flex flex-col gap-5 p-5">
          <BentoCardHeader
            icon={ListChecks}
            iconTone="bg-chart-4/15 text-chart-4"
            title="各种后台任务说明（对应「任务中心」4 大分类）"
            description="了解每类后台任务何时触发、在后台做什么、以及是否支持取消或原地重试"
            action={
              <Button
                size="sm"
                variant="outline"
                className="rounded-xl"
                render={<Link to="/tasks" />}
              >
                前往任务中心
                <ArrowRight data-icon="inline-end" />
              </Button>
            }
          />

          <div className="grid gap-3.5 md:grid-cols-2">
            {TASK_TYPE_GUIDE.map((item) => {
              const Icon = item.icon
              return (
                <div
                  key={item.kind}
                  className="flex flex-col gap-2.5 rounded-xl border border-border/70 bg-background/45 p-4"
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2.5">
                      <div
                        className={cn(
                          "flex size-8 shrink-0 items-center justify-center rounded-lg",
                          item.tone
                        )}
                      >
                        <Icon className="size-4" />
                      </div>
                      <span className="text-sm font-semibold">{item.title}</span>
                    </div>
                    <Badge variant="secondary" className="font-mono text-[11px]">
                      {item.badge}
                    </Badge>
                  </div>

                  <div className="flex flex-wrap gap-1.5">
                    {item.examples.map((ex) => (
                      <Badge key={ex} variant="outline" className="text-[11px]">
                        {ex}
                      </Badge>
                    ))}
                  </div>

                  <div className="flex flex-col gap-1 text-xs leading-relaxed text-muted-foreground">
                    <div>
                      <span className="font-medium text-foreground">触发方式：</span>
                      {item.trigger}
                    </div>
                    <div>
                      <span className="font-medium text-foreground">执行内容：</span>
                      {item.behavior}
                    </div>
                    <div>
                      <span className="font-medium text-foreground">安全与控制：</span>
                      {item.safety}
                    </div>
                  </div>
                </div>
              )
            })}
          </div>

          {/* Autopilot 6-Step Live Pipeline Strip */}
          <div className="flex flex-col gap-3 rounded-xl border border-border/70 bg-background/45 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <Bot className="size-4 text-primary" />
                <span className="text-sm font-semibold">
                  Autopilot 全自动巡检 6 步执行顺序
                </span>
                <Badge
                  className={cn(
                    "border-0 text-[11px]",
                    autopilotActive
                      ? "bg-success/15 text-success"
                      : "bg-muted text-muted-foreground"
                  )}
                >
                  {autopilotActive
                    ? `定时托管已开启 · 每 ${s?.autopilot.interval_minutes} 分钟`
                    : "定时托管已关闭（可手动点「全自动巡检」单次运行）"}
                </Badge>
              </div>
              <Button
                size="sm"
                variant="ghost"
                className="rounded-xl"
                render={<Link to="/settings?tab=autopilot" />}
              >
                调整巡检开关
                <ArrowRight data-icon="inline-end" />
              </Button>
            </div>

            <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
              {autopilotSteps.map((step) => (
                <div
                  key={step.num}
                  className={cn(
                    "flex items-start gap-2.5 rounded-xl border px-3 py-2.5",
                    step.enabled
                      ? "border-border/75 bg-card/80"
                      : "border-border/50 bg-background/30 opacity-65"
                  )}
                >
                  <span
                    className={cn(
                      "mt-0.5 flex size-5 shrink-0 items-center justify-center rounded-full font-mono text-[11px] font-semibold tabular-nums",
                      step.enabled
                        ? "bg-success/15 text-success"
                        : "bg-muted text-muted-foreground"
                    )}
                  >
                    {step.num}
                  </span>
                  <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <div className="flex items-center justify-between gap-1.5">
                      <span className="truncate text-xs font-medium text-foreground">
                        {step.label}
                      </span>
                      <span
                        className={cn(
                          "shrink-0 text-[10px] font-medium",
                          step.enabled ? "text-success" : "text-muted-foreground"
                        )}
                      >
                        {step.enabled ? "已开启" : "已跳过"}
                      </span>
                    </div>
                    <span className="text-[11px] leading-snug text-muted-foreground">
                      {step.desc}
                    </span>
                  </div>
                </div>
              ))}
            </div>
          </div>
        </CardContent>
      </Card>

      {/* Bottom Bento: Live Setup Checklist vs Zero-Config Built-ins */}
      <div className="grid gap-5 lg:grid-cols-12">
        {/* Left: What YOU need to configure */}
        <Card className="rounded-2xl border-0 bg-card/90 shadow-xs ring-1 ring-border/80 lg:col-span-7">
          <CardContent className="flex flex-col gap-4 p-5">
            <BentoCardHeader
              icon={Settings}
              iconTone="bg-chart-5/15 text-chart-5"
              title="需要你自己配置的项目（实时检测）"
              description="所有密钥仅保存在本地 SQLite，点击右侧按钮直达对应设置页"
              action={
                <Badge variant="secondary" className="tabular-nums">
                  必填 {requiredDone}/{requiredItems.length} · 扩展 {optionalDone}/
                  {optionalItems.length}
                </Badge>
              }
            />

            {settingsQuery.isLoading ? (
              <div className="flex flex-col gap-2.5">
                {Array.from({ length: 5 }).map((_, i) => (
                  <Skeleton key={i} className="h-14 w-full rounded-xl" />
                ))}
              </div>
            ) : (
              <div className="flex flex-col gap-4">
                <div className="flex flex-col gap-2">
                  <span className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                    核心必填（完成这 4 项即可畅享全库整理与字幕体检）
                  </span>
                  {requiredItems.map((item) => (
                    <div
                      key={item.key}
                      className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border/70 bg-background/45 px-3.5 py-2.5"
                    >
                      <div className="flex min-w-0 flex-1 items-start gap-2.5">
                        {item.configured ? (
                          <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-success" />
                        ) : (
                          <Circle className="mt-0.5 size-4 shrink-0 text-destructive" />
                        )}
                        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="text-sm font-medium">{item.title}</span>
                            <Badge
                              className={cn(
                                "border-0 text-[10px]",
                                item.configured
                                  ? "bg-success/15 text-success"
                                  : "bg-destructive/15 text-destructive"
                              )}
                            >
                              {item.configured ? "已配置" : "待配置"}
                            </Badge>
                          </div>
                          <span className="truncate font-mono text-[11px] text-muted-foreground">
                            {item.detail}
                          </span>
                          <span className="text-xs text-muted-foreground">
                            {item.purpose}
                          </span>
                        </div>
                      </div>
                      <Button
                        size="sm"
                        variant={item.configured ? "ghost" : "default"}
                        className="shrink-0 rounded-xl"
                        render={<Link to={`/settings?tab=${item.settingsTab}`} />}
                      >
                        {item.configured ? "修改" : "去配置"}
                        <ArrowRight data-icon="inline-end" />
                      </Button>
                    </div>
                  ))}
                </div>

                <div className="flex flex-col gap-2">
                  <span className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                    按需扩展（按实际使用场景选择开启）
                  </span>
                  {optionalItems.map((item) => (
                    <div
                      key={item.key}
                      className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border/70 bg-background/45 px-3.5 py-2.5"
                    >
                      <div className="flex min-w-0 flex-1 items-start gap-2.5">
                        {item.configured ? (
                          <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-success" />
                        ) : (
                          <Circle className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                        )}
                        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="text-sm font-medium">{item.title}</span>
                            <Badge
                              variant="secondary"
                              className={cn(
                                "border-0 text-[10px]",
                                item.configured
                                  ? "bg-success/15 text-success"
                                  : "bg-muted text-muted-foreground"
                              )}
                            >
                              {item.configured ? "已启用" : "可选"}
                            </Badge>
                          </div>
                          <span className="truncate font-mono text-[11px] text-muted-foreground">
                            {item.detail}
                          </span>
                          <span className="text-xs text-muted-foreground">
                            {item.purpose}
                          </span>
                        </div>
                      </div>
                      <Button
                        size="sm"
                        variant="outline"
                        className="shrink-0 rounded-xl"
                        render={<Link to={`/settings?tab=${item.settingsTab}`} />}
                      >
                        配置
                        <ArrowRight data-icon="inline-end" />
                      </Button>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </CardContent>
        </Card>

        {/* Right: Out-of-the-box zero-config capabilities & quick shortcuts */}
        <div className="flex flex-col gap-5 lg:col-span-5">
          <Card className="rounded-2xl border-0 bg-card/90 shadow-xs ring-1 ring-border/80">
            <CardContent className="flex flex-col gap-4 p-5">
              <BentoCardHeader
                icon={Sparkles}
                iconTone="bg-success/15 text-success"
                title="开箱即用 · 无需配置"
                description="启动服务后自动生效的内置核心能力，不依赖任何付费 API"
              />
              <div className="flex flex-col gap-2.5">
                {BUILT_IN_FEATURES.map((feat) => {
                  const Icon = feat.icon
                  return (
                    <div
                      key={feat.title}
                      className="flex items-start gap-3 rounded-xl border border-border/70 bg-background/45 p-3"
                    >
                      <div
                        className={cn(
                          "mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-lg",
                          feat.tone
                        )}
                      >
                        <Icon className="size-4" />
                      </div>
                      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <span className="text-sm font-medium">{feat.title}</span>
                        <p className="text-xs leading-relaxed text-muted-foreground">
                          {feat.desc}
                        </p>
                      </div>
                    </div>
                  )
                })}
              </div>
            </CardContent>
          </Card>

          <Card className="rounded-2xl border-0 bg-card/90 shadow-xs ring-1 ring-border/80">
            <CardContent className="flex flex-col gap-3 p-5">
              <BentoCardHeader
                icon={Tv}
                iconTone="bg-chart-3/15 text-chart-3"
                title="快速入口"
                description="常用高频操作直达"
              />
              <div className="grid grid-cols-2 gap-2">
                <Button
                  size="sm"
                  variant="outline"
                  className="justify-start rounded-xl"
                  render={<Link to="/discover" />}
                >
                  <Compass data-icon="inline-start" />
                  发现与求片
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  className="justify-start rounded-xl"
                  render={<Link to="/library" />}
                >
                  <FolderKanban data-icon="inline-start" />
                  媒体库体检
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  className="justify-start rounded-xl"
                  render={<Link to="/downloads" />}
                >
                  <Download data-icon="inline-start" />
                  下载与搜种
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  className="justify-start rounded-xl"
                  render={<Link to="/settings?tab=indexers" />}
                >
                  <Rss data-icon="inline-start" />
                  管理索引源
                </Button>
              </div>
            </CardContent>
          </Card>
        </div>
      </div>
    </div>
  )
}
