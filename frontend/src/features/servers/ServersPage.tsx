import { useState } from 'react'
import { Link, useParams } from 'react-router-dom'
import { ArrowLeft, Plus } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { useMe } from '@/features/auth/api'
import { errorMessage } from '@/features/auth/errors'
import { useServers, useServersLive } from './api'
import { CreateServerDialog } from './CreateServerDialog'
import { ServerCard } from './ServerCard'

export default function ServersPage() {
  const { id } = useParams()
  const { t } = useTranslation()
  const { data: me } = useMe()
  const servers = useServers()
  const live = useServersLive()
  const [creating, setCreating] = useState(false)
  const isAdmin = me?.role === 'admin'
  const liveById = new Map(live.data?.map((l) => [l.id, l]))

  if (id) {
    const server = servers.data?.find((item) => item.id === id)
    return (
      <div className="mx-auto flex max-w-4xl flex-col gap-5">
        <Link to="/servers" className="flex w-fit items-center gap-2 text-sm text-muted-foreground hover:text-foreground">
          <ArrowLeft className="size-4" /> {t('pages.servers.title')}
        </Link>
        {server ? (
          <ServerCard key={id} detail server={server} live={liveById.get(id)} isAdmin={isAdmin} />
        ) : (
          <p>{servers.isPending ? t('auth.loading') : servers.isError ? errorMessage(t, servers.error) : t('serverUi.missing')}</p>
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
          <Button onClick={() => setCreating(true)}>
            <Plus />
            {t('servers.create.open')}
          </Button>
        )}
      </div>

      {servers.isError && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, servers.error)}</AlertDescription>
        </Alert>
      )}
      {servers.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}
      {servers.data?.length === 0 && (
        <p className="text-muted-foreground">
          {isAdmin ? t('servers.emptyAdmin') : t('servers.empty')}
        </p>
      )}

      {servers.data && servers.data.length > 0 && (
        <div className="grid gap-4 md:grid-cols-2 2xl:grid-cols-3">
          {servers.data.map((server) => (
            <ServerCard
              key={server.id}
              server={server}
              live={liveById.get(server.id)}
              isAdmin={isAdmin}
            />
          ))}
        </div>
      )}

      {creating && (
        <CreateServerDialog
          usedPorts={servers.data?.map((s) => s.port) ?? []}
          onClose={() => setCreating(false)}
        />
      )}
    </div>
  )
}
