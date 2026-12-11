import { useEffect, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { ChevronLeft, ChevronRight, Film, Plus, Search, Sparkles, Star } from "lucide-react"
import { Link, useNavigate, useSearchParams } from "react-router-dom"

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
  const [searchParams] = useSearchParams()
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
      setSelected(null)
    },
  })

  function handleSearchSubmit(e: React.FormEvent) {
    e.preventDefault()
    setPage(1)
    setSubmittedQuery(searchInput)
  }

  function handleMediaTypeChange(next: string) {
    setMediaType(next)
    setPage(1)
  }

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
        <div className="flex flex-col gap-1">
          <h1 className="text-2xl font-semibold tracking-tight">发现影视与番剧</h1>
          <p className="text-sm text-muted-foreground">
            由 TMDB 驱动，一键发起请求或跳转至 Prowlarr / Jackett / RSS 搜种。
          </p>
        </div>

        <form onSubmit={handleSearchSubmit} className="flex w-full gap-2 sm:w-96">
          <Input
            placeholder="搜索电影、剧集或日漫..."
            value={searchInput}
            onChange={(e) => setSearchInput(e.target.value)}
          />
          <Button type="submit">
            <Search data-icon="inline-start" />
            搜索
          </Button>
        </form>
      </div>

      {!submittedQuery.trim() && (
        <Tabs value={mediaType} onValueChange={handleMediaTypeChange}>
          <TabsList>
            <TabsTrigger value="all">全部热门</TabsTrigger>
            <TabsTrigger value="movie">电影</TabsTrigger>
            <TabsTrigger value="tv">剧集 / 日漫</TabsTrigger>
          </TabsList>
        </Tabs>
      )}

      {discoverQuery.isError && (
        <Alert variant="destructive">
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
              <Skeleton className="aspect-[2/3] w-full rounded-xl" />
              <Skeleton className="h-4 w-3/4" />
            </div>
          ))}
        </div>
      ) : discoverQuery.data && discoverQuery.data.length > 0 ? (
        <div className="flex flex-col gap-4">
          <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
            {discoverQuery.data.map((item) => {
              const poster = tmdbPosterUrl(item.poster_path)
              return (
                <Card
                  key={`${item.media_type}-${item.tmdb_id}`}
                  className="cursor-pointer overflow-hidden p-0 transition-transform hover:-translate-y-0.5"
                  onClick={() => setSelected(item)}
                >
                  <div className="relative aspect-[2/3] w-full bg-muted">
                    {poster ? (
                      <img
                        src={poster}
                        alt={item.title}
                        loading="lazy"
                        className="size-full object-cover"
                      />
                    ) : (
                      <div className="flex size-full items-center justify-center text-muted-foreground">
                        <Film className="size-8" />
                      </div>
                    )}
                    <div className="absolute top-2 left-2 flex flex-wrap gap-1">
                      <Badge variant="secondary">
                        {item.media_type === "movie" ? "电影" : "剧集"}
                      </Badge>
                      {item.is_anime && (
                        <Badge variant="default">
                          <Sparkles data-icon="inline-start" />
                          日漫
                        </Badge>
                      )}
                      {item.in_library && (
                        <Badge variant="outline" className="bg-background/85">
                          已在库中
                        </Badge>
                      )}
                    </div>
                  </div>
                  <CardHeader className="p-3">
                    <CardTitle className="truncate text-sm">{item.title}</CardTitle>
                    <CardDescription className="flex items-center justify-between text-xs">
                      <span>{item.release_date?.slice(0, 4) ?? "未知"}</span>
                      <span className="flex items-center gap-1">
                        <Star className="size-3" />
                        {item.vote_average.toFixed(1)}
                      </span>
                    </CardDescription>
                  </CardHeader>
                </Card>
              )
            })}
          </div>

          <div className="flex items-center justify-center gap-3 pt-2">
            <Button
              variant="outline"
              size="sm"
              disabled={page <= 1 || discoverQuery.isFetching}
              onClick={() => setPage((p) => Math.max(1, p - 1))}
            >
              <ChevronLeft data-icon="inline-start" />
              上一页
            </Button>
            <span className="text-sm text-muted-foreground">第 {page} 页</span>
            <Button
              variant="outline"
              size="sm"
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
          <Empty>
            <EmptyHeader>
              <EmptyTitle>没有找到结果</EmptyTitle>
              <EmptyDescription>尝试换一个中英文片名或日文原名搜索。</EmptyDescription>
            </EmptyHeader>
          </Empty>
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
                </div>
                <p className="text-sm leading-relaxed text-muted-foreground">
                  {selected.overview || "暂无简介。"}
                </p>
              </CardContent>

              <DialogFooter>
                <Button
                  variant="outline"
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
