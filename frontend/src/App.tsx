import { lazy, Suspense } from 'react'
import { MutationCache, QueryCache, QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { BrowserRouter, Navigate, Route, Routes } from 'react-router-dom'
import { ApiError } from '@/api/client'
import AccountPage from '@/features/account/AccountPage'
import AppLayout from '@/app/AppLayout'
import AuditPage from '@/features/audit/AuditPage'
import { meKey } from '@/features/auth/api'
import LoginPage from '@/features/auth/LoginPage'
import RequireAdmin from '@/features/auth/RequireAdmin'
import RequireAuth from '@/features/auth/RequireAuth'
import SetupPage from '@/features/auth/SetupPage'
import BackupsPage from '@/features/backups/BackupsPage'
import PlayersPage from '@/features/players/PlayersPage'
import ServerSettingsPage from '@/features/servers/ServerSettingsPage'
import ServersPage from '@/features/servers/ServersPage'
import SettingsPage from '@/features/settings/SettingsPage'
import UsersPage from '@/features/users/UsersPage'

function PageLoading() {
  const { t } = useTranslation()
  return <p className="text-muted-foreground">{t('auth.loading')}</p>
}

/** xterm.js is only loaded when a console is opened. */
const ConsolePage = lazy(() => import('@/features/console/ConsolePage'))
/** The file manager (and its editor) is loaded on first use. */
const FilesPage = lazy(() => import('@/features/files/FilesPage'))
/** The per-server backup page is loaded on first use. */
const ServerBackupsPage = lazy(() => import('@/features/backups/ServerBackupsPage'))
const SchedulesPage = lazy(() => import('@/features/schedules/SchedulesPage'))
/** Statistics charts (uPlot), loaded on first use. */
const StatsPage = lazy(() => import('@/features/stats/StatsPage'))
/** Modrinth search and install, loaded on first use. */
const ModsPage = lazy(() => import('@/features/mods/ModsPage'))

/** An expired session on any request sends the user back to the login page. */
function onApiError(error: Error) {
  if (error instanceof ApiError && error.status === 401 && error.code === 'unauthorized') {
    queryClient.setQueryData(meKey, null)
  }
}

const queryClient: QueryClient = new QueryClient({
  queryCache: new QueryCache({ onError: onApiError }),
  mutationCache: new MutationCache({ onError: onApiError }),
  defaultOptions: {
    queries: {
      // Client errors (401, 403, 404, ...) will not succeed on retry.
      retry: (count, error) => !(error instanceof ApiError && error.status < 500) && count < 2,
    },
  },
})

function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <Routes>
          <Route path="setup" element={<SetupPage />} />
          <Route path="login" element={<LoginPage />} />
          <Route element={<RequireAuth />}>
            <Route element={<AppLayout />}>
              <Route index element={<Navigate to="/servers" replace />} />
              <Route path="servers" element={<ServersPage />} />
              <Route
                path="servers/:id/console"
                element={
                  <Suspense fallback={<PageLoading />}>
                    <ConsolePage />
                  </Suspense>
                }
              />
              <Route
                path="servers/:id/files"
                element={
                  <Suspense fallback={<PageLoading />}>
                    <FilesPage />
                  </Suspense>
                }
              />
              <Route
                path="servers/:id/backups"
                element={
                  <Suspense fallback={<PageLoading />}>
                    <ServerBackupsPage />
                  </Suspense>
                }
              />
              <Route
                path="servers/:id/schedules"
                element={
                  <Suspense fallback={<PageLoading />}>
                    <SchedulesPage />
                  </Suspense>
                }
              />
              <Route
                path="servers/:id/mods"
                element={
                  <Suspense fallback={<PageLoading />}>
                    <ModsPage />
                  </Suspense>
                }
              />
              <Route
                path="servers/:id/stats"
                element={
                  <Suspense fallback={<PageLoading />}>
                    <StatsPage />
                  </Suspense>
                }
              />
              <Route path="servers/:id/players" element={<PlayersPage />} />
              <Route path="servers/:id/settings" element={<ServerSettingsPage />} />
              <Route path="backups" element={<BackupsPage />} />
              <Route element={<RequireAdmin />}>
                <Route path="users" element={<UsersPage />} />
                <Route path="audit" element={<AuditPage />} />
              </Route>
              <Route path="settings" element={<SettingsPage />} />
              <Route path="account" element={<AccountPage />} />
            </Route>
          </Route>
        </Routes>
      </BrowserRouter>
    </QueryClientProvider>
  )
}

export default App
