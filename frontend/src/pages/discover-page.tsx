import { useEffect, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Compass,
  Film,
  Plus,
  Search,
  Sparkles,
  Star,
  X,
} from "lucide-react"
import { Link, useNavigate, useSearchParams } from "react-router-dom"

import { PageHeader } from "@/components/page-chrome"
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
import { Skeleton } from "@/components/ui/skeleton"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { api, tmdbPosterUrl, type TmdbSummary } from "@/lib/api"

export function DiscoverPage() {
  const [searchParams, setSearchParams] = useSearchParams()
  const initialQ = searchParams.get("q") ?? ""
  const [searchInput, setSearchInput] = useState(initialQ)
  const [submittedQuery, setSubmittedQuery] = useState(initialQ)
  const [mediaType, setMediaType] = useState("all")
  const [page, setPage] = useState(1)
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

  const discoverQuery = useQuery({
    queryKey: ["discover", submittedQuery, mediaType, page],
    queryFn: () =>
      submittedQuery.trim()
        ? api.discoverSearch(submittedQuery.trim(), page)
        : api.discoverTrending(mediaType, page),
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

  function handleMediaTypeChange(next: string) {
    setMediaType(next)
    setPage(1)
  }

  return (
    <div className="flex flex-col gap-5">
      <PageHeader
        icon={Compass}
        iconTone="bg-chart-1/15 text-chart-1 ring-chart-1/30"
        eyebrow="TMDB 发现"
        title="发现影视与番剧"
        description="浏览热门趋势或按中英日片名检索，一键发起请求自动搜种，或跳转至 Prowlarr / Jackett 手动挑种。"
        inlineSlot={
          !submittedQuery.trim() ? (
            <Tabs value={mediaType} onValueChange={handleMediaTypeChange}>
              <TabsList>
                <TabsTrigger value="all">全部热门</TabsTrigger>
                <TabsTrigger value="movie">电影</TabsTrigger>
                <TabsTrigger value="tv">剧集 / 日漫</TabsTrigger>
              </TabsList>
            </Tabs>
          ) : (
            <Badge variant="secondary" className="gap-1.5 rounded-lg px-2.5 py-1 text-xs">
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

      {discoverQuery.isError && (
        <Alert variant="destructive" className="rounded-2xl">
          <AlertTitle>无法加载 TMDB 数据</AlertTitle>
          <AlertDescription className="flex items-center justify-between gap-4">
            <span>
              {discoverQuery.error.message} — 请先在设置页填写 TMDB API Key。
            </span>
            <Button variant="outline" size="sm" render={<Link to="/settings" />}>
              前往设置
            </Button>
          </AlertDescription>
        </Alert>
      )}

      {discoverQuery.isLoading ? (
        <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
          {Array.from({ length: 10 }).map((_, idx) => (
            <div key={idx} className="flex flex-col gap-2">
              <Skeleton className="aspect-[2/3] w-full rounded-2xl" />
              <Skeleton className="h-4 w-3/4 rounded-md" />
            </div>
          ))}
        </div>
      ) : discoverQuery.data && discoverQuery.data.length > 0 ? (
        <div className="flex flex-col gap-5">
          <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
            {discoverQuery.data.map((item) => {
              const poster = tmdbPosterUrl(item.poster_path)
              return (
                <Card
                  key={`${item.media_type}-${item.tmdb_id}`}
                  className="group cursor-pointer overflow-hidden p-0 transition-all duration-200 hover:-translate-y-0.5 hover:ring-primary/45"
                  onClick={() => setSelected(item)}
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
                    <CardTitle className="truncate text-sm font-medium">
                      {item.title}
                    </CardTitle>
                    <CardDescription className="flex items-center justify-between text-xs tabular-nums">
                      <span>{item.release_date?.slice(0, 4) ?? "未知年份"}</span>
                      <span className="truncate text-[11px] opacity-75">
                        #{item.tmdb_id}
                      </span>
                    </CardDescription>
                  </CardHeader>
                </Card>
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
        !discoverQuery.isError && (
          <Card>
            <CardContent className="py-8">
              <Empty>
                <EmptyHeader>
                  <EmptyTitle>没有找到结果</EmptyTitle>
                  <EmptyDescription>尝试换一个中英文片名或日文原名搜索。</EmptyDescription>
                </EmptyHeader>
              </Empty>
            </CardContent>
          </Card>
        )
      )}

      <Dialog open={selected !== null} onOpenChange={(open) => !open && setSelected(null)}>
        <DialogContent className="max-h-[88dvh] overflow-y-auto sm:max-w-lg">
          {selected && (
            <>
              <DialogHeader>
                <DialogTitle>{selected.title}</DialogTitle>
                <DialogDescription>
                  {selected.original_title && selected.original_title !== selected.title
                    ? `${selected.original_title} · `
                    : ""}
                  {selected.release_date?.slice(0, 4) ?? "未知年份"} · TMDB #{selected.tmdb_id}
                </DialogDescription>
              </DialogHeader>

              <CardContent className="flex flex-col gap-3 px-0">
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
              </CardContent>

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
