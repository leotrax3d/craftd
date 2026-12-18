import { crashAdvice } from './crashAdvice'
import { useState } from 'react'
import {
  Archive,
  ChartLine,
  ChevronRight,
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
import { CreationProgressPanel } from './create/CreationProgressPanel'
import { PermissionsDialog } from './PermissionsDialog'
import { ServerIcon } from './ServerIcon'
import { StatusBadge } from './StatusBadge'

type DialogState = 'kill' | 'delete' | 'permissions' | null

const RUNNING: readonly ServerStatus[] = ['running', 'sleeping', 'starting', 'restarting']

export function ServerCard(props: {
  server: Server
  live?: ServerLive
  isAdmin: boolean
  detail?: boolean
  /** Set right after the create wizard. */
  onboarding?: { autostart: boolean; at: number }
}) {
  const { server, live, isAdmin, detail, onboarding } = props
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
  const showSettings =
    (server.permissions.includes('settings') || server.permissions.includes('backups')) && showConsole
  const showFiles = server.permissions.includes('files') && showConsole
  const showBackups = server.permissions.includes('backups') && showConsole
  const showMods = server.permissions.includes('settings') && showConsole
  const showKill = canControl && isRunning
  const showMenu = showKill || server.can_delete || isAdmin

  const sections = [
    { visible: showConsole, path: 'console', icon: Terminal, label: t('servers.console') },
    { visible: showPlayers, path: 'players', icon: UsersRound, label: t('servers.playersPage') },
    { visible: showFiles, path: 'files', icon: FolderOpen, label: t('servers.filesPage') },
    { visible: showBackups, path: 'backups', icon: Archive, label: t('servers.backupsPage') },
    { visible: showMods, path: 'mods', icon: Package, label: t('servers.modsPage') },
    { visible: showConsole, path: 'stats', icon: ChartLine, label: t('servers.statsPage') },
    { visible: showSettings, path: 'settings', icon: Settings, label: t('servers.settingsPage') },
  ]

  return (
    <Card className={detail ? undefined : 'group relative transition-colors hover:bg-muted/70 focus-within:ring-2 focus-within:ring-ring'}>
      <CardHeader>
        <CardTitle className="flex flex-wrap items-center gap-2">
          <ServerIcon server={server} className={detail ? 'size-12' : undefined} />
          {detail ? (
            <h1 className="truncate text-xl">{server.name}</h1>
          ) : (
            <Link to={`/servers/${server.id}`} className="truncate outline-none after:absolute after:inset-0 after:z-10">
              {server.name}
            </Link>
          )}
          <StatusBadge status={status} />
        </CardTitle>
        <CardDescription>
          {t(`servers.types.${server.type}`)} {server.version} · {t('servers.port', { port: server.port })}
        </CardDescription>
        {!detail && <CardAction><ChevronRight aria-hidden className="size-5 text-muted-foreground transition-transform group-hover:translate-x-0.5" /></CardAction>}
        {detail && showMenu && (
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
            aria-valuetext={formatMb(live.memory_used_mb)}
            className="h-1.5 overflow-hidden rounded-full bg-muted"
          >
            <div
              className="h-full bg-primary"
              style={{ width: `${Math.min(100, (live.memory_used_mb / live.memory_limit_mb) * 100)}%` }}
            />
          </div>
        )}
        {detail && <CreationProgressPanel status={status} onboarding={onboarding} />}
        {status === 'crashed' && (
          <div className="space-y-1">
            <p className="text-sm text-muted-foreground">{t('servers.crashedHint')}</p>
            {server.crash_reason && crashAdvice(server.crash_reason).map(key => (
              <p key={key} className="text-sm">{t("crashAdvice." + key)}</p>
            ))}
            {server.crash_reason && (
              <pre
                aria-label={t('servers.crashReason')}
                className="max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-md bg-muted p-2 text-xs"
              >
                {server.crash_reason}
              </pre>
            )}
          </div>
        )}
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

      {detail && (showControls || showConsole) && (
        <CardFooter className="flex-col items-stretch gap-4">
          {showControls && (
            <div className="flex flex-wrap gap-2">
              {canStart ? (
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
              )}
            </div>
          )}
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-3 lg:grid-cols-4">
            {sections.filter((item) => item.visible).map(({ path, icon: Icon, label }) => (
              <Link
                key={path}
                to={`/servers/${server.id}/${path}`}
                className="flex min-h-20 flex-col items-center justify-center gap-2 rounded-lg border bg-card p-2 text-center font-medium transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring"
              >
                <Icon className="size-5" aria-hidden />
                {label}
              </Link>
            ))}
          </div>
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

