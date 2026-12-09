import { useQuery } from "@tanstack/react-query"

import { Badge } from "@/components/ui/badge"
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

export function RequestsPage() {
  const requestsQuery = useQuery({
    queryKey: ["requests"],
    queryFn: api.listRequests,
  })
  const mediaQuery = useQuery({
    queryKey: ["media"],
    queryFn: api.listMedia,
  })

  const mediaById = new Map((mediaQuery.data ?? []).map((m) => [m.id, m]))

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-1">
        <h1 className="text-2xl font-semibold tracking-tight">请求与追更</h1>
        <p className="text-sm text-muted-foreground">
          查看用户发起的影视与番剧请求状态。
        </p>
      </div>

      <Card>
        <CardHeader>
          <CardTitle>请求列表</CardTitle>
          <CardDescription>
            共 {requestsQuery.data?.length ?? 0} 条记录
          </CardDescription>
        </CardHeader>
        <CardContent>
          {requestsQuery.data && requestsQuery.data.length > 0 ? (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>片名</TableHead>
                  <TableHead>类型</TableHead>
                  <TableHead>请求人</TableHead>
                  <TableHead>范围</TableHead>
                  <TableHead>状态</TableHead>
                  <TableHead>时间</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {requestsQuery.data.map((req) => {
                  const media = mediaById.get(req.media_id)
                  return (
                    <TableRow key={req.id}>
                      <TableCell className="font-medium">
                        {media?.title ?? `Media #${req.media_id}`}
                      </TableCell>
                      <TableCell>
                        <div className="flex gap-1">
                          <Badge variant="secondary">
                            {media?.media_type === "movie" ? "电影" : "剧集"}
                          </Badge>
                          {media?.is_anime && <Badge>日漫</Badge>}
                        </div>
                      </TableCell>
                      <TableCell>{req.requested_by}</TableCell>
                      <TableCell>{req.scope}</TableCell>
                      <TableCell>
                        <Badge variant="outline">{req.status}</Badge>
                      </TableCell>
                      <TableCell className="text-muted-foreground">
                        {req.created_at}
                      </TableCell>
                    </TableRow>
                  )
                })}
              </TableBody>
            </Table>
          ) : (
            <Empty>
              <EmptyHeader>
                <EmptyTitle>暂无请求</EmptyTitle>
                <EmptyDescription>在「发现」页点击任意海报即可发起请求或订阅追更。</EmptyDescription>
              </EmptyHeader>
            </Empty>
          )}
        </CardContent>
      </Card>
    </div>
  )
}
