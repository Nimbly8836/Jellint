import { useMemo } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  AlertCircle,
  CheckCircle2,
  Clock,
  Inbox,
  RefreshCw,
  Search,
  Trash2,
} from "lucide-react"
import { useNavigate } from "react-router-dom"

import { BentoCardHeader, KpiStrip, PageHeader } from "@/components/page-chrome"
import { MediaPosterImage } from "@/components/seerr-media-detail"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent } from "@/components/ui/card"
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@/components/ui/empty"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { api } from "@/lib/api"

function requestStatusBadge(status: string) {
  switch (status) {
    case "searching":
      return <Badge variant="default">搜种中...</Badge>
    case "downloading":
      return <Badge variant="secondary">已推种下载中</Badge>
    case "completed":
    case "available":
      return <Badge variant="secondary">已入库</Badge>
    case "no_results":
      return <Badge variant="destructive">无可用种子</Badge>
    case "failed":
      return <Badge variant="destructive">搜种/推种失败</Badge>
    case "approved":
      return <Badge variant="outline">待搜种</Badge>
    default:
      return <Badge variant="outline">{status}</Badge>
  }
}

export function RequestsPage() {
  const navigate = useNavigate()
  const queryClient = useQueryClient()

  const requestsQuery = useQuery({
    queryKey: ["requests"],
    queryFn: api.listRequests,
    refetchInterval: (query) => {
      const hasSearching = query.state.data?.some((r) => r.status === "searching")
      return hasSearching ? 2_500 : 10_000
    },
  })
  const mediaQuery = useQuery({
    queryKey: ["media"],
    queryFn: api.listMedia,
  })

  const retryMutation = useMutation({
    mutationFn: (id: number) => api.retryRequestSearch(id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["requests"] })
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
    },
  })

  const deleteMutation = useMutation({
    mutationFn: (id: number) => api.deleteRequest(id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["requests"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
    },
  })

  const mediaById = useMemo(
    () => new Map((mediaQuery.data ?? []).map((m) => [m.id, m])),
    [mediaQuery.data]
  )
  const requests = requestsQuery.data ?? []

  const kpis = useMemo(() => {
    const downloading = requests.filter((r) => r.status === "downloading").length
    const completed = requests.filter(
      (r) => r.status === "completed" || r.status === "available"
    ).length
    const needsAttention = requests.filter(
      (r) => r.status === "no_results" || r.status === "failed"
    ).length
    return [
      {
        label: "请求总数",
        value: String(requests.length),
        icon: Inbox,
        tone: "bg-chart-1/15 text-chart-1",
      },
      {
        label: "下载 / 搜种中",
        value: String(
          downloading + requests.filter((r) => r.status === "searching").length
        ),
        icon: Clock,
        tone: "bg-info/15 text-info",
      },
      {
        label: "已入库完成",
        value: String(completed),
        icon: CheckCircle2,
        tone: "bg-success/15 text-success",
      },
      {
        label: "缺种 / 失败",
        value: String(needsAttention),
        icon: AlertCircle,
        tone: "bg-warning/15 text-warning",
      },
    ]
  }, [requests])

  return (
    <div className="flex flex-col gap-5">
      <PageHeader
        icon={Inbox}
        iconTone="bg-chart-4/15 text-chart-4 ring-chart-4/30"
        eyebrow="自动追剧"
        title="请求与自动搜种"
        description="发起请求后自动向 Prowlarr / Jackett / RSS 搜种并推给 Transmission；无可用种子或失败会清晰标出原因。"
        actions={
          <Button
            variant="outline"
            size="sm"
            className="rounded-xl bg-card/80 backdrop-blur-sm"
            onClick={() => requestsQuery.refetch()}
          >
            <RefreshCw data-icon="inline-start" />
            刷新状态
          </Button>
        }
      />

      <KpiStrip items={kpis} />

      <Card>
        <BentoCardHeader
          icon={Inbox}
          iconTone="bg-chart-4/15 text-chart-4"
          title={`请求列表 (${requests.length})`}
          description="自动搜种不到时，可直接点「手动挑种」换关键词挑选资源。"
        />
        <CardContent>
          {requests.length > 0 ? (
            <>
              {/* Mobile Cards (< md) */}
              <div className="flex flex-col gap-3 md:hidden">
                {requests.map((req) => {
                  const media = mediaById.get(req.media_id)
                  const title = media?.title ?? `Media #${req.media_id}`
                  return (
                    <div
                      key={req.id}
                      className="flex flex-col gap-2 rounded-xl border border-border/70 bg-background/45 p-3"
                    >
                      <div className="flex items-start justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-2.5">
                          {media && (
                            <button
                              type="button"
                              className="aspect-[2/3] w-10 shrink-0 overflow-hidden rounded-md border border-border/70 bg-muted"
                              onClick={() => navigate(`/library?detail=${media.id}`)}
                            >
                              <MediaPosterImage media={media} />
                            </button>
                          )}
                          <button
                            type="button"
                            className="truncate text-left text-sm font-medium hover:text-primary"
                            onClick={() =>
                              media && navigate(`/library?detail=${media.id}`)
                            }
                          >
                            {title}
                          </button>
                        </div>
                        {requestStatusBadge(req.status)}
                      </div>
                      <div className="flex flex-wrap gap-1">
                        <Badge variant="secondary">
                          {media?.media_type === "movie" ? "电影" : "剧集"}
                        </Badge>
                        {media?.is_anime && <Badge>日漫</Badge>}
                      </div>
                      <p className="text-xs leading-relaxed text-muted-foreground">
                        {req.note || "尚未执行自动搜种，点击下方「重新搜种」立即查询索引源。"}
                      </p>
                      <div className="flex flex-wrap gap-2 pt-1">
                        <Button
                          size="sm"
                          variant="secondary"
                          className="rounded-lg"
                          disabled={
                            req.status === "searching" || retryMutation.isPending
                          }
                          onClick={() => retryMutation.mutate(req.id)}
                        >
                          <RefreshCw data-icon="inline-start" />
                          重新搜种
                        </Button>
                        <Button
                          size="sm"
                          variant="outline"
                          className="rounded-lg"
                          onClick={() =>
                            navigate(
                              `/downloads?q=${encodeURIComponent(
                                media?.original_title || title
                              )}&media_id=${req.media_id}`
                            )
                          }
                        >
                          <Search data-icon="inline-start" />
                          手动挑种
                        </Button>
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          className="rounded-lg"
                          aria-label="删除请求"
                          disabled={deleteMutation.isPending}
                          onClick={() => deleteMutation.mutate(req.id)}
                        >
                          <Trash2 />
                        </Button>
                      </div>
                    </div>
                  )
                })}
              </div>

              {/* Desktop Table (>= md) */}
              <div className="hidden md:block">
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>片名</TableHead>
                      <TableHead>类型</TableHead>
                      <TableHead>种子状态</TableHead>
                      <TableHead>详细说明</TableHead>
                      <TableHead className="text-right">操作</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {requests.map((req) => {
                      const media = mediaById.get(req.media_id)
                      const title = media?.title ?? `Media #${req.media_id}`
                      return (
                        <TableRow key={req.id}>
                          <TableCell className="font-medium">
                            <div className="flex items-center gap-2.5">
                              {media && (
                                <button
                                  type="button"
                                  className="aspect-[2/3] w-9 shrink-0 overflow-hidden rounded-md border border-border/70 bg-muted"
                                  onClick={() => navigate(`/library?detail=${media.id}`)}
                                >
                                  <MediaPosterImage media={media} />
                                </button>
                              )}
                              <button
                                type="button"
                                className="truncate text-left hover:text-primary hover:underline"
                                onClick={() =>
                                  media && navigate(`/library?detail=${media.id}`)
                                }
                              >
                                {title}
                              </button>
                            </div>
                          </TableCell>
                          <TableCell>
                            <div className="flex gap-1">
                              <Badge variant="secondary">
                                {media?.media_type === "movie" ? "电影" : "剧集"}
                              </Badge>
                              {media?.is_anime && <Badge>日漫</Badge>}
                            </div>
                          </TableCell>
                          <TableCell>{requestStatusBadge(req.status)}</TableCell>
                          <TableCell className="max-w-md whitespace-normal text-xs text-muted-foreground">
                            {req.note || "旧记录尚未自动搜种，请点击右侧「重新搜种」。"}
                          </TableCell>
                          <TableCell className="text-right">
                            <div className="flex justify-end gap-1.5">
                              <Button
                                size="sm"
                                variant="secondary"
                                className="rounded-lg"
                                disabled={
                                  req.status === "searching" || retryMutation.isPending
                                }
                                onClick={() => retryMutation.mutate(req.id)}
                              >
                                <RefreshCw data-icon="inline-start" />
                                重新搜种
                              </Button>
                              <Button
                                size="sm"
                                variant="outline"
                                className="rounded-lg"
                                onClick={() =>
                                  navigate(
                                    `/downloads?q=${encodeURIComponent(
                                      media?.original_title || title
                                    )}&media_id=${req.media_id}`
                                  )
                                }
                              >
                                <Search data-icon="inline-start" />
                                手动挑种
                              </Button>
                              <Button
                                size="icon-sm"
                                variant="ghost"
                                className="rounded-lg"
                                aria-label="删除请求"
                                title="删除该请求记录"
                                disabled={deleteMutation.isPending}
                                onClick={() => deleteMutation.mutate(req.id)}
                              >
                                <Trash2 />
                              </Button>
                            </div>
                          </TableCell>
                        </TableRow>
                      )
                    })}
                  </TableBody>
                </Table>
              </div>
            </>
          ) : (
            <Empty>
              <EmptyHeader>
                <EmptyTitle>暂无请求</EmptyTitle>
                <EmptyDescription>
                  在「发现影视」页点击任意海报即可发起请求并自动搜种下载。
                </EmptyDescription>
              </EmptyHeader>
            </Empty>
          )}
        </CardContent>
      </Card>
    </div>
  )
}
