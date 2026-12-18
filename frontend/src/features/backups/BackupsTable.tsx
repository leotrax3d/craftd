import { Download, History, Loader2, MoreVertical, Trash2, TriangleAlert } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import type { BackupItem } from '@/api/types/BackupItem'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { formatBytes } from '@/features/files/paths'
import { downloadUrl } from './api'

/**
 * Backups of one server or of all. `busyServers` are servers with a job
 * running: restoring or deleting is not offered for them.
 */
export function BackupsTable(props: {
  backups: BackupItem[]
  showServer: boolean
  busyServers: ReadonlySet<string>
  onRestore: (backup: BackupItem) => void
  onDelete: (backup: BackupItem) => void
}) {
  const { t, i18n } = useTranslation()
  const timeFormat = new Intl.DateTimeFormat(i18n.resolvedLanguage, {
    dateStyle: 'short',
    timeStyle: 'short',
  })

  return (
    <div className="rounded-lg border">
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>{t('backups.table.created')}</TableHead>
            {props.showServer && <TableHead>{t('backups.table.server')}</TableHead>}
            <TableHead className="hidden sm:table-cell">{t('backups.table.type')}</TableHead>
            <TableHead className="hidden sm:table-cell">{t('backups.table.size')}</TableHead>
            <TableHead>{t('backups.table.status')}</TableHead>
            <TableHead className="w-12">
              <span className="sr-only">{t('backups.table.actions')}</span>
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {props.backups.length === 0 && (
            <TableRow>
              <TableCell colSpan={props.showServer ? 6 : 5} className="text-muted-foreground">
                {t('backups.empty')}
              </TableCell>
            </TableRow>
          )}
          {props.backups.map((b) => {
            const busy = props.busyServers.has(b.server_id) || b.status === 'running'
            const label = `${b.server_name} ${timeFormat.format(new Date(b.created_at * 1000))}`
            return (
              <TableRow key={b.id}>
                <TableCell className="whitespace-nowrap">
                  {timeFormat.format(new Date(b.created_at * 1000))}
                </TableCell>
                {props.showServer && (
                  <TableCell>
                    <Link to={`/servers/${b.server_id}/backups`} className="hover:underline">
                      {b.server_name}
                    </Link>
                  </TableCell>
                )}
                <TableCell className="hidden sm:table-cell">
                  {t(`backups.kind.${b.kind}`)}
                  {b.created_by && <span className="text-muted-foreground"> · {b.created_by}</span>}
                </TableCell>
                <TableCell className="hidden whitespace-nowrap tabular-nums sm:table-cell">
                  {b.status === 'complete' ? formatBytes(b.size_bytes) : '–'}
                </TableCell>
                <TableCell>
                  <StatusCell backup={b} />
                </TableCell>
                <TableCell>
                  <DropdownMenu>
                    <DropdownMenuTrigger
                      render={
                        <Button
                          variant="ghost"
                          size="icon"
                          aria-label={t('backups.table.menu', { name: label })}
                        />
                      }
                    >
                      <MoreVertical />
                    </DropdownMenuTrigger>
                    <DropdownMenuContent align="end">
                      {b.status === 'complete' && (
                        <DropdownMenuItem
                          onClick={() => window.location.assign(downloadUrl(b.server_id, b.id))}
                        >
                          <Download />
                          {t('backups.download')}
                        </DropdownMenuItem>
                      )}
                      {b.status === 'complete' && (
                        <DropdownMenuItem disabled={busy} onClick={() => props.onRestore(b)}>
                          <History />
                          {t('backups.restore.action')}
                        </DropdownMenuItem>
                      )}
                      {b.status === 'complete' && <DropdownMenuSeparator />}
                      <DropdownMenuItem
                        variant="destructive"
                        disabled={busy}
                        onClick={() => props.onDelete(b)}
                      >
                        <Trash2 />
                        {t('backups.delete.action')}
                      </DropdownMenuItem>
                    </DropdownMenuContent>
                  </DropdownMenu>
                </TableCell>
              </TableRow>
            )
          })}
        </TableBody>
      </Table>
    </div>
  )
}

function StatusCell({ backup }: { backup: BackupItem }) {
  const { t } = useTranslation()
  if (backup.status === 'running') {
    return (
      <Badge variant="secondary">
        <Loader2 className="animate-spin" aria-hidden />
        {t('backups.status.running')}
      </Badge>
    )
  }
  if (backup.status === 'failed') {
    return (
      <div className="flex flex-col items-start gap-0.5">
        <Badge variant="destructive">
          <TriangleAlert aria-hidden />
          {t('backups.status.failed')}
        </Badge>
        {backup.error && (
          <span className="text-xs text-muted-foreground">
            {t(`backups.errors.${backup.error}`, { defaultValue: t('backups.errors.unknown') })}
          </span>
        )}
      </div>
    )
  }
  return (
    <div className="flex flex-col items-start gap-0.5">
      <Badge variant="secondary">{t('backups.status.complete')}</Badge>
      {backup.error && (
        <span className="flex items-center gap-1 text-xs text-amber-600 dark:text-amber-400">
          <TriangleAlert className="size-3" aria-hidden />
          {t(`backups.warnings.${backup.error}`, { defaultValue: t('backups.warnings.unknown') })}
        </span>
      )}
    </div>
  )
}
