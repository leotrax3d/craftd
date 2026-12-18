import { ArrowLeft } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link, useParams } from 'react-router-dom'
import { Button } from '@/components/ui/button'
import { useServers, useServersLive } from '@/features/servers/api'
import { StatusBadge } from '@/features/servers/StatusBadge'
import { useServerSchedules } from './api'
import { AutostartToggle } from './AutostartToggle'
import { CrashCard } from './CrashCard'
import { SchedulesPanel } from './SchedulesPanel'

export default function SchedulesPage() {
  const { id = '' } = useParams()
  return <Schedules key={id} id={id} />
}

function Schedules({ id }: { id: string }) {
  const { t } = useTranslation()
  const servers = useServers()
  const live = useServersLive()
  const schedules = useServerSchedules(id)
  const server = servers.data?.find((s) => s.id === id)
  const status = live.data?.find((l) => l.id === id)?.status ?? server?.status

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="ghost" size="icon" render={<Link to={`/servers/${id}`} />} aria-label={t('serverUi.back')}>
          <ArrowLeft />
        </Button>
        <h1 className="truncate text-2xl font-semibold tracking-tight">
          {t('schedules.pageTitle', { name: server?.name ?? '' })}
        </h1>
        {status && <StatusBadge status={status} />}
      </div>
      <SchedulesPanel serverId={id} kinds={['restart', 'command', 'backup']} title={t('schedules.title')} />
      {schedules.data && (
        <AutostartToggle
          serverId={id}
          enabled={schedules.data.autostart}
          canEdit={schedules.data.crash.can_edit}
        />
      )}
      {schedules.data && (
        <CrashCard key={String(schedules.data.crash.crashed)} serverId={id} settings={schedules.data.crash} />
      )}
    </div>
  )
}
