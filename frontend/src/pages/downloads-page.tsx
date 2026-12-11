import { useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  CheckCircle2,
  Download,
  FolderSync,
  HardDrive,
  RefreshCw,
  Search,
  Server,
} from "lucide-react"
import { useSearchParams } from "react-router-dom"

import { BentoCardHeader, KpiStrip, PageHeader } from "@/components/page-chrome"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent } from "@/components/ui/card"
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@/components/ui/empty"
import { Input } from "@/components/ui/input"
import { Progress } from "@/components/ui/progress"
import { Switch } from "@/components/ui/switch"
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
  const linkedMediaIdParam = params.get("media_id")
  const linkedMediaId = linkedMediaIdParam ? Number(linkedMediaIdParam) || undefined : undefined
  const [tab, setTab] = useState(initialQuery ? "search" : "active")
  const [queryInput, setQueryInput] = useState(initialQuery)
  const [submittedQuery, setSubmittedQuery] = useState(initialQuery)
  const [showExternal, setShowExternal] = useState(false)
  const [grabMessage, setGrabMessage] = useState<{ ok: boolean; text: string } | null>(null)
  const [organizingId, setOrganizingId] = useState<number | null>(null)
  const queryClient = useQueryClient()

  const downloadsQuery = useQuery({
    queryKey: ["downloads"],
    queryFn: api.listDownloads,
    refetchInterval: 10_000,
  })

  const liveByHash = useMemo(
    () =>
      new Map(
        (downloadsQuery.data?.live_torrents ?? []).map((t) => [
          t.hash.toLowerCase(),
          t,
        ])
      ),
    [downloadsQuery.data?.live_torrents]
  )
  const jellintTasks = downloadsQuery.data?.tasks ?? []
  const liveTorrents = downloadsQuery.data?.live_torrents ?? []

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
        media_id: linkedMediaId,
        season_number: c.parsed.season ?? undefined,
        episode_number: c.parsed.episode ?? undefined,
      }),
    onSuccess: (_data, candidate) => {
      setGrabMessage({ ok: true, text: `已推送至 Transmission：${candidate.title}` })
      queryClient.invalidateQueries({ queryKey: ["downloads"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
    },
    onError: (err) => {
      setGrabMessage({ ok: false, text: `推送失败：${err.message}` })
    },
  })

  const retryOrganizeMutation = useMutation({
    mutationFn: (id: number) => {
      setOrganizingId(id)
      return api.retryOrganizeDownload(id)
    },
    onSuccess: (res) => {
      setGrabMessage({ ok: res.ok, text: res.message })
      queryClient.invalidateQueries({ queryKey: ["downloads"] })
      queryClient.invalidateQueries({ queryKey: ["requests"] })
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["tasks"] })
      queryClient.invalidateQueries({ queryKey: ["dashboard-stats"] })
    },
    onError: (err) => {
      setGrabMessage({ ok: false, text: `整理入库失败：${err.message}` })
    },
    onSettled: () => setOrganizingId(null),
  })

  function handleSearch(e: React.FormEvent) {
    e.preventDefault()
    setSubmittedQuery(queryInput)
  }

  const kpis = useMemo(() => {
    const organized = jellintTasks.filter((t) => t.state === "organized").length
    const totalDownRate = liveTorrents.reduce((acc, t) => acc + t.rate_download, 0)
    return [
      {
        label: "Jellint 下载",
        value: String(jellintTasks.length),
        icon: Download,
        tone: "bg-chart-1/15 text-chart-1",
      },
      {
        label: "已硬链入库",
        value: String(organized),
        icon: CheckCircle2,
        tone: "bg-success/15 text-success",
      },
      {
        label: "Transmission 种子",
        value: String(liveTorrents.length),
        icon: Server,
        tone: "bg-chart-6/15 text-chart-6",
      },
      {
        label: "当前总下载速率",
        value: `${formatBytes(totalDownRate)}/s`,
        icon: HardDrive,
        tone: "bg-chart-5/15 text-chart-5",
      },
    ]
  }, [jellintTasks, liveTorrents])

  return (
    <Tabs value={tab} onValueChange={setTab} className="flex flex-col gap-5">
      <PageHeader
        icon={Download}
        iconTone="bg-chart-5/15 text-chart-5 ring-chart-5/30"
        eyebrow="资源获取"
        title="下载与聚合搜种"
        description="通过 Prowlarr / Jackett (Torznab) 与番剧 RSS 搜种打分，直接推送至 Transmission 并追踪零空间硬链接入库。"
        inlineSlot={
          <TabsList>
            <TabsTrigger value="active">
              我的下载 ({jellintTasks.length})
            </TabsTrigger>
            <TabsTrigger value="search">聚合搜种</TabsTrigger>
          </TabsList>
        }
        actions={
          <Button
            size="sm"
            variant="outline"
            className="rounded-xl bg-card/80 backdrop-blur-sm"
            onClick={() => downloadsQuery.refetch()}
          >
            <RefreshCw data-icon="inline-start" />
            刷新队列
          </Button>
        }
      />

      {grabMessage && (
        <Alert variant={grabMessage.ok ? "default" : "destructive"} className="rounded-2xl">
          <AlertTitle>{grabMessage.ok ? "下载任务通知" : "操作提示"}</AlertTitle>
          <AlertDescription>{grabMessage.text}</AlertDescription>
        </Alert>
      )}

      <KpiStrip items={kpis} />

      <TabsContent value="active" className="mt-0 flex flex-col gap-4">
        {downloadsQuery.data?.transmission_error && (
          <Alert variant="destructive" className="rounded-2xl">
            <AlertTitle>Transmission 连接异常</AlertTitle>
            <AlertDescription>
              {downloadsQuery.data.transmission_error}
            </AlertDescription>
          </Alert>
        )}

        <Card>
          <BentoCardHeader
            icon={Download}
            iconTone="bg-chart-1/15 text-chart-1"
            title={`Jellint 发起的下载任务 (${jellintTasks.length})`}
            description="默认仅显示在这里请求/推送的任务，完成后自动硬链接重命名入库。"
            action={
              <div className="flex items-center gap-2 text-xs text-muted-foreground">
                <span>显示外部种子 ({liveTorrents.length})</span>
                <Switch checked={showExternal} onCheckedChange={setShowExternal} />
              </div>
            }
          />
          <CardContent>
            {jellintTasks.length > 0 ? (
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>名称与路径</TableHead>
                    <TableHead>状态</TableHead>
                    <TableHead>进度</TableHead>
                    <TableHead>体积 / 速度</TableHead>
                    <TableHead className="text-right">操作</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {jellintTasks.map((dt) => {
                    const live = liveByHash.get(dt.torrent_hash.toLowerCase())
                    const pct = Math.round(
                      (live ? live.percent_done : dt.progress) * 100
                    )
                    const stateLabel =
                      dt.state === "organized"
                        ? "已入库"
                        : dt.state === "needs_review"
                          ? "待核查"
                          : dt.state === "downloading"
                            ? "下载中"
                            : dt.state === "completed"
                              ? "已下完"
                              : dt.state
                    const stateVariant =
                      dt.state === "organized"
                        ? "default"
                        : dt.state === "needs_review"
                          ? "destructive"
                          : "outline"
                    const canOrganize =
                      dt.state !== "organized" && (live ? live.is_finished : pct >= 100)
                    return (
                      <TableRow key={dt.id}>
                        <TableCell className="max-w-md">
                          <div className="flex flex-col gap-1">
                            <span className="truncate font-medium">{dt.raw_title}</span>
                            {live?.download_dir && (
                              <span className="truncate font-mono text-[11px] text-muted-foreground">
                                {live.download_dir}
                              </span>
                            )}
                            {dt.error_message && (
                              <span className="whitespace-normal break-all text-xs text-destructive">
                                {dt.error_message}
                              </span>
                            )}
                          </div>
                        </TableCell>
                        <TableCell>
                          <div className="flex flex-wrap gap-1">
                            <Badge variant={stateVariant}>{stateLabel}</Badge>
                            {live && <Badge variant="secondary">{live.status}</Badge>}
                          </div>
                        </TableCell>
                        <TableCell className="w-40">
                          <div className="flex items-center gap-2">
                            <Progress value={pct} />
                            <span className="text-xs text-muted-foreground tabular-nums">
                              {pct}%
                            </span>
                          </div>
                        </TableCell>
                        <TableCell className="text-muted-foreground tabular-nums">
                          {live
                            ? `${formatBytes(live.total_size)} · ${formatBytes(live.rate_download)}/s`
                            : "-"}
                        </TableCell>
                        <TableCell className="text-right">
                          {canOrganize && (
                            <Button
                              size="sm"
                              variant="secondary"
                              className="rounded-lg"
                              disabled={retryOrganizeMutation.isPending}
                              onClick={() => retryOrganizeMutation.mutate(dt.id)}
                            >
                              <FolderSync data-icon="inline-start" />
                              {organizingId === dt.id ? "整理中..." : "重新整理入库"}
                            </Button>
                          )}
                        </TableCell>
                      </TableRow>
                    )
                  })}
                </TableBody>
              </Table>
            ) : (
              <Empty>
                <EmptyHeader>
                  <EmptyTitle>暂无通过 Jellint 发起的下载任务</EmptyTitle>
                  <EmptyDescription>
                    切换到「聚合搜种」推送新任务；如需查看 Transmission 原有做种，可打开右上角开关。
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )}
          </CardContent>
        </Card>

        {showExternal && liveTorrents.length > 0 && (
          <Card>
            <BentoCardHeader
              icon={Server}
              iconTone="bg-chart-6/15 text-chart-6"
              title={`Transmission 全部外部种子 (${liveTorrents.length})`}
              description="包含非 Jellint 发起的原有保种任务。"
            />
            <CardContent>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>名称</TableHead>
                    <TableHead>状态</TableHead>
                    <TableHead>进度</TableHead>
                    <TableHead>体积</TableHead>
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
                          <span className="text-xs text-muted-foreground tabular-nums">
                            {Math.round(t.percent_done * 100)}%
                          </span>
                        </div>
                      </TableCell>
                      <TableCell className="tabular-nums">
                        {formatBytes(t.total_size)}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </CardContent>
          </Card>
        )}
      </TabsContent>

      <TabsContent value="search" className="mt-0 flex flex-col gap-4">
        <form onSubmit={handleSearch} className="flex gap-2">
          <Input
            placeholder="输入片名、番剧名或关键词（如 Frieren / 芙莉莲 / Dune 2024）..."
            value={queryInput}
            onChange={(e) => setQueryInput(e.target.value)}
            className="rounded-xl bg-card/85"
          />
          <Button
            type="submit"
            disabled={releaseSearchQuery.isFetching}
            className="rounded-xl px-4"
          >
            <Search data-icon="inline-start" />
            {releaseSearchQuery.isFetching ? "搜索中..." : "搜种"}
          </Button>
        </form>

        <Card>
          <BentoCardHeader
            icon={Search}
            iconTone="bg-chart-3/15 text-chart-3"
            title="搜索结果（按规则自动打分排序）"
            description="自动识别分辨率、编码、字幕组、语言标签与集数。"
          />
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
                        <Badge
                          variant={item.score >= 50 ? "default" : "secondary"}
                          className="tabular-nums"
                        >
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
                      <TableCell className="text-muted-foreground tabular-nums">
                        {formatBytes(item.size_bytes)} · S:{item.seeders ?? "-"}
                      </TableCell>
                      <TableCell className="text-right">
                        <Button
                          size="sm"
                          className="rounded-lg"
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
  )
}
