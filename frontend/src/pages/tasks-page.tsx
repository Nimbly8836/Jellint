import { useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  Activity,
  Download,
  RefreshCw,
  Subtitles,
  Trash2,
} from "lucide-react"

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
import { api, formatBytes } from "@/lib/api"

type JobKindFilter = "all" | "subtitle" | "download" | "organize" | "sync"

function jobKindLabel(kind: string) {
  switch (kind) {
    case "subtitle":
      return <Badge variant="secondary">字幕</Badge>
    case "download":
      return <Badge variant="secondary">下载</Badge>
    case "organize":
      return <Badge variant="secondary">整理</Badge>
    case "sync":
      return <Badge variant="outline">同步</Badge>
    default:
      return <Badge variant="outline">{kind}</Badge>
  }
}

function jobStatusBadge(status: string) {
  switch (status) {
    case "running":
      return <Badge variant="default">进行中</Badge>
    case "completed":
      return <Badge variant="secondary">已完成</Badge>
    case "failed":
      return <Badge variant="destructive">失败</Badge>
    default:
      return <Badge variant="outline">{status}</Badge>
  }
}

export function TasksPage() {
  const [kindFilter, setKindFilter] = useState<JobKindFilter>("all")
  const [notice, setNotice] = useState<{ ok: boolean; text: string } | null>(null)
  const queryClient = useQueryClient()

  const tasksQuery = useQuery({
    queryKey: ["tasks"],
    queryFn: api.getTasks,
    refetchInterval: 5_000,
  })

  const clearMutation = useMutation({
    mutationFn: api.clearFinishedJobs,
    onSuccess: (count) => {
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      setNotice({ ok: true, text: `已清理 ${count} 条已完成/失败的任务历史记录。` })
    },
  })

  const autoGrabMutation = useMutation({
    mutationFn: () => api.autoGrabSubtitles({ limit: 15 }),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      setNotice({
        ok: res.failed === 0,
        text: `自动抓字幕完成（阈值 ≥${res.min_score} 分）：下载 ${res.downloaded} / 跳过 ${res.skipped} / 失败 ${res.failed}`,
      })
    },
    onError: (err) => setNotice({ ok: false, text: `自动抓字幕失败：${err.message}` }),
  })

  const data = tasksQuery.data
  const liveTorrents = data?.live_torrents ?? []
  const downloadTasks = data?.download_tasks ?? []
  const jobs = data?.jobs ?? []

  const subtitleJobs = jobs.filter((j) => j.kind === "subtitle")
  const runningJobs = jobs.filter((j) => j.status === "running")
  const filteredJobs =
    kindFilter === "all" ? jobs : jobs.filter((j) => j.kind === kindFilter)

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
        <div className="flex flex-col gap-1">
          <h1 className="text-2xl font-semibold tracking-tight">任务中心</h1>
          <p className="text-sm text-muted-foreground">
            统一监控 Transmission 实时下载、Jellint 下载追踪、字幕自动抓取 / LLM 翻译及媒体整理任务（每 5 秒自动刷新）。
          </p>
        </div>

        <div className="flex flex-wrap gap-2">
          <Button
            variant="outline"
            disabled={autoGrabMutation.isPending}
            onClick={() => autoGrabMutation.mutate()}
          >
            <Subtitles data-icon="inline-start" />
            {autoGrabMutation.isPending ? "抓取中..." : "立即执行自动抓字幕"}
          </Button>
          <Button
            variant="outline"
            disabled={clearMutation.isPending || jobs.length === 0}
            onClick={() => clearMutation.mutate()}
          >
            <Trash2 data-icon="inline-start" />
            清理历史
          </Button>
          <Button variant="secondary" onClick={() => tasksQuery.refetch()}>
            <RefreshCw data-icon="inline-start" />
            刷新
          </Button>
        </div>
      </div>

      {notice && (
        <Alert variant={notice.ok ? "default" : "destructive"}>
          <Activity className="size-4" />
          <AlertTitle>{notice.ok ? "任务提示" : "执行失败"}</AlertTitle>
          <AlertDescription>{notice.text}</AlertDescription>
        </Alert>
      )}

      {data?.transmission_error && (
        <Alert variant="destructive">
          <AlertTitle>Transmission 队列拉取异常</AlertTitle>
          <AlertDescription>
            {data.transmission_error} — 请到「设置 → Transmission」检查地址、账号和密码是否已保存。
          </AlertDescription>
        </Alert>
      )}

      <div className="grid grid-cols-2 gap-4 md:grid-cols-4">
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>Transmission 活跃种子</CardDescription>
            <CardTitle className="text-2xl">{liveTorrents.length}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>下载追踪记录</CardDescription>
            <CardTitle className="text-2xl">{downloadTasks.length}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>字幕任务记录</CardDescription>
            <CardTitle className="text-2xl">{subtitleJobs.length}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>当前运行中任务</CardDescription>
            <CardTitle className="text-2xl">{runningJobs.length}</CardTitle>
          </CardHeader>
        </Card>
      </div>

      <Tabs defaultValue="all">
        <TabsList>
          <TabsTrigger value="all">全部任务流 ({jobs.length})</TabsTrigger>
          <TabsTrigger value="downloads">
            下载任务 ({liveTorrents.length} / {downloadTasks.length})
          </TabsTrigger>
          <TabsTrigger value="subtitles">
            字幕任务 ({subtitleJobs.length})
          </TabsTrigger>
        </TabsList>

        <TabsContent value="all" className="flex flex-col gap-4 pt-2">
          <div className="flex flex-wrap gap-1.5">
            {(
              [
                ["all", `全部 (${jobs.length})`],
                ["subtitle", `字幕 (${subtitleJobs.length})`],
                ["download", "下载"],
                ["organize", "整理"],
                ["sync", "同步"],
              ] as const
            ).map(([k, label]) => (
              <Button
                key={k}
                size="sm"
                variant={kindFilter === k ? "default" : "outline"}
                onClick={() => setKindFilter(k)}
              >
                {label}
              </Button>
            ))}
          </div>

          <Card>
            <CardHeader>
              <CardTitle>近期任务执行日志</CardTitle>
              <CardDescription>
                记录最近 100 条字幕抓取/翻译、下载推送、批量整理和 Jellyfin 同步任务。
              </CardDescription>
            </CardHeader>
            <CardContent>
              {filteredJobs.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>类型</TableHead>
                      <TableHead>任务名称</TableHead>
                      <TableHead>状态</TableHead>
                      <TableHead>详情 / 报错</TableHead>
                      <TableHead>更新时间</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {filteredJobs.map((job) => (
                      <TableRow key={job.id}>
                        <TableCell>{jobKindLabel(job.kind)}</TableCell>
                        <TableCell className="max-w-xs truncate font-medium">
                          {job.title}
                        </TableCell>
                        <TableCell>{jobStatusBadge(job.status)}</TableCell>
                        <TableCell className="max-w-md break-all text-xs text-muted-foreground">
                          {job.error_message || job.summary || "-"}
                        </TableCell>
                        <TableCell className="whitespace-nowrap text-xs text-muted-foreground">
                          {job.updated_at}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>暂无任务记录</EmptyTitle>
                    <EmptyDescription>
                      触发一次同步、字幕抓取、整理重命名或推种后，状态与日志会实时出现在这里。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="downloads" className="flex flex-col gap-4 pt-2">
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <Download className="size-4" />
                Transmission 实时种子 ({liveTorrents.length})
              </CardTitle>
              <CardDescription>直接从 Transmission RPC 读取的实时进度与速率。</CardDescription>
            </CardHeader>
            <CardContent>
              {liveTorrents.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>名称</TableHead>
                      <TableHead>状态</TableHead>
                      <TableHead>进度</TableHead>
                      <TableHead>大小</TableHead>
                      <TableHead>下载 / 上传</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {liveTorrents.map((t) => (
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
                        <TableCell className="text-xs text-muted-foreground">
                          ↓ {formatBytes(t.rate_download)}/s · ↑ {formatBytes(t.rate_upload)}/s
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>Transmission 中暂无种子</EmptyTitle>
                    <EmptyDescription>
                      在「下载与搜种」推送新任务，或检查上方 Transmission 连接状态。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>

          <Card>
            <CardHeader>
              <CardTitle>Jellint 哈希绑定追踪 ({downloadTasks.length})</CardTitle>
              <CardDescription>
                由 Jellint 推送的下载任务会记录 torrent_hash 与目标媒体的绑定，完成后自动硬链接入库。
              </CardDescription>
            </CardHeader>
            <CardContent>
              {downloadTasks.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>任务名称</TableHead>
                      <TableHead>状态</TableHead>
                      <TableHead>进度</TableHead>
                      <TableHead>Hash</TableHead>
                      <TableHead>错误信息</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {downloadTasks.map((dt) => (
                      <TableRow key={dt.id}>
                        <TableCell className="max-w-md truncate font-medium">
                          {dt.raw_title}
                        </TableCell>
                        <TableCell>
                          <Badge variant="outline">{dt.state}</Badge>
                        </TableCell>
                        <TableCell>{Math.round(dt.progress * 100)}%</TableCell>
                        <TableCell className="font-mono text-xs text-muted-foreground">
                          {dt.torrent_hash.slice(0, 10)}
                        </TableCell>
                        <TableCell className="text-xs text-muted-foreground">
                          {dt.error_message || "-"}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>暂无 Jellint 推送记录</EmptyTitle>
                    <EmptyDescription>
                      通过「下载与搜种」一键推送给 Transmission 的任务会在这里持久追踪。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="subtitles" className="pt-2">
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <Subtitles className="size-4" />
                字幕抓取与 LLM 翻译任务 ({subtitleJobs.length})
              </CardTitle>
              <CardDescription>
                包含手动下载字幕、定时/一键自动抓取（按分数阈值）以及内置 LLM 双语 ASS 翻译记录。
              </CardDescription>
            </CardHeader>
            <CardContent>
              {subtitleJobs.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>任务名称</TableHead>
                      <TableHead>状态</TableHead>
                      <TableHead>结果 / 保存路径</TableHead>
                      <TableHead>时间</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {subtitleJobs.map((job) => (
                      <TableRow key={job.id}>
                        <TableCell className="font-medium">{job.title}</TableCell>
                        <TableCell>{jobStatusBadge(job.status)}</TableCell>
                        <TableCell className="max-w-md break-all font-mono text-xs text-muted-foreground">
                          {job.error_message || job.summary || "-"}
                        </TableCell>
                        <TableCell className="whitespace-nowrap text-xs text-muted-foreground">
                          {job.updated_at}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>暂无字幕任务记录</EmptyTitle>
                    <EmptyDescription>
                      点击右上角「立即执行自动抓字幕」，或在「媒体库与字幕」中下载/翻译字幕即可查看记录。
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
