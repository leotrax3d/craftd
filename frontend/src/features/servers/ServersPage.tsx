import { useState } from 'react'
import { WorldTools } from './WorldTools'
import { Link, useLocation, useParams } from 'react-router-dom'
import { ArrowLeft, Plus } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { useMe } from '@/features/auth/api'
import { errorMessage } from '@/features/auth/errors'
import { useServers, useServersLive } from './api'
import { ImportServerDialog } from './ImportServerDialog'
import { ServerCard } from './ServerCard'

export default function ServersPage() {
  const { id } = useParams()
  const { t } = useTranslation()
  const { data: me } = useMe()
  const servers = useServers()
  const live = useServersLive()
  // Set by the create wizard: what to tell while the new server comes up.
  const onboarding = (useLocation().state as { onboarding?: { autostart: boolean; at: number } } | null)?.onboarding
  const isAdmin = me?.role === 'admin'
  const liveById = new Map(live.data?.map((l) => [l.id, l]))

  const orderKey = 'craftd-server-order-' + me?.id
  const [orders, setOrders] = useState<Record<string, string[]>>({})
  const [dragged, setDragged] = useState<string>()
  const [importOpen, setImportOpen] = useState(false)
  const order = orders[orderKey] ?? (localStorage.getItem(orderKey) ?? '').split(',').filter(Boolean)
  const rank = (id: string) => {
    const index = order.indexOf(id)
    return index === -1 ? order.length : index
  }
  const sorted = [...(servers.data ?? [])].sort((a, b) => rank(a.id) - rank(b.id))
  const move = (from: string, to: string) => {
    const ids = sorted.map(server => server.id)
    const source = ids.indexOf(from)
    const target = ids.indexOf(to)
    if (source < 0 || target < 0 || source === target) return
    ids.splice(source, 1)
    ids.splice(target, 0, from)
    localStorage.setItem(orderKey, ids.join(','))
    setOrders(current => ({ ...current, [orderKey]: ids }))
  }

  if (id) {
    const server = servers.data?.find((item) => item.id === id)
    return (
      <div className="mx-auto flex max-w-4xl flex-col gap-5">
        <Link
          to="/servers"
          className="flex w-fit items-center gap-2 text-sm text-muted-foreground hover:text-foreground"
        >
          <ArrowLeft className="size-4" /> {t('pages.servers.title')}
        </Link>
        {server ? (
          <>
            <ServerCard
              key={id}
              detail
              server={server}
              live={liveById.get(id)}
              isAdmin={isAdmin}
              onboarding={onboarding}
            />
            <WorldTools
              key={id + '-tools'}
              server={{ ...server, status: liveById.get(id)?.status ?? server.status }}
              admin={isAdmin}
            />
          </>
        ) : (
          <p>
            {servers.isPending
              ? t('auth.loading')
              : servers.isError
                ? errorMessage(t, servers.error)
                : t('serverUi.missing')}
          </p>
        )}
      </div>
    )
  }

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div>
          <h1 className="text-2xl font-semibold tracking-tight">{t('pages.servers.title')}</h1>
        </div>
        {isAdmin && (
          <div className="flex flex-wrap gap-2">
            <Button variant="outline" onClick={() => setImportOpen(true)}>{t('serverImport.title')}</Button>
            <Button render={<Link to="/servers/new" />}>
              <Plus />
              {t('servers.create.open')}
            </Button>
          </div>
        )}
      </div>

      {isAdmin && importOpen && <ImportServerDialog ports={sorted.map(s => s.port)} onClose={() => setImportOpen(false)} />}
      {servers.isError && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, servers.error)}</AlertDescription>
        </Alert>
      )}
      {servers.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}
      {servers.data?.length === 0 && (
        <p className="text-muted-foreground">{isAdmin ? t('servers.emptyAdmin') : t('servers.empty')}</p>
      )}

      {servers.data && servers.data.length > 0 && (
        <div className="grid gap-4 md:grid-cols-2 2xl:grid-cols-3">
          {sorted.map((server, index) => (
            <div key={server.id}
              onDragOver={event => { if (dragged) event.preventDefault() }}
              onDrop={event => { event.preventDefault(); if (dragged) move(dragged, server.id); setDragged(undefined) }}
              className="space-y-1">
              {sorted.length > 1 && <div className="flex items-center justify-end gap-1">
                <span draggable className="cursor-grab px-2 text-muted-foreground" title={t('publicStatus.drag')}
                  onDragStart={event => { event.dataTransfer.setData('text/plain', server.id); setDragged(server.id) }}
                  onDragEnd={() => setDragged(undefined)}>⠿</span>
                <Button size="sm" variant="ghost" disabled={index === 0} aria-label={t('publicStatus.up', { name: server.name })}
                  onClick={() => move(server.id, sorted[index - 1].id)}>↑</Button>
                <Button size="sm" variant="ghost" disabled={index === sorted.length - 1} aria-label={t('publicStatus.down', { name: server.name })}
                  onClick={() => move(server.id, sorted[index + 1].id)}>↓</Button>
              </div>}
              <ServerCard server={server} live={liveById.get(server.id)} isAdmin={isAdmin} />
            </div>
          ))}
        </div>
      )}
    </div>
  )
}
