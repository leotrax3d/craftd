import { useTranslation } from 'react-i18next'
import { useMe } from '@/features/auth/api'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { current, newer, releases, useRelease } from './releases'

export default function SettingsPage() {
  const { t } = useTranslation()
  const admin = useMe().data?.role === 'admin'
  const release = useRelease(admin)
  return (
    <div className="space-y-5">
      <h1 className="text-2xl font-semibold tracking-tight">{t('pages.settings.title')}</h1>
      {admin && (
        <Card>
          <CardHeader><CardTitle>craftd · {current}</CardTitle></CardHeader>
          <CardContent className="space-y-3">
            <p aria-live="polite">
              {release.isError ? t('release.unavailable') : release.data
                ? t(newer(release.data, current) ? 'release.available' : 'release.latest', { version: release.data })
                : t('auth.loading')}
            </p>
            <div className="flex items-center gap-4">
              <Button variant="outline" disabled={release.isFetching} onClick={() => void release.refetch()}>
                {t('mods.checkUpdates')}
              </Button>
              <a className="underline" href={releases} target="_blank" rel="noreferrer">GitHub Releases</a>
            </div>
            <p className="text-muted-foreground">{t('release.timer')}</p>
          </CardContent>
        </Card>
      )}
    </div>
  )
}
