import { useEffect, useState } from "react"
import { useQuery } from "@tanstack/react-query"
import { NavLink, Outlet } from "react-router-dom"
import {
  Activity,
  Compass,
  Download,
  Film,
  Inbox,
  Library,
  Moon,
  Settings,
  Sun,
} from "lucide-react"

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Separator } from "@/components/ui/separator"
import { api } from "@/lib/api"
import { cn } from "@/lib/utils"

const NAV_ITEMS = [
  { to: "/", label: "发现", icon: Compass, end: true },
  { to: "/requests", label: "请求", icon: Inbox, end: false },
  { to: "/downloads", label: "下载与搜种", icon: Download, end: false },
  { to: "/library", label: "媒体库与字幕", icon: Library, end: false },
  { to: "/tasks", label: "任务中心", icon: Activity, end: false },
  { to: "/settings", label: "设置", icon: Settings, end: false },
] as const

export function AppShell() {
  const [dark, setDark] = useState(true)
  const healthQuery = useQuery({
    queryKey: ["health"],
    queryFn: api.health,
    refetchInterval: 30_000,
    retry: 1,
  })

  useEffect(() => {
    document.documentElement.classList.toggle("dark", dark)
  }, [dark])

  return (
    <div className="flex min-h-screen bg-background text-foreground">
      <aside className="flex w-60 shrink-0 flex-col border-r border-border bg-sidebar text-sidebar-foreground">
        <div className="flex items-center gap-2.5 px-5 py-4">
          <div className="flex size-8 items-center justify-center rounded-lg bg-primary text-primary-foreground">
            <Film className="size-4" />
          </div>
          <div className="flex flex-col">
            <span className="text-sm font-semibold tracking-tight">Jellint</span>
            <span className="text-xs text-muted-foreground">All-in-One Media</span>
          </div>
        </div>

        <Separator />

        <nav className="flex flex-1 flex-col gap-1 p-3">
          {NAV_ITEMS.map(({ to, label, icon: Icon, end }) => (
            <NavLink
              key={to}
              to={to}
              end={end}
              className={({ isActive }) =>
                cn(
                  "flex items-center gap-2.5 rounded-lg px-3 py-2 text-sm font-medium transition-colors",
                  isActive
                    ? "bg-sidebar-accent text-sidebar-accent-foreground"
                    : "text-muted-foreground hover:bg-sidebar-accent/50 hover:text-foreground"
                )
              }
            >
              <Icon className="size-4" />
              <span>{label}</span>
            </NavLink>
          ))}
        </nav>

        <Separator />

        <div className="flex items-center justify-between gap-2 px-4 py-3">
          <Badge variant={healthQuery.isSuccess ? "secondary" : "destructive"}>
            {healthQuery.isSuccess
              ? `Rust v${healthQuery.data.version}`
              : "服务端未连接"}
          </Badge>
          <Button
            variant="ghost"
            size="icon-sm"
            onClick={() => setDark((prev) => !prev)}
            aria-label="切换明暗主题"
          >
            {dark ? <Sun /> : <Moon />}
          </Button>
        </div>
      </aside>

      <main className="flex min-w-0 flex-1 flex-col">
        <div className="mx-auto flex w-full max-w-7xl flex-1 flex-col gap-6 p-6">
          <Outlet />
        </div>
      </main>
    </div>
  )
}
