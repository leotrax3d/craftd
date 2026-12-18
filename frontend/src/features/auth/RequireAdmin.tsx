import { useTranslation } from 'react-i18next'
import { Outlet } from 'react-router-dom'
import { useMe } from './api'

/** Route guard for admin-only pages. The API enforces this too. */
export default function RequireAdmin() {
  const { t } = useTranslation()
  const { data: me } = useMe()
  if (me?.role !== 'admin') {
    return <p className="text-muted-foreground">{t('errors.forbidden')}</p>
  }
  return <Outlet />
}
