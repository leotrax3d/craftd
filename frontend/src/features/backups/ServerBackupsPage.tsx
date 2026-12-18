import { BackupExclusions } from './BackupExclusions'
import { useEffect, useRef, useState } from 'react'
import { Archive, ArrowLeft, Loader2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link, useParams } from 'react-router-dom'
import type { BackupItem } from '@/api/types/BackupItem'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { errorMessage } from '@/features/auth/errors'
import { SchedulesPanel } from '@/features/schedules/SchedulesPanel'
import { useServers, useServersLive } from '@/features/servers/api'
import { StatusBadge } from '@/features/servers/StatusBadge'
import { useQueryClient } from '@tanstack/react-query'
import { useCreateBackup, useServerBackups } from './api'
import { DeleteBackupDialog, RestoreDialog } from './BackupDialogs'
import { BackupsTable } from './BackupsTable'
import { JobProgress } from './JobProgress'

export default function ServerBackupsPage() {
  const { id = '' } = useParams()
  return <ServerBackups key={id} id={id} />
}

type Dialog = { kind: 'restore' | 'delete'; backup: BackupItem } | null

function ServerBackups({ id }: { id: string }) {
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const servers = useServers()
  const live = useServersLive()
  const backups = useServerBackups(id)
  const create = useCreateBackup()
  const [dialog, setDialog] = useState<Dialog>(null)

  const server = servers.data?.find((s) => s.id === id)
  const status = live.data?.find((l) => l.id === id)?.status ?? server?.status
  const data = backups.data
  const job = data?.job ?? null
  const running = status === 'running' || status === 'sleeping' || status === 'starting'

  // A finished restore changes the server's state (stopped, started again).
  const hadJob = useRef(false)
  useEffect(() => {
    if (hadJob.current && !job) void queryClient.invalidateQueries({ queryKey: ['servers'] })
    hadJob.current = job !== null
  }, [job, queryClient])

  const last = data?.last_job
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="ghost" size="icon" render={<Link to={`/servers/${id}`} />} aria-label={t('serverUi.back')}>
          <ArrowLeft />
        </Button>
        <h1 className="truncate text-2xl font-semibold tracking-tight">
          {t('backups.title', { name: server?.name ?? '' })}
        </h1>
        {status && <StatusBadge status={status} />}
        <Button
          className="ml-auto"
          disabled={create.isPending || job !== null}
          onClick={() => create.mutate(id)}
        >
          {create.isPending ? <Loader2 className="animate-spin" /> : <Archive />}
          {t('backups.create')}
        </Button>
      </div>

      {(backups.isError || create.isError) && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, backups.error ?? create.error)}</AlertDescription>
        </Alert>
      )}
      {backups.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}
      {job && <JobProgress job={job} />}
      {!job && last?.kind === 'restore' && (
        <Alert variant={last.ok ? 'default' : 'destructive'} role={last.ok ? 'status' : 'alert'}>
          <AlertDescription>
            {last.ok
              ? t('backups.restore.done')
              : t('backups.restore.failed', {
                  reason: t(`backups.errors.${last.error}`, { defaultValue: t('backups.errors.unknown') }),
                })}
            {last.ok &&
              last.error &&
              ` ${t(`backups.warnings.${last.error}`, { defaultValue: t('backups.warnings.unknown') })}`}
          </AlertDescription>
        </Alert>
      )}

      {data && (
        <>
          <BackupsTable
            backups={data.backups}
            showServer={false}
            busyServers={new Set(job ? [id] : [])}
            onRestore={(backup) => setDialog({ kind: 'restore', backup })}
            onDelete={(backup) => setDialog({ kind: 'delete', backup })}
          />
          <SchedulesPanel serverId={id} kinds={['backup']} title={t('backups.schedule.title')} />
          <BackupExclusions id={id} />
        </>
      )}

      {dialog?.kind === 'restore' && (
        <RestoreDialog backup={dialog.backup} running={running} onClose={() => setDialog(null)} />
      )}
      {dialog?.kind === 'delete' && (
        <DeleteBackupDialog backup={dialog.backup} onClose={() => setDialog(null)} />
      )}
    </div>
  )
}
