import { useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  CheckCircle2,
  FolderSync,
  RefreshCw,
  Search,
  Subtitles,
  Wand2,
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
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import {
  api,
  formatBytes,
  type MediaItem,
  type RenameMediaResponse,
} from "@/lib/api"

type LibraryFilter = "all" | "missing_sub" | "needs_rename" | "anime"

function subtitleBadge(status: string) {
  switch (status) {
    case "embedded":
      return <Badge variant="secondary">内封中字</Badge>
    case "external":
      return <Badge variant="secondary">外挂中字</Badge>
    case "llm":
      return <Badge variant="outline">LLM 双语</Badge>
    case "missing":
      return <Badge variant="destructive">缺中字</Badge>
    default:
      return <Badge variant="outline">未检测</Badge>
  }
}

export function LibraryPage() {
  const [activeTab, setActiveTab] = useState("media")
  const [filter, setFilter] = useState<LibraryFilter>("all")
  const [subInput, setSubInput] = useState("")
  const [subQuery, setSubQuery] = useState("")
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null)
  const [renameTarget, setRenameTarget] = useState<MediaItem | null>(null)
  const [renamePreview, setRenamePreview] = useState<RenameMediaResponse | null>(null)
  const queryClient = useQueryClient()

  const mediaQuery = useQuery({
    queryKey: ["media"],
    queryFn: api.listMedia,
  })
  const unmatchedQuery = useQuery({
    queryKey: ["unmatched"],
    queryFn: api.listUnmatched,
  })
  const subtitlesQuery = useQuery({
    queryKey: ["subtitle-search", subQuery],
    queryFn: () => api.searchSubtitles(subQuery),
    enabled: subQuery.trim().length > 0,
  })

  const syncMutation = useMutation({
    mutationFn: api.syncJellyfin,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      queryClient.invalidateQueries({ queryKey: ["discover"] })
      setBanner({
        ok: true,
        text: `已从 Jellyfin 同步 ${res.total_synced} 部作品（电影 ${res.movies} / 剧集 ${res.series}），其中缺中字 ${res.missing_subtitles} 部、建议规范命名 ${res.needs_rename} 部。`,
      })
    },
    onError: (err) => setBanner({ ok: false, text: `Jellyfin 同步失败：${err.message}` }),
  })

  const previewRenameMutation = useMutation({
    mutationFn: (item: MediaItem) => api.renameMedia(item.id, true),
    onSuccess: (res, item) => {
      setRenameTarget(item)
      setRenamePreview(res)
    },
    onError: (err) => setBanner({ ok: false, text: `生成重命名预览失败：${err.message}` }),
  })

  const applyRenameMutation = useMutation({
    mutationFn: (item: MediaItem) => api.renameMedia(item.id, false),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ["media"] })
      setRenameTarget(null)
      setRenamePreview(null)
      setBanner({ ok: true, text: res.message })
    },
    onError: (err) => setBanner({ ok: false, text: `重命名失败：${err.message}` }),
  })

  const allMedia = mediaQuery.data ?? []
  const missingSubCount = allMedia.filter((m) => m.subtitle_status === "missing").length
  const needsRenameCount = allMedia.filter(
    (m) => m.library_path && !m.naming_compliant
  ).length

  const filteredMedia = allMedia.filter((m) => {
    if (filter === "missing_sub") return m.subtitle_status === "missing"
    if (filter === "needs_rename") return Boolean(m.library_path) && !m.naming_compliant
    if (filter === "anime") return m.is_anime
    return true
  })

  function handleSubSearch(e: React.FormEvent) {
    e.preventDefault()
    setSubQuery(subInput)
  }

  function jumpToSubtitleSearch(title: string) {
    setSubInput(title)
    setSubQuery(title)
    setActiveTab("subtitles")
  }

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
        <div className="flex flex-col gap-1">
          <h1 className="text-2xl font-semibold tracking-tight">
            已有媒体库整理与增强
          </h1>
          <p className="text-sm text-muted-foreground">
            同步现有 Jellyfin 媒体库，自动体检中文字幕覆盖与 [tmdbid] 命名规范，支持预览后安全重命名与字幕补全。
          </p>
        </div>

        <Button
          disabled={syncMutation.isPending}
          onClick={() => syncMutation.mutate()}
        >
          <RefreshCw data-icon="inline-start" />
          {syncMutation.isPending ? "正在同步 Jellyfin..." : "从 Jellyfin 同步已有库"}
        </Button>
      </div>

      {banner && (
        <Alert variant={banner.ok ? "default" : "destructive"}>
          <CheckCircle2 className="size-4" />
          <AlertTitle>{banner.ok ? "同步 / 整理状态" : "操作失败"}</AlertTitle>
          <AlertDescription>{banner.text}</AlertDescription>
        </Alert>
      )}

      <div className="grid grid-cols-2 gap-4 md:grid-cols-4">
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>已追踪 / 已入库</CardDescription>
            <CardTitle className="text-2xl">{allMedia.length}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>缺中文字幕</CardDescription>
            <CardTitle className="text-2xl">{missingSubCount}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>建议规范命名</CardDescription>
            <CardTitle className="text-2xl">{needsRenameCount}</CardTitle>
          </CardHeader>
        </Card>
        <Card>
          <CardHeader className="pb-2">
            <CardDescription>待人工确认文件</CardDescription>
            <CardTitle className="text-2xl">
              {unmatchedQuery.data?.length ?? 0}
            </CardTitle>
          </CardHeader>
        </Card>
      </div>

      <Tabs value={activeTab} onValueChange={setActiveTab}>
        <TabsList>
          <TabsTrigger value="media">已有媒体库 ({allMedia.length})</TabsTrigger>
          <TabsTrigger value="unmatched">
            待人工确认 ({unmatchedQuery.data?.length ?? 0})
          </TabsTrigger>
          <TabsTrigger value="subtitles">内置字幕搜索</TabsTrigger>
        </TabsList>

        <TabsContent value="media" className="flex flex-col gap-4 pt-2">
          <div className="flex flex-wrap gap-2">
            {(
              [
                ["all", `全部 (${allMedia.length})`],
                ["missing_sub", `缺中文字幕 (${missingSubCount})`],
                ["needs_rename", `待规范命名 (${needsRenameCount})`],
                ["anime", "仅看日漫"],
              ] as const
            ).map(([key, label]) => (
              <Button
                key={key}
                size="sm"
                variant={filter === key ? "default" : "outline"}
                onClick={() => setFilter(key)}
              >
                {label}
              </Button>
            ))}
          </div>

          <Card>
            <CardHeader>
              <CardTitle>Jellyfin 媒体体检清单</CardTitle>
              <CardDescription>
                直接读取 Jellyfin 媒体流判断内封/外挂中字；点击「预览整理」先查看新旧路径，绝不盲改磁盘文件。
              </CardDescription>
            </CardHeader>
            <CardContent>
              {filteredMedia.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>片名与当前路径</TableHead>
                      <TableHead>分类</TableHead>
                      <TableHead>字幕体检</TableHead>
                      <TableHead>命名规范</TableHead>
                      <TableHead className="text-right">增强操作</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {filteredMedia.map((m) => (
                      <TableRow key={m.id}>
                        <TableCell className="max-w-sm">
                          <div className="flex flex-col gap-0.5">
                            <span className="truncate font-medium">
                              {m.title} {m.year ? `(${m.year})` : ""}
                            </span>
                            {m.library_path && (
                              <span className="truncate font-mono text-xs text-muted-foreground">
                                {m.library_path}
                              </span>
                            )}
                          </div>
                        </TableCell>
                        <TableCell>
                          <div className="flex gap-1">
                            <Badge variant="secondary">
                              {m.media_type === "movie" ? "电影" : "剧集"}
                            </Badge>
                            {m.is_anime && <Badge>日漫</Badge>}
                          </div>
                        </TableCell>
                        <TableCell>
                          <div className="flex flex-col gap-1">
                            <div>{subtitleBadge(m.subtitle_status)}</div>
                            {m.subtitle_summary && (
                              <span className="text-xs text-muted-foreground">
                                {m.subtitle_summary}
                              </span>
                            )}
                          </div>
                        </TableCell>
                        <TableCell>
                          {m.naming_compliant ? (
                            <Badge variant="secondary">已规范</Badge>
                          ) : m.library_path ? (
                            <Badge variant="outline">建议补充 tmdbid</Badge>
                          ) : (
                            <Badge variant="outline">未入库</Badge>
                          )}
                        </TableCell>
                        <TableCell className="text-right">
                          <div className="flex justify-end gap-1.5">
                            <Button
                              size="sm"
                              variant="outline"
                              onClick={() => jumpToSubtitleSearch(m.title)}
                            >
                              <Subtitles data-icon="inline-start" />
                              搜字幕
                            </Button>
                            {m.library_path && !m.naming_compliant && (
                              <Button
                                size="sm"
                                variant="secondary"
                                disabled={previewRenameMutation.isPending}
                                onClick={() => previewRenameMutation.mutate(m)}
                              >
                                <Wand2 data-icon="inline-start" />
                                预览整理
                              </Button>
                            )}
                          </div>
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>当前筛选下暂无媒体</EmptyTitle>
                    <EmptyDescription>
                      点击右上角「从 Jellyfin 同步已有库」一键导入你现有的电影、剧集与字幕状态。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="unmatched" className="pt-2">
          <Card>
            <CardHeader>
              <CardTitle>待人工确认队列</CardTitle>
              <CardDescription>
                当下载目录中的文件无法唯一确定集数时，不会盲目重命名，而是进入此队列等待确认。
              </CardDescription>
            </CardHeader>
            <CardContent>
              {unmatchedQuery.data && unmatchedQuery.data.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>源文件路径</TableHead>
                      <TableHead>体积</TableHead>
                      <TableHead>原因</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {unmatchedQuery.data.map((file) => (
                      <TableRow key={file.id}>
                        <TableCell className="max-w-lg truncate font-mono text-xs">
                          {file.source_path}
                        </TableCell>
                        <TableCell>{formatBytes(file.file_size)}</TableCell>
                        <TableCell className="text-muted-foreground">
                          {file.reason}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>没有待确认的文件</EmptyTitle>
                    <EmptyDescription>
                      所有已完成下载的文件均已自动匹配或暂未触发整理。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="subtitles" className="flex flex-col gap-4 pt-2">
          <form onSubmit={handleSubSearch} className="flex gap-2">
            <Input
              placeholder="输入片名搜索字幕（Assrt 等内置源）..."
              value={subInput}
              onChange={(e) => setSubInput(e.target.value)}
            />
            <Button type="submit" disabled={subtitlesQuery.isFetching}>
              <Search data-icon="inline-start" />
              搜字幕
            </Button>
          </form>

          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <Subtitles className="size-4" />
                字幕候选结果
              </CardTitle>
              <CardDescription>
                内置中文/日漫字幕源 + 内封 ASS 特效清洗 + OpenAI/Ollama 双语样式化 ASS 兜底翻译（.llm.&lt;lang&gt;.ass）。
              </CardDescription>
            </CardHeader>
            <CardContent>
              {subtitlesQuery.data && subtitlesQuery.data.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>文件名</TableHead>
                      <TableHead>来源</TableHead>
                      <TableHead>语言</TableHead>
                      <TableHead>评分</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {subtitlesQuery.data.map((sub) => (
                      <TableRow key={`${sub.provider}-${sub.id}`}>
                        <TableCell className="font-medium">{sub.filename}</TableCell>
                        <TableCell>
                          <Badge variant="secondary">{sub.provider}</Badge>
                        </TableCell>
                        <TableCell>{sub.language}</TableCell>
                        <TableCell>{sub.score}</TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>暂无字幕候选</EmptyTitle>
                    <EmptyDescription>
                      输入关键词搜索，或前往「设置 → 内置字幕 & LLM」配置 Assrt Token 与翻译模型。
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>
      </Tabs>

      <Dialog
        open={renameTarget !== null && renamePreview !== null}
        onOpenChange={(open) => {
          if (!open) {
            setRenameTarget(null)
            setRenamePreview(null)
          }
        }}
      >
        <DialogContent className="sm:max-w-2xl">
          {renameTarget && renamePreview && (
            <>
              <DialogHeader>
                <DialogTitle>安全命名整理预览：{renameTarget.title}</DialogTitle>
                <DialogDescription>{renamePreview.message}</DialogDescription>
              </DialogHeader>

              <div className="flex flex-col gap-3">
                {!renamePreview.source_exists && (
                  <Alert variant="destructive">
                    <AlertTitle>路径未在当前主机找到</AlertTitle>
                    <AlertDescription>
                      Jellyfin 报告的路径在当前机器上不可访问（可能是容器内路径与宿主机挂载路径不同）。挂载一致后即可直接一键执行重命名。
                    </AlertDescription>
                  </Alert>
                )}

                <div className="flex flex-col gap-2 rounded-lg border p-3">
                  {renamePreview.moves.map((mv, idx) => (
                    <div key={idx} className="flex flex-col gap-1 text-xs font-mono">
                      <span className="break-all text-muted-foreground">- {mv.from}</span>
                      <span className="break-all text-foreground">+ {mv.to}</span>
                    </div>
                  ))}
                </div>
              </div>

              <DialogFooter>
                <Button
                  variant="outline"
                  onClick={() => {
                    setRenameTarget(null)
                    setRenamePreview(null)
                  }}
                >
                  取消
                </Button>
                <Button
                  disabled={!renamePreview.source_exists || applyRenameMutation.isPending}
                  onClick={() => applyRenameMutation.mutate(renameTarget)}
                >
                  <FolderSync data-icon="inline-start" />
                  {applyRenameMutation.isPending ? "执行中..." : "确认执行重命名并刷新 Jellyfin"}
                </Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>
    </div>
  )
}
