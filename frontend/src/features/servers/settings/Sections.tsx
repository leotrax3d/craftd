import { useState } from 'react'
import { Lock } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { Server } from '@/api/types/Server'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { AutostartToggle } from '@/features/schedules/AutostartToggle'
import { useServerSchedules } from '@/features/schedules/api'
import { CrashCard } from '@/features/schedules/CrashCard'
import { SchedulesPanel } from '@/features/schedules/SchedulesPanel'
import { iconUrl } from '../api'
import { MotdEditor, ServerListPreview } from '../create/MotdEditor'
import { DeleteServerDialog } from '../DeleteServerDialog'
import { useProperties } from '../properties'
import { IconEditor } from './IconEditor'
import { PropertiesSection } from './PropertiesSection'
import { SECTIONS, isLeftover, type SectionId } from './sections'

const keysOf = (id: SectionId) => SECTIONS.find((s) => s.id === id)?.keys ?? []

export function General({ server }: { server: Server }) {
  const { t } = useTranslation()
  const schedules = useServerSchedules(server.id)
  return (
    <div className="flex flex-col gap-4">
      <div className="flex max-w-sm flex-col gap-2">
        <Label htmlFor="server-name">{t('servers.create.name')}</Label>
        <Input id="server-name" value={server.name} readOnly />
      </div>
      <IconEditor server={server} />
      {schedules.data && (
        <AutostartToggle
          serverId={server.id}
          enabled={schedules.data.autostart}
          canEdit={schedules.data.crash.can_edit}
        />
      )}
      <PropertiesSection
        serverId={server.id}
        pick={keysOf('general')}
        renderField={(f, ctx) =>
          f.key === 'motd' ? (
            <MotdEditor
              id="prop-motd"
              value={ctx.values.motd}
              onChange={(v) => ctx.setValue('motd', v)}
              max={200}
            />
          ) : undefined
        }
        lead={(ctx) => (
          <ServerListPreview
            name={server.name}
            motd={ctx.values.motd ?? ''}
            icon={server.icon != null ? iconUrl(server.id, server.icon) : undefined}
            maxPlayers={ctx.values['max-players'] ?? '20'}
          />
        )}
      />
    </div>
  )
}

export function Properties({ server, section }: { server: Server; section: 'gameplay' | 'world' }) {
  return <PropertiesSection serverId={server.id} pick={keysOf(section)} />
}

export function Network({ server }: { server: Server }) {
  const { t } = useTranslation()
  return (
    <PropertiesSection serverId={server.id} pick={keysOf('network')}>
      <dl className="grid gap-x-6 gap-y-1 text-sm sm:grid-cols-2">
        <div className="flex gap-2">
          <dt className="text-muted-foreground">{t('servers.create.port')}</dt>
          <dd className="tabular-nums">{server.port}</dd>
        </div>
        <div className="flex gap-2">
          <dt className="text-muted-foreground">{t('servers.create.memory')}</dt>
          <dd className="tabular-nums">{(server.memory_mb / 1024).toLocaleString(undefined, { maximumFractionDigits: 2 })}</dd>
        </div>
      </dl>
    </PropertiesSection>
  )
}

export function Schedules({ server }: { server: Server }) {
  const { t } = useTranslation()
  const query = useServerSchedules(server.id)
  const canCrash = server.permissions.includes('settings')
  return (
    <div className="flex flex-col gap-4">
      <SchedulesPanel serverId={server.id} kinds={['restart', 'command', 'backup']} title={t('schedules.title')} />
      {canCrash && query.data && (
        <CrashCard key={String(query.data.crash.crashed)} serverId={server.id} settings={query.data.crash} />
      )}
    </div>
  )
}

export function Advanced({ server }: { server: Server }) {
  const { t } = useTranslation()
  const props = useProperties(server.id)
  return (
    <PropertiesSection serverId={server.id} pick={(f) => isLeftover(f.key)} withExtra>
      <div className="flex flex-col gap-2">
        <h3 className="flex items-center gap-1.5 text-sm font-medium">
          <Lock className="size-3.5" />
          {t('serverSettings.managed.title')}
        </h3>
        <ul className="flex flex-wrap gap-1.5">
          {(props.data?.managed ?? []).map((key) => (
            <li key={key} className="rounded-md border bg-muted px-2 py-0.5 font-mono text-xs text-muted-foreground">
              {key}
            </li>
          ))}
        </ul>
      </div>
    </PropertiesSection>
  )
}

export function Danger({ server }: { server: Server }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-destructive/40 p-3">
      <span className="text-sm">{t('serverSettings.danger.delete')}</span>
      <Button variant="destructive" size="sm" onClick={() => setOpen(true)}>
        {t('servers.delete.action')}
      </Button>
      {open && <DeleteServerDialog server={server} onClose={() => setOpen(false)} />}
    </div>
  )
}
