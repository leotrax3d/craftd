import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { BackupItem } from '@/api/types/BackupItem'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { errorMessage } from '@/features/auth/errors'
import { useMe } from '@/features/auth/api'
import { useServersLive } from '@/features/servers/api'
import { useAllBackups } from './api'
import { BackupDirCard } from './BackupDirCard'
import { DeleteBackupDialog, RestoreDialog } from './BackupDialogs'
import { BackupsTable } from './BackupsTable'
import { JobProgress } from './JobProgress'

type Dialog = { kind: 'restore' | 'delete'; backup: BackupItem } | null

/** All backups the user may manage, across servers. */
export default function BackupsPage() {
  const { t } = useTranslation()
  const { data: me } = useMe()
  const all = useAllBackups()
  const live = useServersLive()
  const [dialog, setDialog] = useState<Dialog>(null)

  const busyServers = new Set(all.data?.jobs.map((j) => j.server_id))
  const restoreStatus = dialog ? live.data?.find((l) => l.id === dialog.backup.server_id)?.status : undefined
  const running = restoreStatus === 'running' || restoreStatus === 'sleeping' || restoreStatus === 'starting'

  return (
    <div className="flex flex-col gap-4">
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">{t('pages.backups.title')}</h1>
        <p className="text-muted-foreground">{t('pages.backups.description')}</p>
      </div>

      {all.isError && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, all.error)}</AlertDescription>
        </Alert>
      )}
      {all.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}
      {all.data?.jobs.map((job) => (
        <JobProgress key={job.server_id} job={job} serverName={job.server_name} />
      ))}
      {all.data && (
        <BackupsTable
          backups={all.data.backups}
          showServer
          busyServers={busyServers}
          onRestore={(backup) => setDialog({ kind: 'restore', backup })}
          onDelete={(backup) => setDialog({ kind: 'delete', backup })}
        />
      )}
      {me?.role === 'admin' && <BackupDirCard />}

      {dialog?.kind === 'restore' && (
        <RestoreDialog backup={dialog.backup} running={running} onClose={() => setDialog(null)} />
      )}
      {dialog?.kind === 'delete' && (
        <DeleteBackupDialog backup={dialog.backup} onClose={() => setDialog(null)} />
      )}
    </div>
  )
}
