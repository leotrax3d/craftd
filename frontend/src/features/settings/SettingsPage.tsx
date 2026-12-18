import { Personal } from './Personal'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useMe } from '@/features/auth/api'
import { errorMessage } from '@/features/auth/errors'
import { FormDialog } from '@/components/FormDialog'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { current, newer, releases, useRelease } from './releases'
import { bare, busy, updateView, useRequestUpdate, useUpdateInfo } from './update'

const MANUAL_COMMAND = 'sudo python3 /opt/craftd/install.py --update'

export default function SettingsPage() {
  const { t } = useTranslation()
  const admin = useMe().data?.role === 'admin'
  const release = useRelease(admin)
  const update = useUpdateInfo(admin)
  const request = useRequestUpdate()
  const [confirm, setConfirm] = useState(false)
  const available = release.data && newer(release.data, current) ? bare(release.data) : null
  const view = updateView(update.data, current)
  const restarting = update.isError && busy(update.data)
  return (
    <div className="space-y-5">
      <h1 className="text-2xl font-semibold tracking-tight">{t('pages.settings.title')}</h1>
      <Personal admin={admin} />
      {admin && (
        <Card>
          <CardHeader><CardTitle>craftd · {current}</CardTitle></CardHeader>
          <CardContent className="space-y-3">
            <p aria-live="polite">
              {release.isError ? t('release.unavailable') : release.data
                ? t(available ? 'release.available' : 'release.latest', { version: release.data })
                : t('auth.loading')}
            </p>
            {available && update.data && !update.data.host_updater && (
              <div className="space-y-1">
                <p className="text-muted-foreground">{t('release.manual')}</p>
                <code className="block overflow-x-auto rounded bg-muted px-3 py-2 text-sm">{MANUAL_COMMAND}</code>
              </div>
            )}
            {view.kind === 'busy' && (
              <p aria-live="polite">
                {restarting ? t('release.restarting') : t(`release.phase.${view.phase}`)}
                {view.version && ` · ${view.version}`}
              </p>
            )}
            {view.kind === 'ok' && (
              <div className="flex items-center gap-4" aria-live="polite">
                <p>{t('release.ok', { version: view.version })}</p>
                {view.reload && <Button onClick={() => window.location.reload()}>{t('release.reload')}</Button>}
              </div>
            )}
            {view.kind === 'failed' && (
              <Alert variant="destructive" role="alert">
                <AlertDescription>
                  {t(view.rolledBack ? 'release.rolledBack' : 'release.failed', { version: view.version ?? '' })}
                  {view.error && <span className="block break-words font-mono text-xs">{view.error}</span>}
                </AlertDescription>
              </Alert>
            )}
            <div className="flex flex-wrap items-center gap-4">
              {available && update.data?.host_updater && (
                <Button disabled={busy(update.data) || request.isPending} onClick={() => setConfirm(true)}>
                  {t('release.update', { version: available })}
                </Button>
              )}
              <Button variant="outline" disabled={release.isFetching} onClick={() => void release.refetch()}>
                {t('mods.checkUpdates')}
              </Button>
              <a className="underline" href={releases} target="_blank" rel="noreferrer">GitHub Releases</a>
            </div>
            <p className="text-muted-foreground">{t('release.timer')}</p>
          </CardContent>
        </Card>
      )}
      {confirm && available && (
        <FormDialog
          title={t('release.confirmTitle', { version: available })}
          description={t('release.confirmText')}
          submitLabel={t('release.update', { version: available })}
          pending={request.isPending}
          error={request.isError ? errorMessage(t, request.error) : undefined}
          onSubmit={() => request.mutate(available, { onSuccess: () => setConfirm(false) })}
          onClose={() => { request.reset(); setConfirm(false) }}
        />
      )}
    </div>
  )
}
