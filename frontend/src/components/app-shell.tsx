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
  { to: "/", label: "发现", shortLabel: "发现", icon: Compass, end: true },
  { to: "/requests", label: "请求", shortLabel: "请求", icon: Inbox, end: false },
  { to: "/downloads", label: "下载与搜种", shortLabel: "下载", icon: Download, end: false },
  { to: "/library", label: "媒体库与字幕", shortLabel: "媒体库", icon: Library, end: false },
  { to: "/tasks", label: "任务中心", shortLabel: "任务", icon: Activity, end: false },
  { to: "/settings", label: "设置", shortLabel: "设置", icon: Settings, end: false },
] as const

const THEME_STORAGE_KEY = "jellint-theme"

export function AppShell() {
  const [dark, setDark] = useState<boolean>(() => {
    try {
      const saved = localStorage.getItem(THEME_STORAGE_KEY)
      if (saved === "light") return false
      if (saved === "dark") return true
    } catch {
      // ignore storage errors
    }
    return true
  })
  const healthQuery = useQuery({
    queryKey: ["health"],
    queryFn: api.health,
    refetchInterval: 30_000,
    retry: 1,
  })

  useEffect(() => {
    document.documentElement.classList.toggle("dark", dark)
    try {
      localStorage.setItem(THEME_STORAGE_KEY, dark ? "dark" : "light")
    } catch {
      // ignore storage errors
    }
  }, [dark])

  return (
    <div className="flex min-h-dvh flex-col overflow-x-clip bg-background text-foreground md:flex-row">
      {/* Desktop Sidebar (pinned to viewport height) */}
      <aside className="sticky top-0 hidden h-dvh w-60 shrink-0 flex-col border-r border-border bg-sidebar text-sidebar-foreground md:flex">
        <div className="flex items-center justify-between gap-2 px-4 py-4">
          <div className="flex items-center gap-2.5">
            <div className="flex size-8 items-center justify-center rounded-lg bg-primary text-primary-foreground">
              <Film className="size-4" />
            </div>
            <div className="flex flex-col">
              <span className="text-sm font-semibold tracking-tight">Jellint</span>
              <span className="text-xs text-muted-foreground">All-in-One Media</span>
            </div>
          </div>
          <Button
            variant="ghost"
            size="icon-sm"
            onClick={() => setDark((prev) => !prev)}
            aria-label="切换明暗主题"
            title={dark ? "切换到浅色主题" : "切换到深色主题"}
          >
            {dark ? <Sun /> : <Moon />}
          </Button>
        </div>

        <Separator />

        <nav className="flex flex-1 flex-col gap-1 overflow-y-auto p-3">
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
          <span className="text-[11px] text-muted-foreground">
            {dark ? "深色" : "浅色"}
          </span>
        </div>
      </aside>

      {/* Mobile Top Bar */}
      <header className="sticky top-0 z-30 flex items-center justify-between border-b border-border bg-background/95 px-4 py-2.5 backdrop-blur md:hidden">
        <div className="flex items-center gap-2">
          <div className="flex size-7 items-center justify-center rounded-md bg-primary text-primary-foreground">
            <Film className="size-3.5" />
          </div>
          <span className="text-sm font-semibold tracking-tight">Jellint</span>
        </div>
        <div className="flex items-center gap-2">
          <Badge variant={healthQuery.isSuccess ? "secondary" : "destructive"}>
            {healthQuery.isSuccess ? `v${healthQuery.data.version}` : "离线"}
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
      </header>

      {/* Main Content */}
      <main className="flex min-w-0 flex-1 flex-col">
        <div className="mx-auto flex w-full max-w-7xl flex-1 flex-col gap-5 p-4 pb-24 md:gap-6 md:p-6 md:pb-6">
          <Outlet />
        </div>
      </main>

      {/* Mobile Bottom Navigation */}
      <nav className="fixed inset-x-0 bottom-0 z-30 grid grid-cols-6 border-t border-border bg-background/95 px-1 pt-1.5 pb-[max(0.5rem,env(safe-area-inset-bottom))] backdrop-blur md:hidden">
        {NAV_ITEMS.map(({ to, shortLabel, icon: Icon, end }) => (
          <NavLink
            key={to}
            to={to}
            end={end}
            className={({ isActive }) =>
              cn(
                "flex flex-col items-center justify-center gap-0.5 rounded-md py-1 text-[11px] font-medium transition-colors",
                isActive ? "text-primary" : "text-muted-foreground"
              )
            }
          >
            <Icon className="size-4" />
            <span className="truncate">{shortLabel}</span>
          </NavLink>
        ))}
      </nav>
    </div>
  )
}
