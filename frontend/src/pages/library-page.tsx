import { useState } from "react"
import { useQuery } from "@tanstack/react-query"
import { Search, Subtitles } from "lucide-react"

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

export function LibraryPage() {
  const [subInput, setSubInput] = useState("")
  const [subQuery, setSubQuery] = useState("")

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

  function handleSubSearch(e: React.FormEvent) {
    e.preventDefault()
    setSubQuery(subInput)
  }

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-1">
        <h1 className="text-2xl font-semibold tracking-tight">媒体库、整理与内置字幕</h1>
        <p className="text-sm text-muted-foreground">
          管理硬链接入库记录、待人工确认文件，以及内置中文/日漫字幕搜索与 LLM 双语 ASS 翻译。
        </p>
      </div>

      <Tabs defaultValue="media">
        <TabsList>
          <TabsTrigger value="media">追踪媒体 ({mediaQuery.data?.length ?? 0})</TabsTrigger>
          <TabsTrigger value="unmatched">
            待人工确认 ({unmatchedQuery.data?.length ?? 0})
          </TabsTrigger>
          <TabsTrigger value="subtitles">内置字幕搜索</TabsTrigger>
        </TabsList>

        <TabsContent value="media" className="pt-2">
          <Card>
            <CardHeader>
              <CardTitle>已追踪影视与番剧</CardTitle>
              <CardDescription>
                日漫剧集支持每季独立设置 episode_offset（解决绝对集数偏移）和专属 RSS 源。
              </CardDescription>
            </CardHeader>
            <CardContent>
              {mediaQuery.data && mediaQuery.data.length > 0 ? (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>片名</TableHead>
                      <TableHead>分类</TableHead>
                      <TableHead>年份</TableHead>
                      <TableHead>状态</TableHead>
                      <TableHead>TMDB</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {mediaQuery.data.map((m) => (
                      <TableRow key={m.id}>
                        <TableCell className="font-medium">{m.title}</TableCell>
                        <TableCell>
                          <div className="flex gap-1">
                            <Badge variant="secondary">
                              {m.media_type === "movie" ? "电影" : "剧集"}
                            </Badge>
                            {m.is_anime && <Badge>日漫</Badge>}
                          </div>
                        </TableCell>
                        <TableCell>{m.year ?? "-"}</TableCell>
                        <TableCell>
                          <Badge variant="outline">{m.status}</Badge>
                        </TableCell>
                        <TableCell className="text-muted-foreground">
                          #{m.tmdb_id}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>媒体库暂无追踪条目</EmptyTitle>
                    <EmptyDescription>在「发现」页发起请求后会自动出现在这里。</EmptyDescription>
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
                        <TableCell className="text-muted-foreground">{file.reason}</TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>没有待确认的文件</EmptyTitle>
                    <EmptyDescription>所有已完成下载的文件均已自动匹配或暂未触发整理。</EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="subtitles" className="flex flex-col gap-4 pt-2">
          <form onSubmit={handleSubSearch} className="flex gap-2">
            <Input
              placeholder="输入片名测试内置字幕搜索（需在设置页配置 Assrt Token）..."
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
                内置支持中文/日漫字幕源、内封 ASS 特效清洗与 OpenAI/Ollama 双语样式化 ASS 兜底翻译（.llm.&lt;lang&gt;.ass）。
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
                      输入关键词搜索，或前往「设置 → 内置字幕 & LLM」配置字幕源与翻译模型。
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
