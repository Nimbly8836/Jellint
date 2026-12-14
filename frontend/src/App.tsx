import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom"

import { AppShell } from "@/components/app-shell"
import { DashboardPage } from "@/pages/dashboard-page"
import { DiscoverPage } from "@/pages/discover-page"
import { DownloadsPage } from "@/pages/downloads-page"
import { GuidePage } from "@/pages/guide-page"
import { LibraryPage } from "@/pages/library-page"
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

export function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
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
      </BrowserRouter>
    </QueryClientProvider>
  )
}

export default App
