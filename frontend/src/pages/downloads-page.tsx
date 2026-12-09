import { useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Download, RefreshCw, Search } from "lucide-react"
import { useSearchParams } from "react-router-dom"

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
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@/components/ui/empty"
import { Input } from "@/components/ui/input"
import { Progress } from "@/components/ui/progress"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { api, formatBytes, type ReleaseCandidate } from "@/lib/api"

export function DownloadsPage() {
  const [params] = useSearchParams()
  const initialQuery = params.get("q") ?? ""
  const [tab, setTab] = useState(initialQuery ? "search" : "active")
  const [queryInput, setQueryInput] = useState(initialQuery)
  const [submittedQuery, setSubmittedQuery] = useState(initialQuery)
  const [grabMessage, setGrabMessage] = useState<string | null>(null)
  const queryClient = useQueryClient()

  const downloadsQuery = useQuery({
    queryKey: ["downloads"],
    queryFn: api.listDownloads,
    refetchInterval: 10_000,
  })

  const releaseSearchQuery = useQuery({
    queryKey: ["release-search", submittedQuery],
    queryFn: () => api.searchReleases(submittedQuery),
    enabled: submittedQuery.trim().length > 0,
  })

  const grabMutation = useMutation({
    mutationFn: (c: ReleaseCandidate) =>
      api.grabRelease({
        download_url: c.download_url,
        raw_title: c.title,
        season_number: c.parsed.season ?? undefined,
        episode_number: c.parsed.episode ?? undefined,
      }),
    onSuccess: (_data, candidate) => {
      setGrabMessage(`已推送至 Transmission：${candidate.title}`)
      queryClient.invalidateQueries({ queryKey: ["downloads"] })
    },
    onError: (err) => {
      setGrabMessage(`推送失败：${err.message}`)
    },
  })

  function handleSearch(e: React.FormEvent) {
    e.preventDefault()
    setSubmittedQuery(queryInput)
  }

  return (
    <div className="flex flex-col gap-6">
      <div className="flex items-center justify-between gap-4">
        <div className="flex flex-col gap-1">
          <h1 className="text-2xl font-semibold tracking-tight">下载与聚合搜种</h1>
          <p className="text-sm text-muted-foreground">
            通过 Prowlarr / Jackett (Torznab) 与番剧 RSS 搜种打分，直接推送至 Transmission 并追踪硬链接入库。
          </p>
        </div>
        <Button variant="outline" onClick={() => downloadsQuery.refetch()}>
          <RefreshCw data-icon="inline-start" />
          刷新队列
        </Button>
      </div>

      {grabMessage && (
        <Alert>
          <AlertTitle>下载任务通知</AlertTitle>
          <AlertDescription>{grabMessage}</AlertDescription>
        </Alert>
      )}

      <Tabs value={tab} onValueChange={setTab}>
        <TabsList>
          <TabsTrigger value="active">
            Transmission 队列 ({downloadsQuery.data?.live_torrents.length ?? 0})
          </TabsTrigger>
          <TabsTrigger value="search">聚合搜种 (Torznab / RSS)</TabsTrigger>
        </TabsList>

        <TabsContent value="active" className="flex flex-col gap-4 pt-2">
          {downloadsQuery.data?.transmission_error && (
            <Alert variant="destructive">
              <AlertTitle>Transmission 连接异常</AlertTitle>
              <AlertDescription>
                {downloadsQuery.data.transmission_error}
              </AlertDescription>
            </Alert>
          )}
          <Card>
            <CardHeader>
              <CardTitle>Transmission 实时任务</CardTitle>
              <CardDescription>每 10 秒自动同步一次，完成后由后台引擎自动硬链接重命名。</CardDescription>
            </CardHeader>
            <CardContent>
              {downloadsQuery.data && downloadsQuery.data.live_torrents.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>名称</TableHead>
                      <TableHead>状态</TableHead>
                      <TableHead>进度</TableHead>
                      <TableHead>体积</TableHead>
                      <TableHead>下载速度</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {downloadsQuery.data.live_torrents.map((t) => (
                      <TableRow key={t.hash}>
                        <TableCell className="max-w-md truncate font-medium">
                          {t.name}
                        </TableCell>
                        <TableCell>
                          <Badge variant="secondary">{t.status}</Badge>
                        </TableCell>
                        <TableCell className="w-44">
                          <div className="flex items-center gap-2">
                            <Progress value={Math.round(t.percent_done * 100)} />
                            <span className="text-xs text-muted-foreground">
                              {Math.round(t.percent_done * 100)}%
                            </span>
                          </div>
                        </TableCell>
                        <TableCell>{formatBytes(t.total_size)}</TableCell>
                        <TableCell className="text-muted-foreground">
                          {formatBytes(t.rate_download)}/s
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>当前无活跃种子</EmptyTitle>
                    <EmptyDescription>
                      确认设置页已配置 Transmission RPC 地址，或切换到「聚合搜种」推送新任务。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="search" className="flex flex-col gap-4 pt-2">
          <form onSubmit={handleSearch} className="flex gap-2">
            <Input
              placeholder="输入片名、番剧名或关键词（如 Frieren / 芙莉莲 / Dune 2024）..."
              value={queryInput}
              onChange={(e) => setQueryInput(e.target.value)}
            />
            <Button type="submit" disabled={releaseSearchQuery.isFetching}>
              <Search data-icon="inline-start" />
              {releaseSearchQuery.isFetching ? "搜索中..." : "搜种"}
            </Button>
          </form>

          <Card>
            <CardHeader>
              <CardTitle>搜索结果（按规则自动打分排序）</CardTitle>
              <CardDescription>
                自动识别分辨率、编码、字幕组、语言标签与集数。
              </CardDescription>
            </CardHeader>
            <CardContent>
              {releaseSearchQuery.data && releaseSearchQuery.data.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>分数</TableHead>
                      <TableHead>标题与解析标签</TableHead>
                      <TableHead>来源</TableHead>
                      <TableHead>体积 / 做种</TableHead>
                      <TableHead className="text-right">操作</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {releaseSearchQuery.data.map((item, idx) => (
                      <TableRow key={`${item.indexer_id}-${idx}`}>
                        <TableCell>
                          <Badge variant={item.score >= 50 ? "default" : "secondary"}>
                            {item.score}
                          </Badge>
                        </TableCell>
                        <TableCell className="max-w-xl">
                          <div className="flex flex-col gap-1">
                            <span className="truncate font-medium">{item.title}</span>
                            <div className="flex flex-wrap gap-1">
                              {item.parsed.release_group && (
                                <Badge variant="outline">{item.parsed.release_group}</Badge>
                              )}
                              {item.parsed.resolution && (
                                <Badge variant="secondary">{item.parsed.resolution}</Badge>
                              )}
                              {item.parsed.video_codec && (
                                <Badge variant="secondary">{item.parsed.video_codec}</Badge>
                              )}
                              {item.parsed.episode !== null && (
                                <Badge variant="secondary">
                                  {item.parsed.season !== null
                                    ? `S${String(item.parsed.season).padStart(2, "0")}E${String(item.parsed.episode).padStart(2, "0")}`
                                    : `EP${String(item.parsed.episode).padStart(2, "0")}`}
                                </Badge>
                              )}
                              {item.parsed.languages.map((lang) => (
                                <Badge key={lang} variant="outline">
                                  {lang}
                                </Badge>
                              ))}
                            </div>
                          </div>
                        </TableCell>
                        <TableCell>{item.indexer_name}</TableCell>
                        <TableCell className="text-muted-foreground">
                          {formatBytes(item.size_bytes)} · S:{item.seeders ?? "-"}
                        </TableCell>
                        <TableCell className="text-right">
                          <Button
                            size="sm"
                            disabled={grabMutation.isPending}
                            onClick={() => grabMutation.mutate(item)}
                          >
                            <Download data-icon="inline-start" />
                            下载
                          </Button>
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>暂无搜索结果</EmptyTitle>
                    <EmptyDescription>
                      请先在「设置 → 索引源」中添加 Prowlarr / Jackett Torznab 或番剧 RSS 源。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>
      </Tabs>
    </div>
  )
}
