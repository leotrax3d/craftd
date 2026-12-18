import { useState } from 'react'
import {
  Archive,
  CalendarClock,
  ChartLine,
  Cpu,
  FolderOpen,
  Loader2,
  MemoryStick,
  MoreVertical,
  Play,
  RotateCw,
  Package,
  ShieldCheck,
  Settings,
  Skull,
  Square,
  Terminal,
  UsersRound,
  Trash2,
  Users,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import type { Server } from '@/api/types/Server'
import type { ServerLive } from '@/api/types/ServerLive'
import type { ServerStatus } from '@/api/types/ServerStatus'
import { FormDialog } from '@/components/FormDialog'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Card, CardAction, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { errorMessage } from '@/features/auth/errors'
import { type ServerAction, useServerAction } from './api'
import { DeleteServerDialog } from './DeleteServerDialog'
import { formatMb } from './format'
import { PermissionsDialog } from './PermissionsDialog'
import { StatusBadge } from './StatusBadge'

type DialogState = 'kill' | 'delete' | 'permissions' | null

const RUNNING: readonly ServerStatus[] = ['running', 'sleeping', 'starting', 'restarting']

export function ServerCard(props: { server: Server; live?: ServerLive; isAdmin: boolean }) {
  const { server, live, isAdmin } = props
  const { t } = useTranslation()
  const action = useServerAction()
  const [dialog, setDialog] = useState<DialogState>(null)
  const close = () => setDialog(null)

  // The polled status is newer than the one from the list.
  const status = live?.status ?? server.status
  const canControl = server.permissions.includes('control')
  const isRunning = RUNNING.includes(status)
  const pending = action.isPending ? action.variables?.action : undefined
  const run = (a: ServerAction, onSuccess?: () => void) =>
    action.mutate({ id: server.id, action: a }, { onSuccess })

  const canStart = status === 'stopped' || status === 'crashed'
  const showControls = canControl && (canStart || isRunning)
  // Logs of a stopped server stay readable; there is nothing without a container.
  const showConsole = !['creating', 'failed', 'missing', 'unknown'].includes(status)
  const showPlayers = server.permissions.includes('players') && showConsole
  const showSettings = server.permissions.includes('settings') && showConsole
  const showFiles = server.permissions.includes('files') && showConsole
  const showBackups = server.permissions.includes('backups') && showConsole
  const showSchedules =
    (server.permissions.includes('settings') || server.permissions.includes('backups')) && showConsole
  const showMods = server.permissions.includes('settings') && showConsole
  const showKill = canControl && isRunning
  const showMenu = showKill || server.can_delete || isAdmin

  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex flex-wrap items-center gap-2">
          <span className="truncate">{server.name}</span>
          <StatusBadge status={status} />
        </CardTitle>
        <CardDescription>
          {t(`servers.types.${server.type}`)} {server.version} · {t('servers.port', { port: server.port })}
        </CardDescription>
        {showMenu && (
          <CardAction>
            <DropdownMenu>
              <DropdownMenuTrigger
                render={
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label={t('servers.menu', { name: server.name })}
                  />
                }
              >
                <MoreVertical />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                {isAdmin && (
                  <DropdownMenuItem onClick={() => setDialog('permissions')}>
                    <ShieldCheck />
                    {t('servers.access.menu')}
                  </DropdownMenuItem>
                )}
                {showKill && (
                  <DropdownMenuItem onClick={() => setDialog('kill')}>
                    <Skull />
                    {t('servers.kill.action')}
                  </DropdownMenuItem>
                )}
                {server.can_delete && (
                  <>
                    {(isAdmin || showKill) && <DropdownMenuSeparator />}
                    <DropdownMenuItem variant="destructive" onClick={() => setDialog('delete')}>
                      <Trash2 />
                      {t('servers.delete.action')}
                    </DropdownMenuItem>
                  </>
                )}
              </DropdownMenuContent>
            </DropdownMenu>
          </CardAction>
        )}
      </CardHeader>

      <CardContent className="flex flex-1 flex-col gap-3">
        <dl className="grid grid-cols-3 gap-2 text-sm">
          <Metric icon={Users} label={t('servers.players')}>
            {live?.players_online != null && live.players_max != null
              ? `${live.players_online} / ${live.players_max}`
              : '–'}
          </Metric>
          <Metric icon={Cpu} label={t('servers.cpu')}>
            {live?.cpu_percent != null ? `${Math.round(live.cpu_percent)} %` : '–'}
          </Metric>
          <Metric icon={MemoryStick} label={t('servers.ram')}>
            {live?.memory_used_mb != null ? formatMb(live.memory_used_mb) : '–'}
          </Metric>
        </dl>
        {live?.memory_used_mb != null && live.memory_limit_mb != null && live.memory_limit_mb > 0 && (
          <div
            role="progressbar"
            aria-label={t('servers.ram')}
            aria-valuemin={0}
            aria-valuemax={live.memory_limit_mb}
            aria-valuenow={live.memory_used_mb}
            className="h-1.5 overflow-hidden rounded-full bg-muted"
          >
            <div
              className="h-full bg-primary"
              style={{ width: `${Math.min(100, (live.memory_used_mb / live.memory_limit_mb) * 100)}%` }}
            />
          </div>
        )}
        {status === 'crashed' && <p className="text-sm text-muted-foreground">{t('servers.crashedHint')}</p>}
        {status === 'failed' && (
          <p className="text-sm text-muted-foreground">{t('servers.failedHint')}</p>
        )}
        {status === 'missing' && (
          <p className="text-sm text-muted-foreground">{t('servers.missingHint')}</p>
        )}
        {action.isError && (
          <Alert variant="destructive" role="alert">
            <AlertDescription>{errorMessage(t, action.error)}</AlertDescription>
          </Alert>
        )}
      </CardContent>

      {(showControls || showConsole || showPlayers || showFiles || showBackups || showSchedules || showSettings) && (
        <CardFooter className="flex-wrap gap-2">
          {showControls &&
            (canStart ? (
              <ActionButton
                label={t('servers.start')}
                icon={Play}
                loading={pending === 'start'}
                disabled={action.isPending}
                onClick={() => run('start')}
              />
            ) : (
              <>
                <ActionButton
                  label={t('servers.stop')}
                  icon={Square}
                  loading={pending === 'stop'}
                  disabled={action.isPending}
                  onClick={() => run('stop')}
                />
                <ActionButton
                  label={t('servers.restart')}
                  icon={RotateCw}
                  loading={pending === 'restart'}
                  disabled={action.isPending}
                  onClick={() => run('restart')}
                />
              </>
            ))}
          {showConsole && (
            <Button variant="outline" size="sm" render={<Link to={`/servers/${server.id}/console`} />}>
              <Terminal />
              {t('servers.console')}
            </Button>
          )}
          {showPlayers && (
            <Button variant="outline" size="sm" render={<Link to={`/servers/${server.id}/players`} />}>
              <UsersRound />
              {t('servers.playersPage')}
            </Button>
          )}
          {showFiles && (
            <Button variant="outline" size="sm" render={<Link to={`/servers/${server.id}/files`} />}>
              <FolderOpen />
              {t('servers.filesPage')}
            </Button>
          )}
          {showBackups && (
            <Button variant="outline" size="sm" render={<Link to={`/servers/${server.id}/backups`} />}>
              <Archive />
              {t('servers.backupsPage')}
            </Button>
          )}
          {showSchedules && (
            <Button variant="outline" size="sm" render={<Link to={`/servers/${server.id}/schedules`} />}>
              <CalendarClock />
              {t('servers.schedulesPage')}
            </Button>
          )}
          {showMods && (
            <Button variant="outline" size="sm" render={<Link to={`/servers/${server.id}/mods`} />}>
              <Package />
              {t('servers.modsPage')}
            </Button>
          )}
          {showConsole && (
            <Button variant="outline" size="sm" render={<Link to={`/servers/${server.id}/stats`} />}>
              <ChartLine />
              {t('servers.statsPage')}
            </Button>
          )}
          {showSettings && (
            <Button variant="outline" size="sm" render={<Link to={`/servers/${server.id}/settings`} />}>
              <Settings />
              {t('servers.settingsPage')}
            </Button>
          )}
        </CardFooter>
      )}

      {dialog === 'kill' && (
        <FormDialog
          title={t('servers.kill.title', { name: server.name })}
          description={t('servers.kill.description')}
          submitLabel={t('servers.kill.action')}
          destructive
          pending={action.isPending}
          error={action.isError ? errorMessage(t, action.error) : undefined}
          onSubmit={() => run('kill', close)}
          onClose={close}
        />
      )}
      {dialog === 'delete' && <DeleteServerDialog server={server} onClose={close} />}
      {dialog === 'permissions' && <PermissionsDialog server={server} onClose={close} />}
    </Card>
  )
}

function Metric(props: { icon: typeof Cpu; label: string; children: string }) {
  return (
    <div className="flex flex-col gap-0.5">
      <dt className="flex items-center gap-1 text-xs text-muted-foreground">
        <props.icon className="size-3" aria-hidden />
        {props.label}
      </dt>
      <dd className="font-medium tabular-nums">{props.children}</dd>
    </div>
  )
}

function ActionButton(props: {
  label: string
  icon: typeof Play
  loading: boolean
  disabled: boolean
  onClick: () => void
}) {
  const Icon = props.loading ? Loader2 : props.icon
  return (
    <Button variant="outline" size="sm" disabled={props.disabled} onClick={props.onClick}>
      <Icon className={props.loading ? 'animate-spin' : undefined} />
      {props.label}
    </Button>
  )
}

