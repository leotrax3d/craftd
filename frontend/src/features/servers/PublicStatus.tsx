import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import { apiFetch } from '@/api/client'
import type { ServerStatus } from '@/api/types/ServerStatus'
import { Checkbox } from '@/components/ui/checkbox'
import { StatusBadge } from './StatusBadge'

export function PublicStatusPage() {
  const { t } = useTranslation()
  const status = useQuery({
    queryKey: ['public-status'],
    queryFn: () => apiFetch<{ name: string; status: ServerStatus; players: number | null }[]>('/api/v1/public/status'),
    refetchInterval: 30_000,
  })
  return (
    <main className="mx-auto max-w-2xl space-y-6 p-6 sm:py-16">
      <header className="space-y-2">
        <p className="text-sm font-medium text-muted-foreground">craftd</p>
        <h1 className="text-3xl font-semibold">{t('publicStatus.title')}</h1>
      </header>
      {status.isPending && <p>{t('auth.loading')}</p>}
      {status.isError && <p role="alert">{t('errors.network')}</p>}
      {!status.isError && status.data?.length === 0 && <p>{t('publicStatus.empty')}</p>}
      {!status.isError && status.data?.map((server, index) => (
        <article key={index} className="flex flex-wrap items-center justify-between gap-3 rounded-xl border bg-card p-4">
          <h2 className="font-medium">{server.name}</h2>
          <div className="flex items-center gap-3">
            {server.players !== null && <span className="text-sm">{t('publicStatus.players', { count: Math.round(server.players) })}</span>}
            <StatusBadge status={server.status} />
          </div>
        </article>
      ))}
    </main>
  )
}

export function PublicVisibility({ id }: { id: string }) {
  const { t } = useTranslation()
  const cache = useQueryClient()
  const key = ['visibility', id]
  const url = '/api/v1/servers/' + id + '/visibility'
  const visibility = useQuery({ queryKey: key, queryFn: () => apiFetch<boolean>(url) })
  const save = useMutation({
    mutationFn: (enabled: boolean) => apiFetch<boolean>(url, { method: 'PUT', body: { enabled } }),
    onSuccess: (enabled) => {
      cache.setQueryData(key, enabled)
      void cache.invalidateQueries({ queryKey: ['public-status'] })
    },
  })
  return (
    <div className="space-y-2 text-sm">
      <label className="flex items-center gap-2">
        <Checkbox checked={visibility.data ?? false} disabled={visibility.data === undefined || save.isPending} onCheckedChange={(enabled) => save.mutate(enabled)} />
        {t('publicStatus.publish')}
      </label>
      {(visibility.isError || save.isError) && <p role="alert">{t('errors.unknown')}</p>}
      <Link to="/status" className="underline">{t('publicStatus.title')}</Link>
    </div>
  )
}
