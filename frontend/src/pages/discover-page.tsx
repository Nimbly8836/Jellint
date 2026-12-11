import { useEffect, useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  ArrowUpDown,
  Award,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Compass,
  Film,
  Heart,
  Plus,
  RotateCcw,
  Search,
  Shuffle,
  SlidersHorizontal,
  Sparkles,
  Star,
  Tv,
  X,
} from "lucide-react"
import { Link, useNavigate, useSearchParams } from "react-router-dom"

import { BentoCardHeader, PageHeader } from "@/components/page-chrome"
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
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { Skeleton } from "@/components/ui/skeleton"
import { Switch } from "@/components/ui/switch"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import {
  api,
  tmdbPosterUrl,
  type RecommendedItem,
  type TmdbSummary,
} from "@/lib/api"

type DiscoverTab = "recommended" | "all" | "movie" | "tv"

const SORT_OPTIONS: Array<{ value: string; label: string }> = [
  { value: "trending", label: "本周热门" },
  { value: "popularity.desc", label: "综合人气" },
  { value: "vote_average.desc", label: "评分最高" },
  { value: "release_date.desc", label: "最新上映" },
  { value: "release_date.asc", label: "最早经典" },
  { value: "vote_count.desc", label: "评价最多" },
]

const GENRE_OPTIONS: Array<{ value: string; label: string }> = [
  { value: "all", label: "全部类型" },
  { value: "animation", label: "动画 / 番剧" },
  { value: "scifi", label: "科幻 / 奇幻" },
  { value: "action", label: "动作 / 冒险" },
  { value: "drama", label: "剧情" },
  { value: "mystery", label: "悬疑" },
  { value: "comedy", label: "喜剧" },
  { value: "crime", label: "犯罪" },
  { value: "thriller", label: "惊悚" },
  { value: "romance", label: "爱情" },
  { value: "documentary", label: "纪录片" },
  { value: "family", label: "家庭" },
]

const LANGUAGE_OPTIONS: Array<{ value: string; label: string }> = [
  { value: "all", label: "全部语言" },
  { value: "ja", label: "日语 · 日本" },
  { value: "en", label: "英语 · 欧美" },
  { value: "zh", label: "中文 · 华语" },
  { value: "ko", label: "韩语 · 韩国" },
  { value: "cn", label: "粤语 · 香港" },
  { value: "fr", label: "法语 · 法国" },
]

const ERA_OPTIONS: Array<{
  value: string
  label: string
  from?: number
  to?: number
}> = [
  { value: "all", label: "全部年代" },
  { value: "2025-2026", label: "2025 - 2026", from: 2025, to: 2026 },
  { value: "2020-2024", label: "2020 - 2024", from: 2020, to: 2024 },
  { value: "2010-2019", label: "2010 - 2019", from: 2010, to: 2019 },
  { value: "2000-2009", label: "2000 - 2009", from: 2000, to: 2009 },
  { value: "1990-1999", label: "1990 - 1999", from: 1990, to: 1999 },
  { value: "before-1990", label: "1990 以前", from: 1900, to: 1989 },
]

const RATING_OPTIONS: Array<{ value: string; label: string }> = [
  { value: "0", label: "不限评分" },
  { value: "6", label: "6.0+ 分" },
  { value: "7", label: "7.0+ 分" },
  { value: "7.5", label: "7.5+ 分" },
  { value: "8", label: "8.0+ 分" },
]

function optionLabel(
  options: Array<{ value: string; label: string }>,
  value: string
) {
  return options.find((o) => o.value === value)?.label ?? value
}

function shelfMeta(id: string) {
  switch (id) {
    case "for_you":
      return {
        icon: Heart,
        tone: "bg-chart-2/15 text-chart-2",
      }
    case "top_anime":
      return {
        icon: Sparkles,
        tone: "bg-chart-6/15 text-chart-6",
      }
    case "top_movies":
      return {
        icon: Award,
        tone: "bg-chart-3/15 text-chart-3",
      }
    default:
      return {
        icon: Tv,
        tone: "bg-chart-4/15 text-chart-4",
      }
  }
}

function PosterCard({
  item,
  reason,
  onSelect,
}: {
  item: TmdbSummary
  reason?: string | null
  onSelect: (item: TmdbSummary) => void
}) {
  const poster = tmdbPosterUrl(item.poster_path)
  return (
    <Card
      className="group cursor-pointer overflow-hidden p-0 transition-all duration-200 hover:-translate-y-0.5 hover:ring-primary/45"
      onClick={() => onSelect(item)}
    >
      <div className="relative aspect-[2/3] w-full overflow-hidden bg-muted">
        {poster ? (
          <img
            src={poster}
            alt={item.title}
            loading="lazy"
            className="size-full object-cover transition-transform duration-300 group-hover:scale-[1.03]"
          />
        ) : (
          <div className="flex size-full items-center justify-center text-muted-foreground">
            <Film className="size-8" />
          </div>
        )}
        <div className="pointer-events-none absolute inset-x-0 bottom-0 h-20 bg-gradient-to-t from-background/85 via-background/30 to-transparent" />
        <div className="absolute top-2 left-2 flex flex-wrap gap-1">
          <Badge variant="secondary" className="bg-background/80 backdrop-blur-sm">
            {item.media_type === "movie" ? "电影" : "剧集"}
          </Badge>
          {item.is_anime && (
            <Badge variant="default">
              <Sparkles data-icon="inline-start" />
              日漫
            </Badge>
          )}
        </div>
        {item.in_library && (
          <div className="absolute top-2 right-2">
            <Badge
              variant="secondary"
              className="gap-1 bg-background/85 text-success backdrop-blur-sm"
            >
              <CheckCircle2 className="size-3" />
              已在库
            </Badge>
          </div>
        )}
        <div className="absolute right-2 bottom-2 flex items-center gap-1 rounded-full border border-border/60 bg-background/80 px-2 py-0.5 text-[11px] font-semibold tabular-nums backdrop-blur-sm">
          <Star className="size-3 text-warning" />
          <span>{item.vote_average.toFixed(1)}</span>
        </div>
      </div>
      <CardHeader className="gap-0.5 p-3">
        <CardTitle className="truncate text-sm font-medium">{item.title}</CardTitle>
        <CardDescription className="flex items-center justify-between gap-2 text-xs tabular-nums">
          <span>{item.release_date?.slice(0, 4) ?? "未知年份"}</span>
          {reason ? (
            <span className="truncate text-[11px] text-primary">{reason}</span>
          ) : (
            <span className="truncate text-[11px] opacity-75">#{item.tmdb_id}</span>
          )}
        </CardDescription>
      </CardHeader>
    </Card>
  )
}

export function DiscoverPage() {
  const [searchParams, setSearchParams] = useSearchParams()
  const initialQ = searchParams.get("q") ?? ""
  const initialTab = (searchParams.get("tab") as DiscoverTab | null) ?? "recommended"
  const [searchInput, setSearchInput] = useState(initialQ)
  const [submittedQuery, setSubmittedQuery] = useState(initialQ)
  const [activeTab, setActiveTab] = useState<DiscoverTab>(
    initialTab === "all" || initialTab === "movie" || initialTab === "tv"
      ? initialTab
      : "recommended"
  )
  const [page, setPage] = useState(1)
  const [recSeed, setRecSeed] = useState(0)

  // Seerr-style sort & filters
  const [sortBy, setSortBy] = useState("trending")
  const [genre, setGenre] = useState("all")
  const [language, setLanguage] = useState("all")
  const [era, setEra] = useState("all")
  const [minRating, setMinRating] = useState("0")
  const [hideInLibrary, setHideInLibrary] = useState(true)

  const [expandedShelves, setExpandedShelves] = useState<Record<string, boolean>>({})
  const [selected, setSelected] = useState<TmdbSummary | null>(null)
  const navigate = useNavigate()
  const queryClient = useQueryClient()

  useEffect(() => {
    const q = searchParams.get("q") ?? ""
    if (q) {
      setSearchInput(q)
      setSubmittedQuery(q)
      setPage(1)
    }
  }, [searchParams])

  const isSearching = submittedQuery.trim().length > 0
  const isRecommendedView = !isSearching && activeTab === "recommended"
  const eraObj = ERA_OPTIONS.find((e) => e.value === era)
  const isAnimeShortcut = genre === "animation" && language === "ja"

  const activeFilterCount =
    (sortBy !== "trending" ? 1 : 0) +
    (genre !== "all" ? 1 : 0) +
    (language !== "all" ? 1 : 0) +
    (era !== "all" ? 1 : 0) +
    (minRating !== "0" ? 1 : 0)

  const discoverQuery = useQuery({
    queryKey: [
      "discover",
      submittedQuery,
      activeTab,
      sortBy,
      genre,
      language,
      era,
      minRating,
      page,
    ],
    queryFn: () =>
      isSearching
        ? api.discoverSearch(submittedQuery.trim(), page)
        : api.discoverBrowse({
            media_type: activeTab,
            sort_by: sortBy,
            genre,
            language,
            year_from: eraObj?.from,
            year_to: eraObj?.to,
            min_rating: Number(minRating) || undefined,
            page,
          }),
    enabled: !isRecommendedView,
    retry: false,
  })

  const recommendationsQuery = useQuery({
    queryKey: ["discover-recommendations", recSeed],
    queryFn: () => api.discoverRecommendations(recSeed),
    enabled: isRecommendedView,
    staleTime: 180_000,
    retry: false,
  })

  const relatedQuery = useQuery({
    queryKey: ["discover-related", selected?.media_type, selected?.tmdb_id],
    queryFn: () =>
      api.discoverItemRecommendations(selected!.media_type, selected!.tmdb_id),
    enabled: selected !== null,
    staleTime: 300_000,
    retry: false,
  })

  const requestMutation = useMutation({
    mutationFn: (item: TmdbSummary) =>
      api.createRequest({
        tmdb_id: item.tmdb_id,
        media_type: item.media_type,
        title: item.title,
        original_title: item.original_title,
        year: item.release_date ? Number(item.release_date.slice(0, 4)) || null : null,
        overview: item.overview,
        poster_path: item.poster_path,
        backdrop_path: item.backdrop_path,
        is_anime: item.is_anime,
      }),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["requests"] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
      setSelected(null)
    },
  })

  function handleSearchSubmit(e: React.FormEvent) {
    e.preventDefault()
    setPage(1)
    setSubmittedQuery(searchInput)
  }

  function handleClearSearch() {
    setSearchInput("")
    setSubmittedQuery("")
    setPage(1)
    if (searchParams.has("q")) {
      setSearchParams({})
    }
  }

  function handleTabChange(next: string) {
    setActiveTab(next as DiscoverTab)
    setPage(1)
  }

  function resetFilters() {
    setSortBy("trending")
    setGenre("all")
    setLanguage("all")
    setEra("all")
    setMinRating("0")
    setPage(1)
  }

  function toggleAnimeShortcut() {
    if (isAnimeShortcut) {
      setGenre("all")
      setLanguage("all")
    } else {
      setGenre("animation")
      setLanguage("ja")
    }
    setPage(1)
  }

  // Client-side post-filtering for search results + hideInLibrary on browse
  const displayedBrowseItems = useMemo(() => {
    const raw = discoverQuery.data ?? []
    let list = hideInLibrary ? raw.filter((item) => !item.in_library) : [...raw]
    if (isSearching) {
      const minR = Number(minRating) || 0
      if (minR > 0) {
        list = list.filter((it) => it.vote_average >= minR)
      }
      if (sortBy === "vote_average.desc") {
        list.sort((a, b) => b.vote_average - a.vote_average)
      } else if (sortBy === "release_date.desc") {
        list.sort((a, b) => (b.release_date ?? "").localeCompare(a.release_date ?? ""))
      } else if (sortBy === "release_date.asc") {
        list.sort((a, b) => (a.release_date ?? "9999").localeCompare(b.release_date ?? "9999"))
      }
    }
    return list
  }, [discoverQuery.data, hideInLibrary, isSearching, minRating, sortBy])

  const activeError = isRecommendedView
    ? recommendationsQuery.isError
      ? recommendationsQuery.error
      : null
    : discoverQuery.isError
      ? discoverQuery.error
      : null

  return (
    <div className="flex flex-col gap-5">
      <PageHeader
        icon={Compass}
        iconTone="bg-chart-1/15 text-chart-1 ring-chart-1/30"
        eyebrow="TMDB 发现"
        title="发现影视与番剧"
        description="基于本地片库的个性推荐、TMDB 热门趋势与 Seerr 风格多维度排序筛选，一键发起请求或手动搜种。"
        inlineSlot={
          !isSearching ? (
            <Tabs value={activeTab} onValueChange={handleTabChange}>
              <TabsList>
                <TabsTrigger value="recommended">个性推荐</TabsTrigger>
                <TabsTrigger value="all">全部热门</TabsTrigger>
                <TabsTrigger value="movie">电影</TabsTrigger>
                <TabsTrigger value="tv">剧集 / 日漫</TabsTrigger>
              </TabsList>
            </Tabs>
          ) : (
            <Badge
              variant="secondary"
              className="gap-1.5 rounded-lg px-2.5 py-1 text-xs"
            >
              <span>搜索：{submittedQuery.trim()}</span>
              <button
                type="button"
                onClick={handleClearSearch}
                aria-label="清除搜索"
                className="rounded-full p-0.5 hover:bg-muted"
              >
                <X className="size-3" />
              </button>
            </Badge>
          )
        }
        actions={
          <form onSubmit={handleSearchSubmit} className="flex w-full gap-2 sm:w-80">
            <Input
              placeholder="搜索电影、剧集或日漫..."
              value={searchInput}
              onChange={(e) => setSearchInput(e.target.value)}
              className="rounded-xl bg-card/80 backdrop-blur-sm"
            />
            <Button type="submit" size="sm" className="rounded-xl px-3.5">
              <Search data-icon="inline-start" />
              搜索
            </Button>
          </form>
        }
      />

      {activeError && (
        <Alert variant="destructive" className="rounded-2xl">
          <AlertTitle>无法加载 TMDB 数据</AlertTitle>
          <AlertDescription className="flex items-center justify-between gap-4">
            <span>
              {activeError.message} — 请先在设置页填写 TMDB API Key。
            </span>
            <Button variant="outline" size="sm" render={<Link to="/settings" />}>
              前往设置
            </Button>
          </AlertDescription>
        </Alert>
      )}

      {/* Personalized Recommendations View */}
      {isRecommendedView ? (
        <div className="flex flex-col gap-5">
          {/* Compact Recommendation Controls Strip */}
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-border/80 bg-card/85 px-4 py-3 shadow-xs backdrop-blur-sm">
            <div className="flex min-w-0 flex-wrap items-center gap-2 text-xs">
              <span className="flex items-center gap-1.5 font-medium text-foreground">
                <Sparkles className="size-3.5 text-primary" />
                推荐灵感来源：
              </span>
              {recommendationsQuery.data?.seed_titles.length ? (
                recommendationsQuery.data.seed_titles.map((title) => (
                  <Badge key={title} variant="secondary" className="rounded-lg">
                    {title}
                  </Badge>
                ))
              ) : (
                <span className="text-muted-foreground">
                  {recommendationsQuery.isLoading
                    ? "正在分析本地媒体库品味..."
                    : "同步 Jellyfin 媒体库后将自动结合你的藏品生成个性推荐"}
                </span>
              )}
            </div>

            <div className="flex flex-wrap items-center gap-3">
              <label className="flex cursor-pointer items-center gap-2 text-xs text-muted-foreground">
                <span>隐藏已在库</span>
                <Switch
                  checked={hideInLibrary}
                  onCheckedChange={setHideInLibrary}
                />
              </label>
              <Button
                size="sm"
                variant="outline"
                className="rounded-xl bg-background/60"
                disabled={recommendationsQuery.isFetching}
                onClick={() => setRecSeed((s) => s + 1)}
              >
                <Shuffle data-icon="inline-start" />
                {recommendationsQuery.isFetching ? "换片中..." : "换一批"}
              </Button>
            </div>
          </div>

          {recommendationsQuery.isLoading ? (
            <div className="flex flex-col gap-5">
              {[0, 1].map((shelfIdx) => (
                <Card key={shelfIdx}>
                  <CardHeader>
                    <Skeleton className="h-5 w-48 rounded-md" />
                  </CardHeader>
                  <CardContent>
                    <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
                      {Array.from({ length: 5 }).map((_, idx) => (
                        <div key={idx} className="flex flex-col gap-2">
                          <Skeleton className="aspect-[2/3] w-full rounded-2xl" />
                          <Skeleton className="h-4 w-3/4 rounded-md" />
                        </div>
                      ))}
                    </div>
                  </CardContent>
                </Card>
              ))}
            </div>
          ) : recommendationsQuery.data &&
            recommendationsQuery.data.shelves.length > 0 ? (
            <div className="flex flex-col gap-5">
              {recommendationsQuery.data.shelves.map((shelf) => {
                const visibleAll: RecommendedItem[] = hideInLibrary
                  ? shelf.items.filter((it) => !it.in_library)
                  : shelf.items
                const expanded = Boolean(expandedShelves[shelf.id])
                const displayed = expanded ? visibleAll : visibleAll.slice(0, 10)
                const meta = shelfMeta(shelf.id)

                return (
                  <Card key={shelf.id}>
                    <BentoCardHeader
                      icon={meta.icon}
                      iconTone={meta.tone}
                      title={`${shelf.title} (${visibleAll.length})`}
                      description={shelf.subtitle}
                      action={
                        visibleAll.length > 10 ? (
                          <Button
                            size="sm"
                            variant="ghost"
                            className="rounded-xl text-xs"
                            onClick={() =>
                              setExpandedShelves((prev) => ({
                                ...prev,
                                [shelf.id]: !expanded,
                              }))
                            }
                          >
                            {expanded
                              ? "收起"
                              : `展开全部 (${visibleAll.length})`}
                          </Button>
                        ) : null
                      }
                    />
                    <CardContent>
                      {displayed.length > 0 ? (
                        <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
                          {displayed.map((item) => (
                            <PosterCard
                              key={`${shelf.id}-${item.media_type}-${item.tmdb_id}`}
                              item={item}
                              reason={item.reason}
                              onSelect={setSelected}
                            />
                          ))}
                        </div>
                      ) : (
                        <div className="rounded-xl border border-border/70 bg-background/45 py-6 text-center text-xs text-muted-foreground">
                          本榜单推荐作品均已在你的媒体库中，可关闭「隐藏已在库」或点击「换一批」。
                        </div>
                      )}
                    </CardContent>
                  </Card>
                )
              })}
            </div>
          ) : (
            !activeError && (
              <Card>
                <CardContent className="py-8">
                  <Empty>
                    <EmptyHeader>
                      <EmptyTitle>暂无推荐内容</EmptyTitle>
                      <EmptyDescription>
                        请确认 TMDB API Key 可正常访问，或点击「换一批」重试。
                      </EmptyDescription>
                    </EmptyHeader>
                  </Empty>
                </CardContent>
              </Card>
            )
          )}
        </div>
      ) : (
        /* Seerr-style Browse & Search View with Sort + Multi-Facet Filters */
        <div className="flex flex-col gap-5">
          <div className="flex flex-col gap-3 rounded-2xl border border-border/80 bg-card/85 px-4 py-3 shadow-xs backdrop-blur-sm">
            <div className="flex flex-wrap items-center gap-2">
              <span className="mr-1 flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
                <SlidersHorizontal className="size-3.5 text-primary" />
                排序与筛选
              </span>

              {/* Sort By */}
              <Select
                value={sortBy}
                onValueChange={(v) => {
                  setSortBy(v ?? "trending")
                  setPage(1)
                }}
              >
                <SelectTrigger className="h-8 w-32 rounded-xl bg-background/60 text-xs">
                  <ArrowUpDown className="size-3.5 text-muted-foreground" />
                  <SelectValue>{optionLabel(SORT_OPTIONS, sortBy)}</SelectValue>
                </SelectTrigger>
                <SelectContent>
                  <SelectGroup>
                    {SORT_OPTIONS.map((opt) => (
                      <SelectItem key={opt.value} value={opt.value}>
                        {opt.label}
                      </SelectItem>
                    ))}
                  </SelectGroup>
                </SelectContent>
              </Select>

              {/* Genre (for browse mode) */}
              {!isSearching && (
                <Select
                  value={genre}
                  onValueChange={(v) => {
                    setGenre(v ?? "all")
                    setPage(1)
                  }}
                >
                  <SelectTrigger className="h-8 w-32 rounded-xl bg-background/60 text-xs">
                    <SelectValue>{optionLabel(GENRE_OPTIONS, genre)}</SelectValue>
                  </SelectTrigger>
                  <SelectContent>
                    <SelectGroup>
                      {GENRE_OPTIONS.map((opt) => (
                        <SelectItem key={opt.value} value={opt.value}>
                          {opt.label}
                        </SelectItem>
                      ))}
                    </SelectGroup>
                  </SelectContent>
                </Select>
              )}

              {/* Language (for browse mode) */}
              {!isSearching && (
                <Select
                  value={language}
                  onValueChange={(v) => {
                    setLanguage(v ?? "all")
                    setPage(1)
                  }}
                >
                  <SelectTrigger className="h-8 w-32 rounded-xl bg-background/60 text-xs">
                    <SelectValue>
                      {optionLabel(LANGUAGE_OPTIONS, language)}
                    </SelectValue>
                  </SelectTrigger>
                  <SelectContent>
                    <SelectGroup>
                      {LANGUAGE_OPTIONS.map((opt) => (
                        <SelectItem key={opt.value} value={opt.value}>
                          {opt.label}
                        </SelectItem>
                      ))}
                    </SelectGroup>
                  </SelectContent>
                </Select>
              )}

              {/* Era / Year Range (for browse mode) */}
              {!isSearching && (
                <Select
                  value={era}
                  onValueChange={(v) => {
                    setEra(v ?? "all")
                    setPage(1)
                  }}
                >
                  <SelectTrigger className="h-8 w-32 rounded-xl bg-background/60 text-xs">
                    <SelectValue>{optionLabel(ERA_OPTIONS, era)}</SelectValue>
                  </SelectTrigger>
                  <SelectContent>
                    <SelectGroup>
                      {ERA_OPTIONS.map((opt) => (
                        <SelectItem key={opt.value} value={opt.value}>
                          {opt.label}
                        </SelectItem>
                      ))}
                    </SelectGroup>
                  </SelectContent>
                </Select>
              )}

              {/* Min Rating */}
              <Select
                value={minRating}
                onValueChange={(v) => {
                  setMinRating(v ?? "0")
                  setPage(1)
                }}
              >
                <SelectTrigger className="h-8 w-28 rounded-xl bg-background/60 text-xs">
                  <SelectValue>
                    {optionLabel(RATING_OPTIONS, minRating)}
                  </SelectValue>
                </SelectTrigger>
                <SelectContent>
                  <SelectGroup>
                    {RATING_OPTIONS.map((opt) => (
                      <SelectItem key={opt.value} value={opt.value}>
                        {opt.label}
                      </SelectItem>
                    ))}
                  </SelectGroup>
                </SelectContent>
              </Select>

              {/* Quick Anime Shortcut */}
              {!isSearching && (
                <Button
                  size="sm"
                  variant={isAnimeShortcut ? "default" : "outline"}
                  className="h-8 rounded-xl text-xs"
                  onClick={toggleAnimeShortcut}
                >
                  <Sparkles data-icon="inline-start" />
                  仅日漫
                </Button>
              )}

              <div className="ml-auto flex flex-wrap items-center gap-3">
                <label className="flex cursor-pointer items-center gap-2 text-xs text-muted-foreground">
                  <span>隐藏已在库</span>
                  <Switch
                    checked={hideInLibrary}
                    onCheckedChange={setHideInLibrary}
                  />
                </label>

                {activeFilterCount > 0 && (
                  <Button
                    size="sm"
                    variant="ghost"
                    className="h-8 rounded-xl text-xs"
                    onClick={resetFilters}
                  >
                    <RotateCcw data-icon="inline-start" />
                    重置 ({activeFilterCount})
                  </Button>
                )}
              </div>
            </div>
          </div>

          {discoverQuery.isLoading ? (
            <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
              {Array.from({ length: 10 }).map((_, idx) => (
                <div key={idx} className="flex flex-col gap-2">
                  <Skeleton className="aspect-[2/3] w-full rounded-2xl" />
                  <Skeleton className="h-4 w-3/4 rounded-md" />
                </div>
              ))}
            </div>
          ) : displayedBrowseItems.length > 0 ? (
            <div className="flex flex-col gap-5">
              <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
                {displayedBrowseItems.map((item) => (
                  <PosterCard
                    key={`${item.media_type}-${item.tmdb_id}`}
                    item={item}
                    onSelect={setSelected}
                  />
                ))}
              </div>

              <div className="flex items-center justify-center gap-3 pt-1">
                <Button
                  variant="outline"
                  size="sm"
                  className="rounded-xl"
                  disabled={page <= 1 || discoverQuery.isFetching}
                  onClick={() => setPage((p) => Math.max(1, p - 1))}
                >
                  <ChevronLeft data-icon="inline-start" />
                  上一页
                </Button>
                <span className="rounded-xl border border-border/70 bg-card/80 px-3 py-1 text-xs font-medium text-muted-foreground tabular-nums">
                  第 {page} 页
                </span>
                <Button
                  variant="outline"
                  size="sm"
                  className="rounded-xl"
                  disabled={discoverQuery.isFetching}
                  onClick={() => setPage((p) => p + 1)}
                >
                  下一页
                  <ChevronRight data-icon="inline-end" />
                </Button>
              </div>
            </div>
          ) : (
            !activeError && (
              <Card>
                <CardContent className="py-8">
                  <Empty>
                    <EmptyHeader>
                      <EmptyTitle>当前筛选条件下暂无结果</EmptyTitle>
                      <EmptyDescription>
                        {hideInLibrary && (discoverQuery.data?.length ?? 0) > 0
                          ? "当前页结果均已在你的媒体库中，可关闭「隐藏已在库」或翻到下一页。"
                          : "尝试放宽评分/年代/语言条件，或点击「重置」恢复默认浏览。"}
                      </EmptyDescription>
                    </EmptyHeader>
                  </Empty>
                </CardContent>
              </Card>
            )
          )}
        </div>
      )}

      {/* Detail + Related Recommendations Dialog */}
      <Dialog open={selected !== null} onOpenChange={(open) => !open && setSelected(null)}>
        <DialogContent className="max-h-[88dvh] overflow-y-auto sm:max-w-xl">
          {selected && (
            <>
              <DialogHeader>
                <DialogTitle>{selected.title}</DialogTitle>
                <DialogDescription>
                  {selected.original_title && selected.original_title !== selected.title
                    ? `${selected.original_title} · `
                    : ""}
                  {selected.release_date?.slice(0, 4) ?? "未知年份"} · TMDB #{selected.tmdb_id} · ★{" "}
                  {selected.vote_average.toFixed(1)}
                </DialogDescription>
              </DialogHeader>

              <div className="flex flex-col gap-4">
                <div className="flex flex-wrap gap-1.5">
                  <Badge variant="secondary">
                    {selected.media_type === "movie" ? "电影" : "剧集"}
                  </Badge>
                  {selected.is_anime && <Badge>日漫（自动使用番剧规则与目录）</Badge>}
                  {selected.in_library && (
                    <Badge variant="outline" className="text-success">
                      本地库已收录
                    </Badge>
                  )}
                </div>

                <p className="text-sm leading-relaxed text-muted-foreground">
                  {selected.overview || "暂无简介。"}
                </p>

                {/* Related Recommendations Mini Strip */}
                {relatedQuery.data && relatedQuery.data.length > 0 && (
                  <div className="flex flex-col gap-2 rounded-xl border border-border/70 bg-background/45 p-3">
                    <span className="text-xs font-medium text-muted-foreground">
                      看了这部的人也喜欢
                    </span>
                    <div className="grid grid-cols-5 gap-2">
                      {relatedQuery.data.slice(0, 5).map((rel) => {
                        const relPoster = tmdbPosterUrl(rel.poster_path)
                        return (
                          <button
                            key={`${rel.media_type}-${rel.tmdb_id}`}
                            type="button"
                            onClick={() => setSelected(rel)}
                            className="group flex flex-col gap-1 text-left"
                            title={rel.title}
                          >
                            <div className="relative aspect-[2/3] w-full overflow-hidden rounded-lg bg-muted ring-1 ring-border/70 transition-all group-hover:ring-primary/60">
                              {relPoster ? (
                                <img
                                  src={relPoster}
                                  alt={rel.title}
                                  loading="lazy"
                                  className="size-full object-cover"
                                />
                              ) : (
                                <div className="flex size-full items-center justify-center text-muted-foreground">
                                  <Film className="size-4" />
                                </div>
                              )}
                            </div>
                            <span className="truncate text-[11px] text-muted-foreground group-hover:text-foreground">
                              {rel.title}
                            </span>
                          </button>
                        )
                      })}
                    </div>
                  </div>
                )}
              </div>

              <DialogFooter>
                <Button
                  variant="outline"
                  className="rounded-xl"
                  onClick={() => {
                    const q = encodeURIComponent(selected.title)
                    setSelected(null)
                    navigate(`/downloads?q=${q}`)
                  }}
                >
                  <Search data-icon="inline-start" />
                  手动搜种
                </Button>
                <Button
                  className="rounded-xl"
                  disabled={requestMutation.isPending}
                  onClick={() => requestMutation.mutate(selected)}
                >
                  <Plus data-icon="inline-start" />
                  {requestMutation.isPending ? "提交中..." : "发起请求 / 追更"}
                </Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>
    </div>
  )
}
