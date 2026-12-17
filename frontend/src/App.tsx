import { useEffect } from "react"
import { QueryClient, QueryClientProvider, useQuery, useQueryClient } from "@tanstack/react-query"
import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom"

import { AppShell } from "@/components/app-shell"
import { api } from "@/lib/api"
import { applyThemePreferences, loadThemePreferences } from "@/lib/theme"
import { DashboardPage } from "@/pages/dashboard-page"
import { DiscoverPage } from "@/pages/discover-page"
import { DownloadsPage } from "@/pages/downloads-page"
import { GuidePage } from "@/pages/guide-page"
import { LibraryPage } from "@/pages/library-page"
import { LoginPage } from "@/pages/login-page"
import { SettingsPage } from "@/pages/settings-page"
import { TasksPage } from "@/pages/tasks-page"

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 30_000,
      refetchOnWindowFocus: false,
    },
  },
})

function AuthGate() {
  const qc = useQueryClient()

  useEffect(() => {
    applyThemePreferences(loadThemePreferences())
  }, [])

  const authQuery = useQuery({
    queryKey: ["auth-status"],
    queryFn: api.authStatus,
    staleTime: 60_000,
    retry: 1,
  })

  useEffect(() => {
    function handleUnauthorized() {
      qc.setQueryData(["auth-status"], {
        setup_required: false,
        authenticated: false,
        username: null,
      })
      qc.invalidateQueries({ queryKey: ["auth-status"] })
    }
    window.addEventListener("jellint:unauthorized", handleUnauthorized)
    return () => window.removeEventListener("jellint:unauthorized", handleUnauthorized)
  }, [qc])

  if (authQuery.isLoading) {
    return (
      <div className="flex min-h-dvh items-center justify-center bg-background text-sm text-muted-foreground">
        正在校验登录状态...
      </div>
    )
  }

  if (authQuery.isError) {
    return (
      <div className="flex min-h-dvh flex-col items-center justify-center gap-3 bg-background px-4 text-center text-sm text-muted-foreground">
        <span>无法连接 Jellint 后端服务，请检查服务是否在线。</span>
        <button
          type="button"
          onClick={() => authQuery.refetch()}
          className="cursor-pointer rounded-lg border border-border bg-card px-3 py-1.5 text-xs font-medium text-foreground hover:bg-accent"
        >
          重试连接
        </button>
      </div>
    )
  }

  if (authQuery.data?.setup_required || !authQuery.data?.authenticated) {
    return <LoginPage setupRequired={Boolean(authQuery.data?.setup_required)} />
  }

  return (
    <Routes>
      <Route element={<AppShell />}>
        <Route index element={<DashboardPage />} />
        <Route path="discover" element={<DiscoverPage />} />
        <Route
          path="requests"
          element={<Navigate to="/downloads?tab=requests" replace />}
        />
        <Route path="downloads" element={<DownloadsPage />} />
        <Route path="library" element={<LibraryPage />} />
        <Route path="tasks" element={<TasksPage />} />
        <Route path="guide" element={<GuidePage />} />
        <Route path="settings" element={<SettingsPage />} />
        <Route path="*" element={<Navigate to="/" replace />} />
      </Route>
    </Routes>
  )
}

export function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <AuthGate />
      </BrowserRouter>
    </QueryClientProvider>
  )
}

export default App
