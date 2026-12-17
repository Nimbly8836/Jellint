import { useEffect, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { NavLink, Outlet, useLocation, useNavigate } from "react-router-dom"
import {
  Activity,
  AlertCircle,
  Check,
  ChevronDown,
  ChevronRight,
  Clapperboard,
  Compass,
  Download,
  Film,
  FolderKanban,
  HelpCircle,
  KeyRound,
  LayoutDashboard,
  Library,
  LogOut,
  Moon,
  Palette,
  Search,
  Settings,
  Sparkles,
  Subtitles,
  Sun,
  Tv,
  User,
} from "lucide-react"

import { CommandPalette } from "@/components/command-palette"
import { Alert, AlertDescription } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field"
import { Input } from "@/components/ui/input"
import { Separator } from "@/components/ui/separator"
import { api } from "@/lib/api"
import {
  ACCENT_OPTIONS,
  SURFACE_OPTIONS,
  applyThemePreferences,
  loadThemePreferences,
  type ThemePreferences,
} from "@/lib/theme"
import { cn } from "@/lib/utils"

const PRIMARY_NAV = [
  { to: "/", label: "总览仪表盘", shortLabel: "总览", icon: LayoutDashboard, end: true },
  { to: "/discover", label: "发现影视", shortLabel: "发现", icon: Compass, end: false },
  { to: "/downloads", label: "请求与下载", shortLabel: "下载", icon: Download, end: false },
  { to: "/tasks", label: "任务中心", shortLabel: "任务", icon: Activity, end: false },
  { to: "/guide", label: "运行原理与引导", shortLabel: "引导", icon: HelpCircle, end: false },
] as const

const MOBILE_NAV = [
  { to: "/", shortLabel: "总览", icon: LayoutDashboard, end: true },
  { to: "/discover", shortLabel: "发现", icon: Compass, end: false },
  { to: "/library", shortLabel: "媒体库", icon: Library, end: false },
  { to: "/downloads", shortLabel: "下载", icon: Download, end: false },
  { to: "/tasks", shortLabel: "任务", icon: Activity, end: false },
] as const

export function AppShell() {
  const navigate = useNavigate()
  const location = useLocation()
  const queryClient = useQueryClient()
  const [prefs, setPrefs] = useState<ThemePreferences>(loadThemePreferences)
  const [paletteOpen, setPaletteOpen] = useState(false)
  const [themeOpen, setThemeOpen] = useState(false)
  const [passwordOpen, setPasswordOpen] = useState(false)
  const [currentPassword, setCurrentPassword] = useState("")
  const [newPassword, setNewPassword] = useState("")
  const [confirmNewPassword, setConfirmNewPassword] = useState("")
  const [passwordMsg, setPasswordMsg] = useState<{ ok: boolean; text: string } | null>(null)
  const [librariesOpen, setLibrariesOpen] = useState(true)
  const [filtersOpen, setFiltersOpen] = useState(true)

  const authQuery = useQuery({
    queryKey: ["auth-status"],
    queryFn: api.authStatus,
    staleTime: 60_000,
  })

  const logoutMutation = useMutation({
    mutationFn: api.authLogout,
    onSuccess: () => {
      queryClient.setQueryData(["auth-status"], {
        setup_required: false,
        authenticated: false,
        username: null,
      })
      queryClient.clear()
      queryClient.invalidateQueries({ queryKey: ["auth-status"] })
    },
  })

  const changePasswordMutation = useMutation({
    mutationFn: () => api.authChangePassword(currentPassword, newPassword),
    onSuccess: (res) => {
      setCurrentPassword("")
      setNewPassword("")
      setConfirmNewPassword("")
      setPasswordMsg({ ok: true, text: res.message })
    },
    onError: (err) => {
      setPasswordMsg({
        ok: false,
        text: err instanceof Error ? err.message : "修改密码失败",
      })
    },
  })

  const healthQuery = useQuery({
    queryKey: ["health"],
    queryFn: api.health,
    refetchInterval: 30_000,
    retry: 1,
  })

  const statsQuery = useQuery({
    queryKey: ["dashboard-stats", "all"],
    queryFn: () => api.dashboardStats("all"),
    refetchInterval: 45_000,
    staleTime: 25_000,
  })

  useEffect(() => {
    applyThemePreferences(prefs)
  }, [prefs])

  // Global Cmd+K / Ctrl+K shortcut
  useEffect(() => {
    function handleKeyDown(e: KeyboardEvent) {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault()
        setPaletteOpen((prev) => !prev)
      }
    }
    window.addEventListener("keydown", handleKeyDown)
    return () => window.removeEventListener("keydown", handleKeyDown)
  }, [])

  const sb = statsQuery.data?.sidebar
  const isDark = prefs.mode === "dark"

  function toggleMode() {
    setPrefs((prev) => ({
      ...prev,
      mode: prev.mode === "dark" ? "light" : "dark",
    }))
  }

  function isLibraryLinkActive(targetSearch: string) {
    return location.pathname === "/library" && location.search === targetSearch
  }

  return (
    <div className="relative flex min-h-dvh flex-col overflow-x-clip bg-background text-foreground md:flex-row">
      {/* Full-bleed unified atmospheric glow flowing behind both floating sidebar & content */}
      <div
        aria-hidden="true"
        className="jellint-atmosphere pointer-events-none fixed inset-x-0 top-0 h-64 opacity-95"
      />
      <div
        aria-hidden="true"
        className="jellint-starfield pointer-events-none fixed inset-x-0 top-0 h-52 opacity-65"
      />

      {/* Desktop Floating Sidebar */}
      <aside className="sticky top-3 my-3 ml-3 z-20 hidden h-[calc(100dvh-1.5rem)] w-60 shrink-0 flex-col overflow-hidden rounded-2xl border border-sidebar-border/80 bg-sidebar/95 text-sidebar-foreground shadow-lg md:flex">
        {/* Brand Row */}
        <div className="flex items-center justify-between gap-2 px-4 pt-4 pb-3">
          <button
            type="button"
            onClick={() => navigate("/")}
            className="flex items-center gap-2.5 text-left transition-opacity hover:opacity-90"
          >
            <div className="flex size-8 items-center justify-center rounded-xl bg-primary/15 text-primary ring-1 ring-primary/30">
              <Film className="size-4" />
            </div>
            <div className="flex flex-col leading-tight">
              <span className="text-sm font-semibold tracking-tight">
                Jell<span className="text-primary">int</span>
              </span>
              <span className="text-[11px] text-muted-foreground">
                Media Orbit
              </span>
            </div>
          </button>
          <span
            className={cn(
              "inline-flex size-2 rounded-full",
              healthQuery.isSuccess ? "bg-success" : "bg-destructive"
            )}
            title={
              healthQuery.isSuccess
                ? `Rust 后端在线 (v${healthQuery.data.version})`
                : "服务端未连接"
            }
          />
        </div>

        {/* Cmd+K Search Trigger */}
        <div className="px-3 pb-2.5">
          <button
            type="button"
            onClick={() => setPaletteOpen(true)}
            className="flex w-full items-center justify-between gap-2 rounded-xl border border-sidebar-border bg-background/50 px-3 py-2 text-xs text-muted-foreground transition-colors hover:border-primary/40 hover:bg-sidebar-accent/70 hover:text-foreground"
          >
            <span className="flex items-center gap-2">
              <Search className="size-3.5" />
              <span>搜索媒体 / 页面</span>
            </span>
            <kbd className="rounded-md border border-sidebar-border bg-sidebar px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground">
              ⌘K
            </kbd>
          </button>
        </div>

        {/* Scrollable Navigation Sections */}
        <nav className="flex flex-1 flex-col gap-4 overflow-y-auto px-3 py-1">
          {/* Primary Nav */}
          <div className="flex flex-col gap-0.5">
            {PRIMARY_NAV.map(({ to, label, icon: Icon, end }) => {
              const badgeCount =
                to === "/downloads"
                  ? (sb?.requests_pending ?? 0) + (sb?.downloads_active ?? 0)
                  : to === "/tasks"
                    ? sb?.jobs_running
                    : undefined
              return (
                <NavLink
                  key={to}
                  to={to}
                  end={end}
                  className={({ isActive }) =>
                    cn(
                      "relative flex items-center justify-between gap-2 rounded-xl px-2.5 py-2 text-[13px] font-medium transition-colors",
                      isActive
                        ? "bg-primary/14 text-foreground ring-1 ring-primary/35 shadow-2xs"
                        : "text-muted-foreground hover:bg-sidebar-accent/60 hover:text-foreground"
                    )
                  }
                >
                  {({ isActive }) => (
                    <>
                      {isActive && (
                        <span
                          aria-hidden="true"
                          className="absolute left-1 top-1/2 h-4 w-0.5 -translate-y-1/2 rounded-full bg-primary"
                        />
                      )}
                      <span className="flex items-center gap-2.5 truncate">
                        <Icon
                          className={cn(
                            "size-4 shrink-0",
                            isActive ? "text-primary" : undefined
                          )}
                        />
                        <span className="truncate">{label}</span>
                      </span>
                      {badgeCount && badgeCount > 0 ? (
                        <span className="rounded-full bg-primary/18 px-1.5 py-0.5 text-[10px] font-semibold text-primary tabular-nums">
                          {badgeCount}
                        </span>
                      ) : null}
                    </>
                  )}
                </NavLink>
              )
            })}
          </div>

          <Separator className="bg-sidebar-border" />

          {/* Libraries Group with live counts */}
          <div className="flex flex-col gap-1">
            <button
              type="button"
              onClick={() => setLibrariesOpen((v) => !v)}
              className="flex items-center justify-between px-2 py-1 text-[11px] font-semibold tracking-wider text-muted-foreground uppercase transition-colors hover:text-foreground"
            >
              <span>媒体库</span>
              <span className="flex items-center gap-1">
                {sb ? (
                  <span className="text-[10px] font-normal tabular-nums">
                    {sb.all}
                  </span>
                ) : null}
                {librariesOpen ? (
                  <ChevronDown className="size-3.5" />
                ) : (
                  <ChevronRight className="size-3.5" />
                )}
              </span>
            </button>

            {librariesOpen ? (
              <div className="flex flex-col gap-0.5">
                <NavLink
                  to="/library"
                  end
                  className={cn(
                    "flex items-center justify-between rounded-xl px-2.5 py-1.5 text-[13px] transition-colors",
                    isLibraryLinkActive("")
                      ? "bg-sidebar-accent font-medium text-sidebar-accent-foreground"
                      : "text-muted-foreground hover:bg-sidebar-accent/55 hover:text-foreground"
                  )}
                >
                  <span className="flex items-center gap-2.5">
                    <Library className="size-3.5" />
                    <span>全部媒体</span>
                  </span>
                  <span className="text-xs font-medium text-primary tabular-nums">
                    {sb?.all ?? "-"}
                  </span>
                </NavLink>

                <button
                  type="button"
                  onClick={() => navigate("/library?filter=movie")}
                  className={cn(
                    "flex w-full items-center justify-between rounded-xl px-2.5 py-1.5 text-left text-[13px] transition-colors",
                    isLibraryLinkActive("?filter=movie")
                      ? "bg-sidebar-accent font-medium text-sidebar-accent-foreground"
                      : "text-muted-foreground hover:bg-sidebar-accent/55 hover:text-foreground"
                  )}
                >
                  <span className="flex items-center gap-2.5">
                    <Film className="size-3.5" />
                    <span>电影</span>
                  </span>
                  <span className="text-xs font-medium text-primary/90 tabular-nums">
                    {sb?.movie ?? "-"}
                  </span>
                </button>

                <button
                  type="button"
                  onClick={() => navigate("/library?filter=anime_movie")}
                  className={cn(
                    "flex w-full items-center justify-between rounded-xl px-2.5 py-1.5 text-left text-[13px] transition-colors",
                    isLibraryLinkActive("?filter=anime_movie")
                      ? "bg-sidebar-accent font-medium text-sidebar-accent-foreground"
                      : "text-muted-foreground hover:bg-sidebar-accent/55 hover:text-foreground"
                  )}
                >
                  <span className="flex items-center gap-2.5">
                    <Clapperboard className="size-3.5" />
                    <span>动画电影</span>
                  </span>
                  <span className="text-xs font-medium text-primary/90 tabular-nums">
                    {sb?.anime_movie ?? "-"}
                  </span>
                </button>

                <button
                  type="button"
                  onClick={() => navigate("/library?filter=tv")}
                  className={cn(
                    "flex w-full items-center justify-between rounded-xl px-2.5 py-1.5 text-left text-[13px] transition-colors",
                    isLibraryLinkActive("?filter=tv")
                      ? "bg-sidebar-accent font-medium text-sidebar-accent-foreground"
                      : "text-muted-foreground hover:bg-sidebar-accent/55 hover:text-foreground"
                  )}
                >
                  <span className="flex items-center gap-2.5">
                    <Tv className="size-3.5" />
                    <span>剧集</span>
                  </span>
                  <span className="text-xs font-medium text-primary/90 tabular-nums">
                    {sb?.tv ?? "-"}
                  </span>
                </button>

                <button
                  type="button"
                  onClick={() => navigate("/library?filter=anime_tv")}
                  className={cn(
                    "flex w-full items-center justify-between rounded-xl px-2.5 py-1.5 text-left text-[13px] transition-colors",
                    isLibraryLinkActive("?filter=anime_tv")
                      ? "bg-sidebar-accent font-medium text-sidebar-accent-foreground"
                      : "text-muted-foreground hover:bg-sidebar-accent/55 hover:text-foreground"
                  )}
                >
                  <span className="flex items-center gap-2.5">
                    <Sparkles className="size-3.5" />
                    <span>日漫番剧</span>
                  </span>
                  <span className="text-xs font-medium text-primary/90 tabular-nums">
                    {sb?.anime_tv ?? "-"}
                  </span>
                </button>
              </div>
            ) : null}
          </div>

          {/* Smart Views Group */}
          <div className="flex flex-col gap-1">
            <button
              type="button"
              onClick={() => setFiltersOpen((v) => !v)}
              className="flex items-center justify-between px-2 py-1 text-[11px] font-semibold tracking-wider text-muted-foreground uppercase transition-colors hover:text-foreground"
            >
              <span>智能视图</span>
              {filtersOpen ? (
                <ChevronDown className="size-3.5" />
              ) : (
                <ChevronRight className="size-3.5" />
              )}
            </button>

            {filtersOpen ? (
              <div className="flex flex-col gap-0.5">
                <button
                  type="button"
                  onClick={() => navigate("/library?filter=missing_sub")}
                  className={cn(
                    "flex w-full items-center justify-between rounded-xl px-2.5 py-1.5 text-left text-[13px] transition-colors",
                    isLibraryLinkActive("?filter=missing_sub")
                      ? "bg-sidebar-accent font-medium text-sidebar-accent-foreground"
                      : "text-muted-foreground hover:bg-sidebar-accent/55 hover:text-foreground"
                  )}
                >
                  <span className="flex items-center gap-2.5">
                    <Subtitles className="size-3.5" />
                    <span>缺中文字幕</span>
                  </span>
                  <span
                    className={cn(
                      "text-xs font-medium tabular-nums",
                      (sb?.missing_subtitles ?? 0) > 0
                        ? "text-warning"
                        : "text-muted-foreground"
                    )}
                  >
                    {sb?.missing_subtitles ?? "-"}
                  </span>
                </button>

                <button
                  type="button"
                  onClick={() => navigate("/library?filter=needs_rename")}
                  className={cn(
                    "flex w-full items-center justify-between rounded-xl px-2.5 py-1.5 text-left text-[13px] transition-colors",
                    isLibraryLinkActive("?filter=needs_rename")
                      ? "bg-sidebar-accent font-medium text-sidebar-accent-foreground"
                      : "text-muted-foreground hover:bg-sidebar-accent/55 hover:text-foreground"
                  )}
                >
                  <span className="flex items-center gap-2.5">
                    <FolderKanban className="size-3.5" />
                    <span>待整理命名</span>
                  </span>
                  <span
                    className={cn(
                      "text-xs font-medium tabular-nums",
                      (sb?.needs_rename ?? 0) > 0
                        ? "text-info"
                        : "text-muted-foreground"
                    )}
                  >
                    {sb?.needs_rename ?? "-"}
                  </span>
                </button>
              </div>
            ) : null}
          </div>
        </nav>

        <Separator className="bg-sidebar-border" />

        {/* Bottom Utility Dock */}
        <div className="flex flex-col gap-2 px-3 py-3">
          {authQuery.data?.username && (
            <div className="flex items-center justify-between gap-2 rounded-xl border border-sidebar-border/80 bg-background/40 px-2.5 py-1.5">
              <div className="flex min-w-0 items-center gap-2">
                <div className="flex size-6 shrink-0 items-center justify-center rounded-lg bg-primary/15 text-primary">
                  <User className="size-3.5" />
                </div>
                <span
                  title={authQuery.data.username}
                  className="truncate text-xs font-medium text-foreground"
                >
                  {authQuery.data.username}
                </span>
              </div>
              <div className="flex shrink-0 items-center gap-0.5">
                <Button
                  variant="ghost"
                  size="icon-sm"
                  onClick={() => {
                    setPasswordMsg(null)
                    setCurrentPassword("")
                    setNewPassword("")
                    setConfirmNewPassword("")
                    setPasswordOpen(true)
                  }}
                  aria-label="修改密码"
                  title="修改管理员密码"
                >
                  <KeyRound />
                </Button>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  disabled={logoutMutation.isPending}
                  onClick={() => logoutMutation.mutate()}
                  aria-label="退出登录"
                  title="退出登录"
                >
                  <LogOut />
                </Button>
              </div>
            </div>
          )}
          <div className="flex items-center justify-between gap-1 rounded-xl border border-sidebar-border bg-background/40 p-1">
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={toggleMode}
              aria-label="切换明暗主题"
              title={isDark ? "切换到浅色模式" : "切换到深色模式"}
            >
              {isDark ? <Sun /> : <Moon />}
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={() => setThemeOpen(true)}
              aria-label="外观与调色盘"
              title="切换深色材质与强调色"
            >
              <Palette />
            </Button>
            <Button
              variant={location.pathname === "/tasks" ? "secondary" : "ghost"}
              size="icon-sm"
              onClick={() => navigate("/tasks")}
              aria-label="后台任务"
              title="后台任务中心"
            >
              <Activity />
            </Button>
            <Button
              variant={location.pathname === "/guide" ? "secondary" : "ghost"}
              size="icon-sm"
              onClick={() => navigate("/guide")}
              aria-label="运行原理与配置引导"
              title="运行原理与配置引导"
            >
              <HelpCircle />
            </Button>
            <Button
              variant={location.pathname === "/settings" ? "secondary" : "ghost"}
              size="icon-sm"
              onClick={() => navigate("/settings")}
              aria-label="系统设置"
              title="系统设置"
            >
              <Settings />
            </Button>
          </div>
          <div className="flex items-center justify-between px-1 text-[11px] text-muted-foreground">
            <span className="flex items-center gap-1.5">
              {healthQuery.isSuccess ? (
                <>
                  <span className="size-1.5 rounded-full bg-success" />
                  <span>Rust v{healthQuery.data.version}</span>
                </>
              ) : (
                <>
                  <AlertCircle className="size-3 text-destructive" />
                  <span className="text-destructive">服务端离线</span>
                </>
              )}
            </span>
            <span className="capitalize">
              {isDark ? prefs.surface : "light"} · {prefs.accent}
            </span>
          </div>
        </div>
      </aside>

      {/* Mobile Top Bar */}
      <header className="sticky top-0 z-30 flex items-center justify-between border-b border-border bg-background/95 px-4 py-2.5 md:hidden">
        <button
          type="button"
          onClick={() => navigate("/")}
          className="flex items-center gap-2"
        >
          <div className="flex size-7 items-center justify-center rounded-lg bg-primary/15 text-primary ring-1 ring-primary/30">
            <Film className="size-3.5" />
          </div>
          <span className="text-sm font-semibold tracking-tight">
            Jell<span className="text-primary">int</span>
          </span>
        </button>
        <div className="flex items-center gap-1">
          <Button
            variant="ghost"
            size="icon-sm"
            onClick={() => setPaletteOpen(true)}
            aria-label="全局搜索"
          >
            <Search />
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            onClick={() => setThemeOpen(true)}
            aria-label="主题材质"
          >
            <Palette />
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            onClick={toggleMode}
            aria-label="切换明暗"
          >
            {isDark ? <Sun /> : <Moon />}
          </Button>
          <Button
            variant={location.pathname === "/guide" ? "secondary" : "ghost"}
            size="icon-sm"
            onClick={() => navigate("/guide")}
            aria-label="运行原理与引导"
          >
            <HelpCircle />
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            onClick={() => navigate("/settings")}
            aria-label="系统设置"
          >
            <Settings />
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            disabled={logoutMutation.isPending}
            onClick={() => logoutMutation.mutate()}
            aria-label="退出登录"
            title="退出登录"
          >
            <LogOut />
          </Button>
        </div>
      </header>

      {/* Main Content Area floating over unified full-bleed atmosphere */}
      <main className="relative z-10 flex min-w-0 flex-1 flex-col">
        <div
          key={location.pathname}
          className="jellint-fade-up relative mx-auto flex w-full max-w-[1440px] flex-1 flex-col gap-5 p-4 pb-24 md:gap-5 md:px-6 md:py-5 md:pb-8"
        >
          <Outlet />
        </div>
      </main>

      {/* Mobile Bottom Navigation (clean 5-tab bar) */}
      <nav className="fixed inset-x-0 bottom-0 z-30 grid grid-cols-5 border-t border-border bg-background/98 px-1 pt-1.5 pb-[max(0.5rem,env(safe-area-inset-bottom))] md:hidden">
        {MOBILE_NAV.map(({ to, shortLabel, icon: Icon, end }) => (
          <NavLink
            key={to}
            to={to}
            end={end}
            className={({ isActive }) =>
              cn(
                "flex flex-col items-center justify-center gap-0.5 rounded-lg py-1 text-[11px] font-medium transition-colors",
                isActive ? "text-primary" : "text-muted-foreground"
              )
            }
          >
            <Icon className="size-4" />
            <span className="truncate">{shortLabel}</span>
          </NavLink>
        ))}
      </nav>

      {/* Global Cmd+K Command Palette */}
      <CommandPalette open={paletteOpen} onOpenChange={setPaletteOpen} />

      {/* Appearance & OKLch Palette Dialog */}
      <Dialog open={themeOpen} onOpenChange={setThemeOpen}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>外观与 OKLch 材质</DialogTitle>
            <DialogDescription>
              所有偏好即时生效并持久化保存在本地浏览器中。
            </DialogDescription>
          </DialogHeader>

          <div className="flex flex-col gap-5 pt-1">
            {/* Light / Dark */}
            <div className="flex flex-col gap-2">
              <span className="text-xs font-medium text-muted-foreground">
                明暗模式
              </span>
              <div className="grid grid-cols-2 gap-2">
                <button
                  type="button"
                  onClick={() => setPrefs((p) => ({ ...p, mode: "dark" }))}
                  className={cn(
                    "flex items-center justify-center gap-2 rounded-xl border px-3 py-2.5 text-sm font-medium transition-colors",
                    prefs.mode === "dark"
                      ? "border-primary bg-primary/12 text-primary"
                      : "border-border bg-card hover:bg-accent"
                  )}
                >
                  <Moon className="size-4" />
                  <span>深色模式</span>
                </button>
                <button
                  type="button"
                  onClick={() => setPrefs((p) => ({ ...p, mode: "light" }))}
                  className={cn(
                    "flex items-center justify-center gap-2 rounded-xl border px-3 py-2.5 text-sm font-medium transition-colors",
                    prefs.mode === "light"
                      ? "border-primary bg-primary/12 text-primary"
                      : "border-border bg-card hover:bg-accent"
                  )}
                >
                  <Sun className="size-4" />
                  <span>浅色模式</span>
                </button>
              </div>
            </div>

            {/* Dark Surface */}
            <div className="flex flex-col gap-2">
              <div className="flex items-center justify-between">
                <span className="text-xs font-medium text-muted-foreground">
                  深色表面材质
                </span>
                {!isDark ? (
                  <Badge variant="outline" className="text-[10px]">
                    切回深色时生效
                  </Badge>
                ) : null}
              </div>
              <div className="grid grid-cols-5 gap-2">
                {SURFACE_OPTIONS.map((opt) => {
                  const active = prefs.surface === opt.id
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      onClick={() =>
                        setPrefs((p) => ({ ...p, surface: opt.id }))
                      }
                      className={cn(
                        "flex flex-col items-center gap-1.5 rounded-xl border p-2 text-xs transition-colors",
                        active
                          ? "border-primary bg-primary/10 text-foreground"
                          : "border-border bg-card/60 text-muted-foreground hover:bg-accent"
                      )}
                    >
                      <span
                        className="flex size-7 items-center justify-center rounded-full border border-border shadow-inner"
                        style={{ backgroundColor: opt.swatch }}
                      >
                        {active ? (
                          <Check className="size-3.5 text-primary" />
                        ) : null}
                      </span>
                      <span className="truncate text-[11px]">{opt.label}</span>
                    </button>
                  )
                })}
              </div>
            </div>

            {/* Accent Color */}
            <div className="flex flex-col gap-2">
              <span className="text-xs font-medium text-muted-foreground">
                强调色
              </span>
              <div className="grid grid-cols-3 gap-2">
                {ACCENT_OPTIONS.map((opt) => {
                  const active = prefs.accent === opt.id
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      onClick={() =>
                        setPrefs((p) => ({ ...p, accent: opt.id }))
                      }
                      className={cn(
                        "flex items-center gap-2 rounded-xl border px-3 py-2 text-xs font-medium transition-colors",
                        active
                          ? "border-primary bg-primary/12 text-foreground"
                          : "border-border bg-card/60 text-muted-foreground hover:bg-accent"
                      )}
                    >
                      <span
                        className="size-3.5 shrink-0 rounded-full"
                        style={{ backgroundColor: opt.swatch }}
                      />
                      <span className="truncate">{opt.label}</span>
                    </button>
                  )
                })}
              </div>
            </div>
          </div>
        </DialogContent>
      </Dialog>

      {/* Change Password Dialog */}
      <Dialog open={passwordOpen} onOpenChange={setPasswordOpen}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>修改管理员密码</DialogTitle>
            <DialogDescription>
              修改成功后将自动刷新当前会话并让其他设备的旧登录态失效。
            </DialogDescription>
          </DialogHeader>
          <form
            onSubmit={(e) => {
              e.preventDefault()
              setPasswordMsg(null)
              if (!currentPassword) {
                setPasswordMsg({ ok: false, text: "请输入当前密码" })
                return
              }
              if (newPassword.length < 6) {
                setPasswordMsg({ ok: false, text: "新密码长度至少需要 6 位" })
                return
              }
              if (newPassword !== confirmNewPassword) {
                setPasswordMsg({ ok: false, text: "两次输入的新密码不一致" })
                return
              }
              changePasswordMutation.mutate()
            }}
            className="flex flex-col gap-4"
          >
            {passwordMsg && (
              <Alert variant={passwordMsg.ok ? "default" : "destructive"}>
                <AlertDescription>{passwordMsg.text}</AlertDescription>
              </Alert>
            )}
            <FieldGroup>
              <Field>
                <FieldLabel htmlFor="curr-pw">当前密码</FieldLabel>
                <Input
                  id="curr-pw"
                  type="password"
                  autoComplete="current-password"
                  value={currentPassword}
                  onChange={(e) => setCurrentPassword(e.target.value)}
                />
              </Field>
              <Field>
                <FieldLabel htmlFor="new-pw">新密码</FieldLabel>
                <Input
                  id="new-pw"
                  type="password"
                  autoComplete="new-password"
                  placeholder="至少 6 位字符"
                  value={newPassword}
                  onChange={(e) => setNewPassword(e.target.value)}
                />
              </Field>
              <Field>
                <FieldLabel htmlFor="confirm-new-pw">确认新密码</FieldLabel>
                <Input
                  id="confirm-new-pw"
                  type="password"
                  autoComplete="new-password"
                  value={confirmNewPassword}
                  onChange={(e) => setConfirmNewPassword(e.target.value)}
                />
              </Field>
            </FieldGroup>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setPasswordOpen(false)}
              >
                关闭
              </Button>
              <Button type="submit" disabled={changePasswordMutation.isPending}>
                <KeyRound data-icon="inline-start" />
                {changePasswordMutation.isPending ? "正在更新..." : "保存新密码"}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  )
}
