import { PublicStatusPage } from '@/features/servers/PublicStatus'
import { lazy, Suspense } from 'react'
import { MutationCache, QueryCache, QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { BrowserRouter, Navigate, Route, Routes, useParams } from 'react-router-dom'
import { ApiError } from '@/api/client'
import AppLayout from '@/app/AppLayout'
import { meKey } from '@/features/auth/api'
import LoginPage from '@/features/auth/LoginPage'
import RequireAdmin from '@/features/auth/RequireAdmin'
import RequireAuth from '@/features/auth/RequireAuth'
import SetupPage from '@/features/auth/SetupPage'
import ServersPage from '@/features/servers/ServersPage'

const AccountPage = lazy(() => import('@/features/account/AccountPage'))
const CreateServerPage = lazy(() => import('@/features/servers/create/CreateServerPage'))
const AuditPage = lazy(() => import('@/features/audit/AuditPage'))
const BackupsPage = lazy(() => import('@/features/backups/BackupsPage'))
const PlayersPage = lazy(() => import('@/features/players/PlayersPage'))
const ServerSettingsPage = lazy(() => import('@/features/servers/settings/ServerSettingsLayout'))
const UsersPage = lazy(() => import('@/features/users/UsersPage'))
const SettingsPage = lazy(() => import('@/features/settings/SettingsPage'))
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

/** Old URL of the schedules page. */
function ScheduleRedirect() {
  const { id = '' } = useParams()
  return <Navigate to={`/servers/${id}/settings/schedules`} replace />
}

function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <Routes>
          <Route path="setup" element={<SetupPage />} />
          <Route path="login" element={<LoginPage />} />
          <Route path="status" element={<PublicStatusPage />} />
          <Route element={<RequireAuth />}>
            <Route element={<AppLayout />}>
              <Route index element={<Navigate to="/servers" replace />} />
              <Route path="servers" element={<ServersPage />} />
              <Route path="servers/:id" element={<ServersPage />} />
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
              <Route path="servers/:id/schedules" element={<ScheduleRedirect />} />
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
              <Route path="servers/:id/players" element={<Suspense fallback={<PageLoading />}><PlayersPage /></Suspense>} />
              <Route path="servers/:id/settings/:section?" element={<Suspense fallback={<PageLoading />}><ServerSettingsPage /></Suspense>} />
              <Route path="backups" element={<Suspense fallback={<PageLoading />}><BackupsPage /></Suspense>} />
              <Route element={<RequireAdmin />}>
                <Route path="servers/new" element={<Suspense fallback={<PageLoading />}><CreateServerPage /></Suspense>} />
                <Route path="users" element={<Suspense fallback={<PageLoading />}><UsersPage /></Suspense>} />
                <Route path="audit" element={<Suspense fallback={<PageLoading />}><AuditPage /></Suspense>} />
              </Route>
              <Route path="settings" element={<Suspense fallback={<PageLoading />}><SettingsPage /></Suspense>} />
              <Route path="account" element={<Suspense fallback={<PageLoading />}><AccountPage /></Suspense>} />
            </Route>
          </Route>
        </Routes>
      </BrowserRouter>
    </QueryClientProvider>
  )
}

export default App
