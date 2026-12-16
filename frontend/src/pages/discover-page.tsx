import { useEffect, useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  ArrowLeft,
  ArrowUpDown,
  Award,
  Building2,
  Calendar,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Clapperboard,
  Clock,
  Compass,
  Film,
  FolderOpen,
  Globe,
  Heart,
  MapPin,
  Play,
  Plus,
  RotateCcw,
  Search,
  Shuffle,
  SlidersHorizontal,
  Sparkles,
  Star,
  Subtitles,
  Tv,
  User,
  Users,
  X,
} from "lucide-react"
import { Link, useNavigate, useSearchParams } from "react-router-dom"

import { BentoCardHeader, PageHeader } from "@/components/page-chrome"
import {
  MediaPosterImage,
  SeerrMediaDetailDialog,
} from "@/components/seerr-media-detail"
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
import { SeriesCompletionSection } from "@/components/series-completion"
import {
  api,
  jellyfinPlayUrl,
  tmdbBackdropUrl,
  tmdbPosterUrl,
  tmdbProfileUrl,
  type MediaItem,
  type RecommendedItem,
  type TmdbPersonCredit,
  type TmdbSummary,
} from "@/lib/api"

type DiscoverTab = "recommended" | "all" | "movie" | "tv" | "library"
type PersonRoleFilter = "all" | "director" | "writer" | "crew" | "cast"

function parsePersonRoleParam(raw: string | null): PersonRoleFilter {
  if (
    raw === "director" ||
    raw === "writer" ||
    raw === "crew" ||
    raw === "cast"
  ) {
    return raw
  }
  return "all"
}

function isDirectorWork(w: { role_kind: string; credit_role: string }): boolean {
  return w.role_kind === "crew" && w.credit_role.includes("导演")
}

function isWriterWork(w: { role_kind: string; credit_role: string }): boolean {
  return (
    w.role_kind === "crew" &&
    (w.credit_role.includes("编剧") ||
      w.credit_role.includes("原作") ||
      w.credit_role.toLowerCase().includes("series composition"))
  )
}

function matchesPersonRole(
  w: { role_kind: string; credit_role: string },
  filter: PersonRoleFilter
): boolean {
  if (filter === "all") return true
  if (filter === "director") return isDirectorWork(w)
  if (filter === "writer") return isWriterWork(w)
  return w.role_kind === filter
}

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

function mapTmdbGenreIdToOption(id: number): string {
  switch (id) {
    case 16:
      return "animation"
    case 878:
    case 10765:
    case 14:
      return "scifi"
    case 28:
    case 12:
    case 10759:
      return "action"
    case 18:
      return "drama"
    case 9648:
      return "mystery"
    case 35:
      return "comedy"
    case 80:
      return "crime"
    case 53:
      return "thriller"
    case 10749:
      return "romance"
    case 99:
      return "documentary"
    case 10751:
      return "family"
    default:
      return String(id)
  }
}

function departmentLabel(dept: string | null | undefined) {
  switch (dept) {
    case "Directing":
      return "导演"
    case "Acting":
      return "演员 / 声优"
    case "Writing":
      return "编剧 / 原作"
    case "Production":
      return "制片"
    default:
      return dept || "影人"
  }
}

function statusLabel(status: string | null | undefined) {
  switch (status) {
    case "Released":
      return "已上映"
    case "Returning Series":
      return "连载中"
    case "Ended":
      return "已完结"
    case "In Production":
      return "制作中"
    case "Planned":
      return "企划中"
    default:
      return status || null
  }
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
  localMedia,
  requestStatus,
  onSelect,
}: {
  item: TmdbSummary
  reason?: string | null
  localMedia?: MediaItem | null
  requestStatus?: string | null
  onSelect: (item: TmdbSummary) => void
}) {
  const poster = tmdbPosterUrl(item.poster_path)
  const isAvailable = Boolean(item.in_library || localMedia)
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
        {isAvailable ? (
          <div className="absolute top-2 right-2 flex flex-col items-end gap-1">
            <Badge
              variant="secondary"
              className="gap-1 bg-background/85 text-success backdrop-blur-sm"
            >
              <CheckCircle2 className="size-3" />
              已在库
            </Badge>
            {localMedia?.subtitle_status === "missing" && (
              <Badge variant="destructive" className="text-[10px]">
                缺中字
              </Badge>
            )}
          </div>
        ) : requestStatus ? (
          <div className="absolute top-2 right-2">
            <Badge
              variant="secondary"
              className="gap-1 bg-background/85 text-info backdrop-blur-sm"
            >
              <Clock className="size-3" />
              {requestStatus === "downloading" ? "下载中" : "请求中"}
            </Badge>
          </div>
        ) : null}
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
    initialTab === "all" ||
      initialTab === "movie" ||
      initialTab === "tv" ||
      initialTab === "library"
      ? initialTab
      : "recommended"
  )
  const [page, setPage] = useState(1)
  const [recSeed, setRecSeed] = useState(0)

  // Seerr-style sort & filters
  const [sortBy, setSortBy] = useState("trending")
  const [genre, setGenre] = useState("all")
  const [customGenreLabel, setCustomGenreLabel] = useState<string | null>(null)
  const [selectedCompany, setSelectedCompany] = useState<{
    id: number
    name: string
  } | null>(null)
  const [language, setLanguage] = useState("all")
  const [era, setEra] = useState("all")
  const [minRating, setMinRating] = useState("0")
  const [hideInLibrary, setHideInLibrary] = useState(true)

  // Linked Person Filmography Mode
  const [selectedPerson, setSelectedPerson] = useState<{
    id: number
    name: string
  } | null>(null)
  const [personRoleFilter, setPersonRoleFilter] =
    useState<PersonRoleFilter>("all")
  const [personSort, setPersonSort] = useState<
    "popularity" | "rating" | "newest"
  >("popularity")
  const [bioExpanded, setBioExpanded] = useState(false)

  const [expandedShelves, setExpandedShelves] = useState<Record<string, boolean>>({})
  const [selected, setSelected] = useState<TmdbSummary | null>(null)
  const [selectedLocalDetail, setSelectedLocalDetail] = useState<MediaItem | null>(null)
  const [libTypeFilter, setLibTypeFilter] = useState<"all" | "movie" | "tv" | "anime">("all")
  const [libSubFilter, setLibSubFilter] = useState<"all" | "covered" | "missing">("all")
  const [libSort, setLibSort] = useState<"recent" | "year_desc" | "title">("recent")
  const [libSearch, setLibSearch] = useState("")
  const [libPage, setLibPage] = useState(1)
  const navigate = useNavigate()
  const queryClient = useQueryClient()

  useEffect(() => {
    const q = searchParams.get("q") ?? ""
    const personId = searchParams.get("person")
    const roleParam = searchParams.get("role")
    const companyId = searchParams.get("company")
    const companyName = searchParams.get("company_name")
    const tabParam = searchParams.get("tab") as DiscoverTab | null
    if (personId && Number(personId) > 0) {
      setSelectedPerson({ id: Number(personId), name: `影人 #${personId}` })
      setPersonRoleFilter(parsePersonRoleParam(roleParam))
      setPersonSort("popularity")
      setBioExpanded(false)
      return
    }
    if (companyId && Number(companyId) > 0) {
      setSelectedCompany({ id: Number(companyId), name: companyName || `厂牌 #${companyId}` })
      setSelectedPerson(null)
      setActiveTab("all")
      setPage(1)
      return
    }
    if (tabParam && ["recommended", "all", "movie", "tv", "library"].includes(tabParam)) {
      setActiveTab(tabParam)
    }
    if (q) {
      setSearchInput(q)
      setSubmittedQuery(q)
      setSelectedPerson(null)
      setPage(1)
    }
  }, [searchParams])

  const isSearching = submittedQuery.trim().length > 0 && selectedPerson === null
  const isPersonView = selectedPerson !== null
  const isLibraryView = !isSearching && !isPersonView && activeTab === "library"
  const isRecommendedView =
    !isSearching && !isPersonView && activeTab === "recommended" && !selectedCompany
  const eraObj = ERA_OPTIONS.find((e) => e.value === era)
  const isAnimeShortcut = genre === "animation" && language === "ja"

  const mediaQuery = useQuery({
    queryKey: ["media"],
    queryFn: api.listMedia,
    staleTime: 60_000,
  })
  const requestsQuery = useQuery({
    queryKey: ["requests"],
    queryFn: api.listRequests,
    staleTime: 30_000,
  })
  const settingsQuery = useQuery({
    queryKey: ["settings"],
    queryFn: api.getSettings,
    staleTime: 60_000,
  })

  const localMediaList = useMemo(
    () => (mediaQuery.data ?? []).filter((m) => Boolean(m.library_path)),
    [mediaQuery.data]
  )
  const localMediaByKey = useMemo(() => {
    const map = new Map<string, MediaItem>()
    for (const m of mediaQuery.data ?? []) {
      if (m.tmdb_id > 0 && m.library_path) {
        map.set(`${m.media_type}:${m.tmdb_id}`, m)
      }
    }
    return map
  }, [mediaQuery.data])

  const requestStatusByKey = useMemo(() => {
    const mediaById = new Map((mediaQuery.data ?? []).map((m) => [m.id, m]))
    const map = new Map<string, string>()
    for (const r of requestsQuery.data ?? []) {
      if (r.status === "searching" || r.status === "downloading" || r.status === "approved") {
        const m = mediaById.get(r.media_id)
        if (m && m.tmdb_id > 0) {
          map.set(`${m.media_type}:${m.tmdb_id}`, r.status)
        }
      }
    }
    return map
  }, [mediaQuery.data, requestsQuery.data])

  const filteredLocalMedia = useMemo(() => {
    const kw = libSearch.trim().toLowerCase()
    const list = localMediaList.filter((m) => {
      if (libTypeFilter === "movie" && m.media_type !== "movie") return false
      if (libTypeFilter === "tv" && m.media_type !== "tv") return false
      if (libTypeFilter === "anime" && !m.is_anime) return false
      if (libSubFilter === "missing" && m.subtitle_status !== "missing") return false
      if (libSubFilter === "covered" && m.subtitle_status === "missing") return false
      if (kw) {
        const hay = `${m.title} ${m.original_title ?? ""} ${m.year ?? ""}`.toLowerCase()
        if (!hay.includes(kw)) return false
      }
      return true
    })
    return [...list].sort((a, b) => {
      if (libSort === "year_desc") return (b.year ?? 0) - (a.year ?? 0) || b.id - a.id
      if (libSort === "title") return a.title.localeCompare(b.title, "zh-CN")
      return b.id - a.id
    })
  }, [localMediaList, libTypeFilter, libSubFilter, libSort, libSearch])

  const libPageSize = 25
  const libTotalPages = Math.max(1, Math.ceil(filteredLocalMedia.length / libPageSize))
  const safeLibPage = Math.min(libPage, libTotalPages)
  const pagedLocalMedia = useMemo(() => {
    const start = (safeLibPage - 1) * libPageSize
    return filteredLocalMedia.slice(start, start + libPageSize)
  }, [filteredLocalMedia, safeLibPage])

  const activeFilterCount =
    (sortBy !== "trending" ? 1 : 0) +
    (genre !== "all" ? 1 : 0) +
    (selectedCompany ? 1 : 0) +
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
      selectedCompany?.id ?? null,
      language,
      era,
      minRating,
      page,
    ],
    queryFn: () =>
      isSearching
        ? api.discoverSearch(submittedQuery.trim(), page)
        : api.discoverBrowse({
            media_type: activeTab === "recommended" ? "all" : activeTab,
            sort_by: sortBy,
            genre,
            company: selectedCompany ? String(selectedCompany.id) : undefined,
            language,
            year_from: eraObj?.from,
            year_to: eraObj?.to,
            min_rating: Number(minRating) || undefined,
            page,
          }),
    enabled: !isRecommendedView && !isPersonView && !isLibraryView,
    retry: false,
  })

  const peopleSearchQuery = useQuery({
    queryKey: ["discover-people-search", submittedQuery.trim()],
    queryFn: () => api.discoverPeopleSearch(submittedQuery.trim()),
    enabled: isSearching,
    staleTime: 180_000,
    retry: false,
  })

  const personQuery = useQuery({
    queryKey: ["discover-person", selectedPerson?.id],
    queryFn: () => api.discoverPerson(selectedPerson!.id),
    enabled: isPersonView,
    staleTime: 300_000,
    retry: false,
  })

  const recommendationsQuery = useQuery({
    queryKey: ["discover-recommendations", recSeed],
    queryFn: () => api.discoverRecommendations(recSeed),
    enabled: isRecommendedView,
    staleTime: 180_000,
    retry: false,
  })

  const detailQuery = useQuery({
    queryKey: ["discover-detail", selected?.media_type, selected?.tmdb_id],
    queryFn: () =>
      api.discoverDetail(selected!.media_type, selected!.tmdb_id),
    enabled: selected !== null,
    staleTime: 300_000,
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
    setSelectedPerson(null)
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
    setSelectedPerson(null)
    setActiveTab(next as DiscoverTab)
    setPage(1)
  }

  function resetFilters() {
    setSortBy("trending")
    setGenre("all")
    setCustomGenreLabel(null)
    setSelectedCompany(null)
    setLanguage("all")
    setEra("all")
    setMinRating("0")
    setPage(1)
  }

  function toggleAnimeShortcut() {
    setCustomGenreLabel(null)
    if (isAnimeShortcut) {
      setGenre("all")
      setLanguage("all")
    } else {
      setGenre("animation")
      setLanguage("ja")
    }
    setPage(1)
  }

  function openPersonFilmography(
    person: { id: number; name: string },
    initialRole: PersonRoleFilter = "all"
  ) {
    setSelected(null)
    setSelectedPerson(person)
    setPersonRoleFilter(initialRole)
    setPersonSort("popularity")
    setBioExpanded(false)
  }

  function jumpToGenre(g: { id: number; name: string }, mediaType: string) {
    const mapped = mapTmdbGenreIdToOption(g.id)
    setSelected(null)
    setSelectedPerson(null)
    setSubmittedQuery("")
    setSearchInput("")
    setActiveTab(mediaType === "tv" ? "tv" : "movie")
    setGenre(mapped)
    setCustomGenreLabel(
      GENRE_OPTIONS.some((o) => o.value === mapped) ? null : g.name
    )
    setSortBy("popularity.desc")
    setPage(1)
  }

  function jumpToStudio(studio: { id: number; name: string }, mediaType: string) {
    setSelected(null)
    setSelectedPerson(null)
    setSubmittedQuery("")
    setSearchInput("")
    setActiveTab(mediaType === "tv" ? "tv" : "movie")
    setSelectedCompany(studio)
    setSortBy("popularity.desc")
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

  // Filtered & sorted filmography works
  const personStats = useMemo(() => {
    const all = personQuery.data?.works ?? []
    const directorCount = all.filter(isDirectorWork).length
    const writerCount = all.filter(isWriterWork).length
    const crewCount = all.filter((w) => w.role_kind === "crew").length
    const castCount = all.filter((w) => w.role_kind === "cast").length
    const uniqueInLib = new Set(
      all.filter((w) => w.in_library).map((w) => `${w.media_type}:${w.tmdb_id}`)
    ).size
    const uniqueTotal = new Set(
      all.map((w) => `${w.media_type}:${w.tmdb_id}`)
    ).size
    return {
      directorCount,
      writerCount,
      crewCount,
      castCount,
      uniqueInLib,
      uniqueTotal,
    }
  }, [personQuery.data?.works])

  // Graceful fallback if preselected role (e.g. director/writer) has 0 tagged credits on TMDB
  useEffect(() => {
    if (!personQuery.data || personRoleFilter === "all") return
    const all = personQuery.data.works
    if (all.length === 0) return
    const matched = all.some((w) => matchesPersonRole(w, personRoleFilter))
    if (!matched) {
      if (
        (personRoleFilter === "director" || personRoleFilter === "writer") &&
        all.some((w) => w.role_kind === "crew")
      ) {
        setPersonRoleFilter("crew")
      } else {
        setPersonRoleFilter("all")
      }
    }
  }, [personQuery.data, personRoleFilter])

  const displayedPersonWorks = useMemo(() => {
    const raw = personQuery.data?.works ?? []
    let filtered = raw.filter((w) => {
      if (!matchesPersonRole(w, personRoleFilter)) {
        return false
      }
      if (hideInLibrary && w.in_library) return false
      return true
    })
    // Deduplicate by (media_type, tmdb_id) when showing "all"
    if (personRoleFilter === "all") {
      const seen = new Set<string>()
      filtered = filtered.filter((w) => {
        const key = `${w.media_type}:${w.tmdb_id}`
        if (seen.has(key)) return false
        seen.add(key)
        return true
      })
    }
    if (personSort === "rating") {
      filtered.sort((a, b) => b.vote_average - a.vote_average)
    } else if (personSort === "newest") {
      filtered.sort((a, b) =>
        (b.release_date ?? "").localeCompare(a.release_date ?? "")
      )
    } else {
      filtered.sort((a, b) => b.popularity - a.popularity)
    }
    return filtered
  }, [personQuery.data?.works, personRoleFilter, hideInLibrary, personSort])

  const activeError = isPersonView
    ? personQuery.isError
      ? personQuery.error
      : null
    : isRecommendedView
      ? recommendationsQuery.isError
        ? recommendationsQuery.error
        : null
      : discoverQuery.isError
        ? discoverQuery.error
        : null

  const detail = detailQuery.data

  function renderPersonChip(
    p: TmdbPersonCredit,
    keyPrefix: string,
    rolePreset: PersonRoleFilter = "all"
  ) {
    const avatar = tmdbProfileUrl(p.profile_path)
    const tipLabel =
      rolePreset === "director"
        ? `点击查看 ${p.name} 执导的作品`
        : rolePreset === "writer"
          ? `点击查看 ${p.name} 编剧/原作作品`
          : `点击查看 ${p.name} 的全部作品`
    return (
      <button
        key={`${keyPrefix}-${p.id}`}
        type="button"
        onClick={() => openPersonFilmography({ id: p.id, name: p.name }, rolePreset)}
        className="group flex items-center gap-2 rounded-full border border-border/75 bg-background/60 py-1 pr-3 pl-1 text-xs transition-colors hover:border-primary/50 hover:bg-primary/10"
        title={tipLabel}
      >
        <div className="flex size-6 shrink-0 items-center justify-center overflow-hidden rounded-full bg-muted">
          {avatar ? (
            <img
              src={avatar}
              alt={p.name}
              loading="lazy"
              className="size-full object-cover"
            />
          ) : (
            <User className="size-3.5 text-muted-foreground" />
          )}
        </div>
        <span className="font-medium text-foreground group-hover:text-primary">
          {p.name}
        </span>
        {p.role ? (
          <span className="text-[11px] text-muted-foreground">{p.role}</span>
        ) : null}
      </button>
    )
  }

  return (
    <div className="flex flex-col gap-5">
      <PageHeader
        icon={Compass}
        iconTone="bg-chart-1/15 text-chart-1 ring-chart-1/30"
        eyebrow="TMDB 发现"
        title="发现影视与番剧"
        inlineSlot={
          isPersonView ? (
            <Badge
              variant="secondary"
              className="gap-1.5 rounded-lg px-2.5 py-1 text-xs"
            >
              <User className="size-3 text-primary" />
              <span>影人：{selectedPerson.name}</span>
              <button
                type="button"
                onClick={() => setSelectedPerson(null)}
                aria-label="退出影人视图"
                className="rounded-full p-0.5 hover:bg-muted"
              >
                <X className="size-3" />
              </button>
            </Badge>
          ) : isSearching ? (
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
          ) : (
            <div className="flex flex-wrap items-center gap-2">
              <Tabs value={activeTab} onValueChange={handleTabChange}>
                <TabsList>
                  <TabsTrigger value="recommended">个性推荐</TabsTrigger>
                  <TabsTrigger value="all">全部热门</TabsTrigger>
                  <TabsTrigger value="movie">电影</TabsTrigger>
                  <TabsTrigger value="tv">剧集 / 日漫</TabsTrigger>
                  <TabsTrigger value="library">
                    已在库 ({localMediaList.length})
                  </TabsTrigger>
                </TabsList>
              </Tabs>
              {selectedCompany && (
                <Badge
                  variant="secondary"
                  className="gap-1.5 rounded-lg px-2.5 py-1 text-xs"
                >
                  <Building2 className="size-3 text-primary" />
                  <span>厂牌：{selectedCompany.name}</span>
                  <button
                    type="button"
                    onClick={() => {
                      setSelectedCompany(null)
                      setPage(1)
                    }}
                    aria-label="清除厂牌筛选"
                    className="rounded-full p-0.5 hover:bg-muted"
                  >
                    <X className="size-3" />
                  </button>
                </Badge>
              )}
            </div>
          )
        }
        actions={
          <form onSubmit={handleSearchSubmit} className="flex w-full gap-2 sm:w-80">
            <Input
              placeholder="搜片名、番剧、导演或演员..."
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

      {/* Linked Person Filmography View */}
      {isPersonView ? (
        <div className="flex flex-col gap-5">
          {personQuery.isLoading ? (
            <div className="flex flex-col gap-4">
              <Skeleton className="h-44 w-full rounded-2xl" />
              <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
                {Array.from({ length: 10 }).map((_, idx) => (
                  <Skeleton key={idx} className="aspect-[2/3] w-full rounded-2xl" />
                ))}
              </div>
            </div>
          ) : personQuery.data ? (
            <>
              <Card>
                <CardContent className="flex flex-col gap-4 pt-5 sm:flex-row sm:items-start">
                  <div className="flex size-24 shrink-0 items-center justify-center overflow-hidden rounded-2xl bg-muted ring-1 ring-border/80 sm:size-28">
                    {tmdbProfileUrl(personQuery.data.profile_path) ? (
                      <img
                        src={tmdbProfileUrl(personQuery.data.profile_path)!}
                        alt={personQuery.data.name}
                        className="size-full object-cover"
                      />
                    ) : (
                      <User className="size-10 text-muted-foreground" />
                    )}
                  </div>

                  <div className="flex min-w-0 flex-1 flex-col gap-2">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2">
                        <h2 className="text-xl font-semibold tracking-tight">
                          {personQuery.data.name}
                        </h2>
                        <Badge variant="secondary">
                          {departmentLabel(personQuery.data.known_for_department)}
                        </Badge>
                        <Badge variant="outline" className="tabular-nums">
                          本库已收 {personStats.uniqueInLib} / {personStats.uniqueTotal} 部
                        </Badge>
                      </div>
                      <Button
                        size="sm"
                        variant="outline"
                        className="rounded-xl"
                        onClick={() => setSelectedPerson(null)}
                      >
                        <ArrowLeft data-icon="inline-start" />
                        返回发现
                      </Button>
                    </div>

                    <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
                      {personQuery.data.birthday && (
                        <span className="flex items-center gap-1 tabular-nums">
                          <Calendar className="size-3.5" />
                          {personQuery.data.birthday}
                        </span>
                      )}
                      {personQuery.data.place_of_birth && (
                        <span className="flex items-center gap-1">
                          <MapPin className="size-3.5" />
                          {personQuery.data.place_of_birth}
                        </span>
                      )}
                    </div>

                    {personQuery.data.biography && (
                      <div className="flex flex-col gap-1">
                        <p
                          className={
                            bioExpanded
                              ? "text-xs leading-relaxed text-muted-foreground"
                              : "line-clamp-3 text-xs leading-relaxed text-muted-foreground"
                          }
                        >
                          {personQuery.data.biography}
                        </p>
                        {personQuery.data.biography.length > 180 && (
                          <button
                            type="button"
                            onClick={() => setBioExpanded((v) => !v)}
                            className="w-fit text-xs font-medium text-primary hover:underline"
                          >
                            {bioExpanded ? "收起简介" : "展开完整简介"}
                          </button>
                        )}
                      </div>
                    )}
                  </div>
                </CardContent>
              </Card>

              {/* Filmography Filter Bar */}
              <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-border/80 bg-card/85 px-4 py-3 shadow-xs backdrop-blur-sm">
                <div className="flex flex-wrap items-center gap-1.5">
                  <Button
                    size="sm"
                    className="h-8 rounded-xl text-xs"
                    variant={personRoleFilter === "all" ? "default" : "outline"}
                    onClick={() => setPersonRoleFilter("all")}
                  >
                    全部作品 ({personStats.uniqueTotal})
                  </Button>
                  {personStats.directorCount > 0 && (
                    <Button
                      size="sm"
                      className="h-8 rounded-xl text-xs"
                      variant={
                        personRoleFilter === "director" ? "default" : "outline"
                      }
                      onClick={() => setPersonRoleFilter("director")}
                    >
                      <Clapperboard data-icon="inline-start" />
                      执导作品 ({personStats.directorCount})
                    </Button>
                  )}
                  {personStats.writerCount > 0 && (
                    <Button
                      size="sm"
                      className="h-8 rounded-xl text-xs"
                      variant={
                        personRoleFilter === "writer" ? "default" : "outline"
                      }
                      onClick={() => setPersonRoleFilter("writer")}
                    >
                      编剧 / 原作 ({personStats.writerCount})
                    </Button>
                  )}
                  {personStats.crewCount > personStats.directorCount && (
                    <Button
                      size="sm"
                      className="h-8 rounded-xl text-xs"
                      variant={personRoleFilter === "crew" ? "default" : "outline"}
                      onClick={() => setPersonRoleFilter("crew")}
                    >
                      全部主创 ({personStats.crewCount})
                    </Button>
                  )}
                  {personStats.castCount > 0 && (
                    <Button
                      size="sm"
                      className="h-8 rounded-xl text-xs"
                      variant={personRoleFilter === "cast" ? "default" : "outline"}
                      onClick={() => setPersonRoleFilter("cast")}
                    >
                      <Users data-icon="inline-start" />
                      演员 / 配音 ({personStats.castCount})
                    </Button>
                  )}
                </div>

                <div className="flex flex-wrap items-center gap-3">
                  <Select
                    value={personSort}
                    onValueChange={(v) =>
                      setPersonSort(
                        (v ?? "popularity") as "popularity" | "rating" | "newest"
                      )
                    }
                  >
                    <SelectTrigger className="h-8 w-28 rounded-xl bg-background/60 text-xs">
                      <SelectValue>
                        {personSort === "rating"
                          ? "评分最高"
                          : personSort === "newest"
                            ? "最新作品"
                            : "代表作优先"}
                      </SelectValue>
                    </SelectTrigger>
                    <SelectContent>
                      <SelectGroup>
                        <SelectItem value="popularity">代表作优先</SelectItem>
                        <SelectItem value="rating">评分最高</SelectItem>
                        <SelectItem value="newest">最新作品</SelectItem>
                      </SelectGroup>
                    </SelectContent>
                  </Select>

                  <label className="flex cursor-pointer items-center gap-2 text-xs text-muted-foreground">
                    <span>隐藏已在库</span>
                    <Switch
                      checked={hideInLibrary}
                      onCheckedChange={setHideInLibrary}
                    />
                  </label>
                </div>
              </div>

              {displayedPersonWorks.length > 0 ? (
                <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
                  {displayedPersonWorks.map((work) => {
                    const key = `${work.media_type}:${work.tmdb_id}`
                    return (
                      <PosterCard
                        key={`${work.role_kind}-${work.media_type}-${work.tmdb_id}`}
                        item={work}
                        reason={work.credit_role}
                        localMedia={localMediaByKey.get(key)}
                        requestStatus={requestStatusByKey.get(key)}
                        onSelect={setSelected}
                      />
                    )
                  })}
                </div>
              ) : (
                <Card>
                  <CardContent className="py-8">
                    <Empty>
                      <EmptyHeader>
                        <EmptyTitle>当前筛选下暂无作品</EmptyTitle>
                        <EmptyDescription>
                          {hideInLibrary
                            ? "该影人的主要作品你都已收藏，可关闭「隐藏已在库」查看全部。"
                            : "尝试切换上方角色分类。"}
                        </EmptyDescription>
                      </EmptyHeader>
                    </Empty>
                  </CardContent>
                </Card>
              )}
            </>
          ) : null}
        </div>
      ) : isLibraryView ? (
        /* Seerr-style Existing Local Library Poster Wall */
        <div className="flex flex-col gap-4">
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-border/80 bg-card/85 px-4 py-3 shadow-xs backdrop-blur-sm">
            <div className="flex flex-wrap items-center gap-2">
              <Input
                value={libSearch}
                onChange={(e) => {
                  setLibSearch(e.target.value)
                  setLibPage(1)
                }}
                placeholder="筛选已在库片名、原名或年份..."
                className="h-8 w-52 rounded-xl bg-background/60 text-xs"
              />
              <Select
                value={libTypeFilter}
                onValueChange={(v) => {
                  setLibTypeFilter((v ?? "all") as "all" | "movie" | "tv" | "anime")
                  setLibPage(1)
                }}
              >
                <SelectTrigger className="h-8 w-28 rounded-xl bg-background/60 text-xs">
                  <SelectValue>
                    {libTypeFilter === "movie"
                      ? "仅电影"
                      : libTypeFilter === "tv"
                        ? "仅剧集"
                        : libTypeFilter === "anime"
                          ? "仅日漫"
                          : "全部分类"}
                  </SelectValue>
                </SelectTrigger>
                <SelectContent>
                  <SelectGroup>
                    <SelectItem value="all">全部分类</SelectItem>
                    <SelectItem value="movie">仅电影</SelectItem>
                    <SelectItem value="tv">仅剧集</SelectItem>
                    <SelectItem value="anime">仅日漫</SelectItem>
                  </SelectGroup>
                </SelectContent>
              </Select>
              <Select
                value={libSubFilter}
                onValueChange={(v) => {
                  setLibSubFilter((v ?? "all") as "all" | "covered" | "missing")
                  setLibPage(1)
                }}
              >
                <SelectTrigger className="h-8 w-32 rounded-xl bg-background/60 text-xs">
                  <SelectValue>
                    {libSubFilter === "missing"
                      ? "仅缺中字"
                      : libSubFilter === "covered"
                        ? "已有字幕"
                        : "全部字幕状态"}
                  </SelectValue>
                </SelectTrigger>
                <SelectContent>
                  <SelectGroup>
                    <SelectItem value="all">全部字幕状态</SelectItem>
                    <SelectItem value="covered">已有字幕 / 忽略</SelectItem>
                    <SelectItem value="missing">仅缺中字</SelectItem>
                  </SelectGroup>
                </SelectContent>
              </Select>
              <Select
                value={libSort}
                onValueChange={(v) => {
                  setLibSort((v ?? "recent") as "recent" | "year_desc" | "title")
                  setLibPage(1)
                }}
              >
                <SelectTrigger className="h-8 w-28 rounded-xl bg-background/60 text-xs">
                  <SelectValue>
                    {libSort === "year_desc"
                      ? "年份倒序"
                      : libSort === "title"
                        ? "片名排序"
                        : "最新入库"}
                  </SelectValue>
                </SelectTrigger>
                <SelectContent>
                  <SelectGroup>
                    <SelectItem value="recent">最新入库</SelectItem>
                    <SelectItem value="year_desc">年份倒序</SelectItem>
                    <SelectItem value="title">片名排序</SelectItem>
                  </SelectGroup>
                </SelectContent>
              </Select>
            </div>
            <div className="flex items-center gap-2 text-xs text-muted-foreground tabular-nums">
              <span>共 {filteredLocalMedia.length} 部已在库</span>
              <Button
                size="sm"
                variant="outline"
                className="h-8 rounded-xl"
                render={<Link to="/library" />}
              >
                <FolderOpen data-icon="inline-start" />
                进入媒体库管理
              </Button>
            </div>
          </div>

          {pagedLocalMedia.length > 0 ? (
            <div className="flex flex-col gap-5">
              <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
                {pagedLocalMedia.map((m) => (
                  <Card
                    key={m.id}
                    className="group cursor-pointer overflow-hidden p-0 transition-all duration-200 hover:-translate-y-0.5 hover:ring-primary/45"
                    onClick={() => setSelectedLocalDetail(m)}
                  >
                    <div className="relative aspect-[2/3] w-full overflow-hidden bg-muted">
                      <MediaPosterImage
                        media={m}
                        className="size-full object-cover transition-transform duration-300 group-hover:scale-[1.03]"
                      />
                      <div className="pointer-events-none absolute inset-x-0 bottom-0 h-20 bg-gradient-to-t from-background/85 via-background/30 to-transparent" />
                      <div className="absolute top-2 left-2 flex flex-wrap gap-1">
                        <Badge
                          variant="secondary"
                          className="bg-background/80 backdrop-blur-sm"
                        >
                          {m.media_type === "movie" ? "电影" : "剧集"}
                        </Badge>
                        {m.is_anime && (
                          <Badge variant="default">
                            <Sparkles data-icon="inline-start" />
                            日漫
                          </Badge>
                        )}
                      </div>
                      <div className="absolute top-2 right-2 flex flex-col items-end gap-1">
                        {m.subtitle_status === "missing" ? (
                          <Badge variant="destructive">缺中字</Badge>
                        ) : m.subtitle_status === "ignored" ? (
                          <Badge
                            variant="secondary"
                            className="bg-background/85 text-muted-foreground backdrop-blur-sm"
                          >
                            无需字幕
                          </Badge>
                        ) : (
                          <Badge
                            variant="secondary"
                            className="gap-1 bg-background/85 text-success backdrop-blur-sm"
                          >
                            <CheckCircle2 className="size-3" />
                            {m.subtitle_status === "llm" ? "LLM 双语" : "已覆盖"}
                          </Badge>
                        )}
                      </div>
                    </div>
                    <CardHeader className="gap-0.5 p-3">
                      <CardTitle className="truncate text-sm font-medium">
                        {m.title}
                      </CardTitle>
                      <CardDescription className="flex items-center justify-between gap-2 text-xs tabular-nums">
                        <span>{m.year ?? "未知年份"}</span>
                        <span className="truncate text-[11px] opacity-80">
                          {m.subtitle_summary ?? "已在库"}
                        </span>
                      </CardDescription>
                    </CardHeader>
                  </Card>
                ))}
              </div>

              {libTotalPages > 1 && (
                <div className="flex items-center justify-center gap-3 pt-1">
                  <Button
                    variant="outline"
                    size="sm"
                    className="rounded-xl"
                    disabled={safeLibPage <= 1}
                    onClick={() => setLibPage((p) => Math.max(1, p - 1))}
                  >
                    <ChevronLeft data-icon="inline-start" />
                    上一页
                  </Button>
                  <span className="rounded-xl border border-border/70 bg-card/80 px-3 py-1 text-xs font-medium text-muted-foreground tabular-nums">
                    第 {safeLibPage} / {libTotalPages} 页
                  </span>
                  <Button
                    variant="outline"
                    size="sm"
                    className="rounded-xl"
                    disabled={safeLibPage >= libTotalPages}
                    onClick={() => setLibPage((p) => Math.min(libTotalPages, p + 1))}
                  >
                    下一页
                    <ChevronRight data-icon="inline-end" />
                  </Button>
                </div>
              )}
            </div>
          ) : (
            <Card>
              <CardContent className="py-8">
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>未匹配到已在库影片</EmptyTitle>
                    <EmptyDescription>
                      尝试清空筛选关键词，或前往媒体库点击「同步 Jellyfin」。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              </CardContent>
            </Card>
          )}
        </div>
      ) : isRecommendedView ? (
        /* Personalized Recommendations View */
        <div className="flex flex-col gap-5">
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
                          {displayed.map((item) => {
                            const key = `${item.media_type}:${item.tmdb_id}`
                            return (
                              <PosterCard
                                key={`${shelf.id}-${item.media_type}-${item.tmdb_id}`}
                                item={item}
                                reason={item.reason}
                                localMedia={localMediaByKey.get(key)}
                                requestStatus={requestStatusByKey.get(key)}
                                onSelect={setSelected}
                              />
                            )
                          })}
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
          {/* Matched People Pills when searching a director/actor name */}
          {isSearching &&
            peopleSearchQuery.data &&
            peopleSearchQuery.data.length > 0 && (
              <div className="flex flex-wrap items-center gap-2 rounded-2xl border border-border/80 bg-card/85 px-4 py-3 shadow-xs backdrop-blur-sm">
                <span className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
                  <Users className="size-3.5 text-primary" />
                  相关影人（点击查作品）：
                </span>
                {peopleSearchQuery.data.map((person) => {
                  const avatar = tmdbProfileUrl(person.profile_path)
                  return (
                    <button
                      key={person.id}
                      type="button"
                      onClick={() =>
                        openPersonFilmography(
                          {
                            id: person.id,
                            name: person.name,
                          },
                          person.known_for_department === "Directing"
                            ? "director"
                            : person.known_for_department === "Writing"
                              ? "writer"
                              : person.known_for_department === "Acting"
                                ? "cast"
                                : "all"
                        )
                      }
                      className="group flex items-center gap-2 rounded-full border border-border/75 bg-background/60 py-1 pr-3 pl-1 text-xs transition-colors hover:border-primary/50 hover:bg-primary/10"
                    >
                      <div className="flex size-6 shrink-0 items-center justify-center overflow-hidden rounded-full bg-muted">
                        {avatar ? (
                          <img
                            src={avatar}
                            alt={person.name}
                            loading="lazy"
                            className="size-full object-cover"
                          />
                        ) : (
                          <User className="size-3.5 text-muted-foreground" />
                        )}
                      </div>
                      <span className="font-medium group-hover:text-primary">
                        {person.name}
                      </span>
                      <span className="text-[11px] text-muted-foreground">
                        {departmentLabel(person.known_for_department)}
                      </span>
                    </button>
                  )
                })}
              </div>
            )}

          <div className="flex flex-col gap-3 rounded-2xl border border-border/80 bg-card/85 px-4 py-3 shadow-xs backdrop-blur-sm">
            <div className="flex flex-wrap items-center gap-2">
              <span className="mr-1 flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
                <SlidersHorizontal className="size-3.5 text-primary" />
                排序与筛选
              </span>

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

              {!isSearching && (
                <Select
                  value={genre}
                  onValueChange={(v) => {
                    setGenre(v ?? "all")
                    setCustomGenreLabel(null)
                    setPage(1)
                  }}
                >
                  <SelectTrigger className="h-8 w-32 rounded-xl bg-background/60 text-xs">
                    <SelectValue>
                      {customGenreLabel ?? optionLabel(GENRE_OPTIONS, genre)}
                    </SelectValue>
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
                {displayedBrowseItems.map((item) => {
                  const key = `${item.media_type}:${item.tmdb_id}`
                  return (
                    <PosterCard
                      key={`${item.media_type}-${item.tmdb_id}`}
                      item={item}
                      localMedia={localMediaByKey.get(key)}
                      requestStatus={requestStatusByKey.get(key)}
                      onSelect={setSelected}
                    />
                  )
                })}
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

      {/* Rich Detail + Credits + Linked Discovery Dialog */}
      <Dialog
        open={selected !== null}
        onOpenChange={(open) => !open && setSelected(null)}
      >
        <DialogContent className="max-h-[90dvh] overflow-y-auto p-0 sm:max-w-2xl">
          {selected && (
            <div className="flex flex-col">
              {/* Backdrop Banner */}
              <div className="relative h-36 w-full overflow-hidden rounded-t-xl bg-muted sm:h-44">
                {tmdbBackdropUrl(
                  detail?.summary.backdrop_path ?? selected.backdrop_path
                ) ? (
                  <img
                    src={
                      tmdbBackdropUrl(
                        detail?.summary.backdrop_path ?? selected.backdrop_path
                      )!
                    }
                    alt={selected.title}
                    className="size-full object-cover"
                  />
                ) : (
                  <div className="jellint-atmosphere size-full" />
                )}
                <div className="pointer-events-none absolute inset-0 bg-gradient-to-t from-background via-background/55 to-transparent" />
              </div>

              <div className="relative -mt-16 flex flex-col gap-4 px-5 pb-5">
                {/* Poster + Core Metadata Header */}
                <div className="flex items-end gap-4">
                  <div className="hidden aspect-[2/3] w-24 shrink-0 overflow-hidden rounded-xl bg-muted shadow-md ring-1 ring-border/80 sm:block">
                    {tmdbPosterUrl(selected.poster_path) ? (
                      <img
                        src={tmdbPosterUrl(selected.poster_path)!}
                        alt={selected.title}
                        className="size-full object-cover"
                      />
                    ) : (
                      <div className="flex size-full items-center justify-center text-muted-foreground">
                        <Film className="size-6" />
                      </div>
                    )}
                  </div>

                  <DialogHeader className="min-w-0 flex-1 text-left">
                    <DialogTitle className="text-lg font-semibold tracking-tight sm:text-xl">
                      {selected.title}
                    </DialogTitle>
                    <DialogDescription className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs">
                      {selected.original_title &&
                      selected.original_title !== selected.title ? (
                        <span>{selected.original_title}</span>
                      ) : null}
                      <span className="tabular-nums">
                        {selected.release_date?.slice(0, 4) ?? "未知年份"}
                      </span>
                      <span className="flex items-center gap-1 font-semibold text-foreground tabular-nums">
                        <Star className="size-3 text-warning" />
                        {selected.vote_average.toFixed(1)}
                        {detail?.vote_count ? (
                          <span className="font-normal text-muted-foreground">
                            ({detail.vote_count.toLocaleString()})
                          </span>
                        ) : null}
                      </span>
                      {detail?.runtime ? (
                        <span className="flex items-center gap-1 tabular-nums">
                          <Clock className="size-3" />
                          {detail.runtime} 分钟
                        </span>
                      ) : null}
                      {detail?.number_of_seasons ? (
                        <span className="tabular-nums">
                          {detail.number_of_seasons} 季
                          {detail.number_of_episodes
                            ? ` · ${detail.number_of_episodes} 集`
                            : ""}
                        </span>
                      ) : null}
                      {statusLabel(detail?.status) ? (
                        <Badge variant="outline" className="text-[10px]">
                          {statusLabel(detail?.status)}
                        </Badge>
                      ) : null}
                    </DialogDescription>
                  </DialogHeader>
                </div>

                {detail?.tagline && (
                  <p className="border-l-2 border-primary/60 pl-3 text-xs italic text-muted-foreground">
                    “{detail.tagline}”
                  </p>
                )}

                {/* Clickable Genres & Type Badges */}
                <div className="flex flex-wrap items-center gap-1.5">
                  <Badge variant="secondary">
                    {selected.media_type === "movie" ? "电影" : "剧集"}
                  </Badge>
                  {selected.is_anime && <Badge>日漫</Badge>}
                  {(detail?.summary.in_library ?? selected.in_library) && (
                    <Badge variant="outline" className="text-success">
                      本地库已收录
                    </Badge>
                  )}
                  {detail?.genre_items.map((g) => (
                    <button
                      key={g.id}
                      type="button"
                      onClick={() => jumpToGenre(g, selected.media_type)}
                      className="rounded-full border border-border/75 bg-card px-2.5 py-0.5 text-[11px] font-medium text-muted-foreground transition-colors hover:border-primary/50 hover:bg-primary/10 hover:text-primary"
                      title={`点击筛选「${g.name}」类型`}
                    >
                      {g.name}
                    </button>
                  ))}
                  {detail?.countries.slice(0, 2).map((c) => (
                    <span
                      key={c}
                      className="inline-flex items-center gap-1 text-[11px] text-muted-foreground"
                    >
                      <Globe className="size-3" />
                      {c}
                    </span>
                  ))}
                </div>

                {/* Synopsis */}
                <p className="text-sm leading-relaxed text-muted-foreground">
                  {detail?.summary.overview || selected.overview || "暂无简介。"}
                </p>

                {/* Credits Loading Skeleton */}
                {detailQuery.isLoading && (
                  <div className="flex flex-col gap-2">
                    <Skeleton className="h-8 w-2/3 rounded-xl" />
                    <div className="grid grid-cols-4 gap-2 sm:grid-cols-6">
                      {Array.from({ length: 6 }).map((_, i) => (
                        <Skeleton key={i} className="h-24 rounded-xl" />
                      ))}
                    </div>
                  </div>
                )}

                {/* Directors & Writers (clickable linked search) */}
                {detail &&
                  (detail.directors.length > 0 || detail.writers.length > 0) && (
                    <div className="flex flex-col gap-2 rounded-xl border border-border/70 bg-background/45 p-3">
                      <span className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
                        <Clapperboard className="size-3.5 text-primary" />
                        导演与主创（点击查看全部作品）
                      </span>
                      <div className="flex flex-wrap gap-1.5">
                        {detail.directors.map((p) =>
                          renderPersonChip(p, "dir", "director")
                        )}
                        {detail.writers
                          .filter(
                            (w) => !detail.directors.some((d) => d.id === w.id)
                          )
                          .map((p) => renderPersonChip(p, "wri", "writer"))}
                      </div>
                    </div>
                  )}

                {/* Cast Portrait Grid (clickable linked search) */}
                {detail && detail.cast.length > 0 && (
                  <div className="flex flex-col gap-2 rounded-xl border border-border/70 bg-background/45 p-3">
                    <span className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
                      <Users className="size-3.5 text-primary" />
                      主要演员 / 声优（点击联动查作品）
                    </span>
                    <div className="grid grid-cols-3 gap-2 sm:grid-cols-6">
                      {detail.cast.slice(0, 6).map((actor) => {
                        const avatar = tmdbProfileUrl(actor.profile_path)
                        return (
                          <button
                            key={actor.id}
                            type="button"
                            onClick={() =>
                              openPersonFilmography(
                                {
                                  id: actor.id,
                                  name: actor.name,
                                },
                                "cast"
                              )
                            }
                            className="group flex flex-col items-center gap-1.5 rounded-xl border border-transparent p-1.5 text-center transition-colors hover:border-primary/40 hover:bg-primary/8"
                            title={`查看 ${actor.name} 出演/配音的作品`}
                          >
                            <div className="flex size-12 items-center justify-center overflow-hidden rounded-full bg-muted ring-1 ring-border/70 transition-all group-hover:ring-primary/60">
                              {avatar ? (
                                <img
                                  src={avatar}
                                  alt={actor.name}
                                  loading="lazy"
                                  className="size-full object-cover"
                                />
                              ) : (
                                <User className="size-5 text-muted-foreground" />
                              )}
                            </div>
                            <div className="flex w-full flex-col leading-tight">
                              <span className="truncate text-[11px] font-medium text-foreground group-hover:text-primary">
                                {actor.name}
                              </span>
                              {actor.role ? (
                                <span className="truncate text-[10px] text-muted-foreground">
                                  {actor.role}
                                </span>
                              ) : null}
                            </div>
                          </button>
                        )
                      })}
                    </div>
                  </div>
                )}

                {/* Clickable Production Studios / Networks */}
                {detail && detail.studios.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="flex items-center gap-1 text-xs text-muted-foreground">
                      <Building2 className="size-3.5" />
                      出品 / 厂牌：
                    </span>
                    {detail.studios.map((studio) => (
                      <button
                        key={studio.id}
                        type="button"
                        onClick={() =>
                          jumpToStudio(studio, selected.media_type)
                        }
                        className="rounded-lg border border-border/75 bg-card px-2 py-0.5 text-[11px] font-medium text-muted-foreground transition-colors hover:border-primary/50 hover:bg-primary/10 hover:text-primary"
                        title={`点击查看「${studio.name}」出品的其他作品`}
                      >
                        {studio.name}
                      </button>
                    ))}
                  </div>
                )}

                {/* Same-Series / Franchise Completion */}
                <SeriesCompletionSection
                  mediaType={selected.media_type}
                  tmdbId={selected.tmdb_id}
                  onSelectItem={(item) => setSelected(item)}
                />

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

                {(() => {
                  const existing = localMediaByKey.get(
                    `${selected.media_type}:${selected.tmdb_id}`
                  )
                  const jfPlay = existing
                    ? jellyfinPlayUrl(
                        settingsQuery.data?.jellyfin.url,
                        existing.jellyfin_item_id
                      )
                    : null
                  if (!existing) return null
                  return (
                    <div className="flex flex-col gap-2 rounded-2xl border border-success/35 bg-success/5 p-3">
                      <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                        <div className="flex items-center gap-1.5 font-medium text-success">
                          <CheckCircle2 className="size-4" />
                          <span>已在本地媒体库中</span>
                          <Badge
                            variant={
                              existing.subtitle_status === "missing"
                                ? "destructive"
                                : "secondary"
                            }
                          >
                            {existing.subtitle_summary || existing.subtitle_status}
                          </Badge>
                        </div>
                      </div>
                      <div className="flex flex-wrap gap-2">
                        {jfPlay && (
                          <Button
                            size="sm"
                            render={
                              <a href={jfPlay} target="_blank" rel="noreferrer" />
                            }
                          >
                            <Play data-icon="inline-start" />
                            在 Jellyfin 中播放
                          </Button>
                        )}
                        <Button
                          size="sm"
                          variant="secondary"
                          onClick={() => {
                            setSelected(null)
                            navigate(`/library?inspect=${existing.id}`)
                          }}
                        >
                          <FolderOpen data-icon="inline-start" />
                          管理文件与字幕
                        </Button>
                        <Button
                          size="sm"
                          variant="outline"
                          onClick={() => {
                            setSelected(null)
                            navigate(`/library?sub_media=${existing.id}`)
                          }}
                        >
                          <Subtitles data-icon="inline-start" />
                          搜字幕
                        </Button>
                      </div>
                    </div>
                  )
                })()}

                <DialogFooter className="pt-1">
                  <Button
                    variant="outline"
                    className="rounded-xl"
                    onClick={() => {
                      const existing = localMediaByKey.get(
                        `${selected.media_type}:${selected.tmdb_id}`
                      )
                      const q = encodeURIComponent(selected.original_title || selected.title)
                      setSelected(null)
                      navigate(
                        existing
                          ? `/downloads?q=${q}&media_id=${existing.id}`
                          : `/downloads?q=${q}`
                      )
                    }}
                  >
                    <Search data-icon="inline-start" />
                    {localMediaByKey.has(`${selected.media_type}:${selected.tmdb_id}`)
                      ? "手动挑种洗版"
                      : "手动搜种"}
                  </Button>
                  <Button
                    className="rounded-xl"
                    disabled={requestMutation.isPending}
                    onClick={() => requestMutation.mutate(selected)}
                  >
                    <Plus data-icon="inline-start" />
                    {requestMutation.isPending
                      ? "提交中..."
                      : localMediaByKey.has(`${selected.media_type}:${selected.tmdb_id}`)
                        ? "重新请求 / 补全追更"
                        : "发起请求 / 追更"}
                  </Button>
                </DialogFooter>
              </div>
            </div>
          )}
        </DialogContent>
      </Dialog>

      <SeerrMediaDetailDialog
        media={selectedLocalDetail}
        onClose={() => setSelectedLocalDetail(null)}
        onInspectFiles={(item) => navigate(`/library?inspect=${item.id}`)}
        onSearchSubtitles={(item) => navigate(`/library?sub_media=${item.id}`)}
        onPreviewRename={(item) => navigate(`/library?inspect=${item.id}`)}
      />
    </div>
  )
}
