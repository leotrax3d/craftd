import { Resources } from './Resources'
import { ArrowLeft } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link, Navigate, NavLink, useParams } from 'react-router-dom'
import { Button } from '@/components/ui/button'
import { cn } from '@/lib/utils'
import { useServers, useServersLive } from '../api'
import { StatusBadge } from '../StatusBadge'
import { Advanced, Danger, General, Network, Properties, Schedules } from './Sections'
import { DEFAULT_SECTION, SECTIONS, visibleSections, type SectionId } from './sections'

export default function ServerSettingsPage() {
  const { id = '', section } = useParams()
  return <ServerSettings key={id} id={id} section={section} />
}

function ServerSettings({ id, section }: { id: string; section?: string }) {
  const { t } = useTranslation()
  const servers = useServers()
  const live = useServersLive()
  const server = servers.data?.find((s) => s.id === id)
  const status = live.data?.find((l) => l.id === id)?.status ?? server?.status

  const visible = server ? visibleSections(server.permissions, server.can_delete) : []
  const current = SECTIONS.find((s) => s.id === section && visible.includes(s.id))
  // Unknown or forbidden sections fall back to the first one the user may open.
  if (server && !current) {
    const first = visible.includes(DEFAULT_SECTION) ? DEFAULT_SECTION : visible[0]
    if (first) return <Navigate to={`/servers/${id}/settings/${first}`} replace />
  }
  if (servers.isSuccess && !server) return <Navigate to="/servers" replace />

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="ghost" size="icon" render={<Link to={`/servers/${id}`} />} aria-label={t('serverUi.back')}>
          <ArrowLeft />
        </Button>
        <h1 className="truncate text-2xl font-semibold tracking-tight">
          {t('serverSettings.title', { name: server?.name ?? '' })}
        </h1>
        {status && <StatusBadge status={status} />}
      </div>

      {server && current && (
        <div className="flex flex-col gap-4 md:flex-row md:items-start md:gap-8">
          <nav
            aria-label={t('serverSettings.nav')}
            className="-mx-1 flex shrink-0 gap-1 overflow-x-auto px-1 pb-1 md:mx-0 md:w-48 md:flex-col md:overflow-visible md:p-0"
          >
            {SECTIONS.filter((s) => visible.includes(s.id)).map((s) => (
              <NavLink
                key={s.id}
                to={`/servers/${id}/settings/${s.id}`}
                className={({ isActive }) =>
                  cn(
                    'flex shrink-0 items-center gap-2 rounded-md px-3 py-1.5 text-sm whitespace-nowrap outline-none focus-visible:ring-3 focus-visible:ring-ring/50',
                    isActive ? 'bg-muted font-medium' : 'text-muted-foreground hover:bg-muted/60 hover:text-foreground',
                    s.id === 'danger' && 'text-destructive hover:text-destructive',
                  )
                }
              >
                <s.icon className="size-4" aria-hidden />
                {t(`serverSettings.sections.${s.id}`)}
              </NavLink>
            ))}
          </nav>
          <section className="min-w-0 flex-1 md:max-w-3xl">
            <h2 className="mb-3 text-lg font-medium">{t(`serverSettings.sections.${current.id}`)}</h2>
            {renderSection(current.id, { ...server, status: status ?? server.status })}
          </section>
        </div>
      )}
    </div>
  )
}

function renderSection(id: SectionId, server: NonNullable<ReturnType<typeof useServers>['data']>[number]) {
  switch (id) {
    case 'resources': return <Resources server={server} />
    case 'general':
      return <General server={server} />
    case 'gameplay':
    case 'world':
      return <Properties server={server} section={id} />
    case 'network':
      return <Network server={server} />
    case 'schedules':
      return <Schedules server={server} />
    case 'advanced':
      return <Advanced server={server} />
    case 'danger':
      return <Danger server={server} />
  }
}
