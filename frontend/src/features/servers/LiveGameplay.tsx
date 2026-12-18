import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { apiFetch } from '@/api/client'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { errorMessage } from '@/features/auth/errors'

export function Gamerules({ id, running }: { id: string; running: boolean }) {
  const { t } = useTranslation()
  const cache = useQueryClient()
  const key = ['gamerules', id]
  const url = '/api/v1/servers/' + id + '/gamerules'
  const rules = useQuery({
    queryKey: key,
    queryFn: () => apiFetch<Record<string, boolean>>(url),
    enabled: running,
    retry: false,
  })
  const save = useMutation({
    mutationFn: (body: { rule: string; enabled: boolean }) => apiFetch<boolean>(url, { method: 'PUT', body }),
    onSettled: () => cache.invalidateQueries({ queryKey: key }),
  })
  const error = save.error ?? rules.error
  return (
    <section className="space-y-3 rounded-xl border bg-card p-4">
      <h3 className="font-medium">{t('liveGameplay.title')}</h3>
      {!running && <p className="text-sm text-muted-foreground">{t('liveGameplay.running')}</p>}
      {running && rules.isPending && <p>{t('auth.loading')}</p>}
      {running && error && <p role="alert" className="text-sm text-destructive">{errorMessage(t, error)}</p>}
      {running && rules.data && Object.keys(rules.data).length === 0 && <p>{t('errors.gamerule_unavailable')}</p>}
      {running && Object.entries(rules.data ?? {}).map(([rule, enabled]) => (
        <label key={rule} className="flex items-center gap-2 text-sm">
          <Checkbox checked={enabled} disabled={save.isPending || rules.isFetching}
            onCheckedChange={(checked) => save.mutate({ rule, enabled: checked })} />
          {t('liveGameplay.' + rule)}
        </label>
      ))}
    </section>
  )
}

export function Spark({ id, running }: { id: string; running: boolean }) {
  const { t } = useTranslation()
  const report = useMutation({
    mutationFn: () => apiFetch<string>('/api/v1/servers/' + id + '/spark'),
  })
  return (
    <section className="space-y-2 rounded-xl border bg-card p-4">
      <h2 className="font-medium">Spark</h2>
      <p className="text-sm text-muted-foreground">{t('liveGameplay.sparkHint')}</p>
      <Button variant="outline" disabled={!running || report.isPending} onClick={() => report.mutate()}>
        {t(report.isPending ? 'auth.loading' : 'liveGameplay.spark')}
      </Button>
      {report.error && <p role="alert">{errorMessage(t, report.error)}</p>}
      {report.data && <pre className="whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-xs">{report.data}</pre>}
    </section>
  )
}
