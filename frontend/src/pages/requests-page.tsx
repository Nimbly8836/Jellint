import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { RefreshCw, Search } from "lucide-react"
import { useNavigate } from "react-router-dom"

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
    },
  })

  const mediaById = new Map((mediaQuery.data ?? []).map((m) => [m.id, m]))
  const requests = requestsQuery.data ?? []

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
        <div className="flex flex-col gap-1">
          <h1 className="text-xl font-semibold tracking-tight sm:text-2xl">
            请求与自动搜种
          </h1>
          <p className="text-sm text-muted-foreground">
            发起请求后会自动向 Prowlarr / Jackett / RSS 搜种并推给 Transmission；无可用种子或失败会清晰标出原因。
          </p>
        </div>

        <Button
          className="w-full sm:w-auto"
          variant="outline"
          onClick={() => requestsQuery.refetch()}
        >
          <RefreshCw data-icon="inline-start" />
          刷新状态
        </Button>
      </div>

      <Card>
        <CardHeader>
          <CardTitle>请求列表 ({requests.length})</CardTitle>
          <CardDescription>
            自动搜种不到时，可直接点「手动挑种」换关键词挑选资源。
          </CardDescription>
        </CardHeader>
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
                      className="flex flex-col gap-2 rounded-lg border p-3"
                    >
                      <div className="flex items-start justify-between gap-2">
                        <span className="text-sm font-medium">{title}</span>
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
                          onClick={() =>
                            navigate(
                              `/downloads?q=${encodeURIComponent(
                                media?.original_title || title
                              )}`
                            )
                          }
                        >
                          <Search data-icon="inline-start" />
                          手动挑种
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
                          <TableCell className="font-medium">{title}</TableCell>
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
                                onClick={() =>
                                  navigate(
                                    `/downloads?q=${encodeURIComponent(
                                      media?.original_title || title
                                    )}`
                                  )
                                }
                              >
                                <Search data-icon="inline-start" />
                                手动挑种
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
                  在「发现」页点击任意海报即可发起请求并自动搜种下载。
                </EmptyDescription>
              </EmptyHeader>
            </Empty>
          )}
        </CardContent>
      </Card>
    </div>
  )
}
