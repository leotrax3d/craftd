import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { BackupItem } from '@/api/types/BackupItem'
import { FormDialog } from '@/components/FormDialog'
import { Checkbox } from '@/components/ui/checkbox'
import { Label } from '@/components/ui/label'
import { errorMessage } from '@/features/auth/errors'
import { useDeleteBackup, useRestoreBackup } from './api'

function when(language: string | undefined, backup: BackupItem): string {
  return new Intl.DateTimeFormat(language, {
    dateStyle: 'medium',
    timeStyle: 'short',
  }).format(new Date(backup.created_at * 1000))
}

/** Restoring replaces the server's files, so it has to be confirmed explicitly. */
export function RestoreDialog(props: {
  backup: BackupItem
  /** The server is running now (it will be stopped). */
  running: boolean
  onClose: () => void
}) {
  const { t, i18n } = useTranslation()
  const restore = useRestoreBackup()
  const [understood, setUnderstood] = useState(false)
  const [startAfter, setStartAfter] = useState(props.running)
  const [missing, setMissing] = useState(false)

  const submit = () => {
    if (!understood) {
      setMissing(true)
      return
    }
    restore.mutate(
      { serverId: props.backup.server_id, backupId: props.backup.id, startAfter },
      { onSuccess: props.onClose },
    )
  }
  return (
    <FormDialog
      title={t('backups.restore.title', { name: props.backup.server_name })}
      description={t('backups.restore.description', { date: when(i18n.resolvedLanguage, props.backup) }) + (props.backup.kind === 'scheduled' ? ' ' + t('backupExclusions.restore') : '')}
      submitLabel={t('backups.restore.submit')}
      destructive
      pending={restore.isPending}
      error={
        restore.isError
          ? errorMessage(t, restore.error)
          : missing
            ? t('backups.restore.confirmRequired')
            : undefined
      }
      onSubmit={submit}
      onClose={props.onClose}
    >
      {props.running && (
        <p className="text-sm text-muted-foreground">{t('backups.restore.willStop')}</p>
      )}
      <div className="flex items-start gap-2">
        <Checkbox
          id="restore-understood"
          checked={understood}
          onCheckedChange={(c) => setUnderstood(c === true)}
          className="mt-0.5"
        />
        <Label htmlFor="restore-understood" className="font-normal">
          {t('backups.restore.understood')}
        </Label>
      </div>
      <div className="flex items-start gap-2">
        <Checkbox
          id="restore-start"
          checked={startAfter}
          onCheckedChange={(c) => setStartAfter(c === true)}
          className="mt-0.5"
        />
        <Label htmlFor="restore-start" className="font-normal">
          {t('backups.restore.startAfter')}
        </Label>
      </div>
      <p className="text-xs text-muted-foreground">{t('backups.restore.safetyCopy')}</p>
    </FormDialog>
  )
}

export function DeleteBackupDialog(props: { backup: BackupItem; onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const remove = useDeleteBackup()
  return (
    <FormDialog
      title={t('backups.delete.title')}
      description={t('backups.delete.description', {
        name: props.backup.server_name,
        date: when(i18n.resolvedLanguage, props.backup),
      })}
      submitLabel={t('backups.delete.action')}
      destructive
      pending={remove.isPending}
      error={remove.isError ? errorMessage(t, remove.error) : undefined}
      onSubmit={() =>
        remove.mutate(
          { serverId: props.backup.server_id, backupId: props.backup.id },
          { onSuccess: props.onClose },
        )
      }
      onClose={props.onClose}
    />
  )
}
