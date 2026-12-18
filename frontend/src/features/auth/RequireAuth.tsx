import { useTranslation } from 'react-i18next'
import { Navigate, Outlet, useLocation } from 'react-router-dom'
import { useMe, useSetupStatus } from './api'
import { FullScreenMessage } from './AuthCard'
import { errorMessage } from './errors'

/** Route guard: sends visitors to the setup wizard or login page as needed. */
export default function RequireAuth() {
  const { t } = useTranslation()
  const location = useLocation()
  const status = useSetupStatus()
  const me = useMe(status.data?.needs_setup === false)

  if (status.isError) return <FullScreenMessage>{errorMessage(t, status.error)}</FullScreenMessage>
  if (status.isPending) return <FullScreenMessage>{t('auth.loading')}</FullScreenMessage>
  if (status.data.needs_setup) return <Navigate to="/setup" replace />
  if (me.isError) return <FullScreenMessage>{errorMessage(t, me.error)}</FullScreenMessage>
  if (me.isPending) return <FullScreenMessage>{t('auth.loading')}</FullScreenMessage>
  if (!me.data) {
    return <Navigate to="/login" replace state={{ from: location.pathname + location.search }} />
  }
  return <Outlet />
}
