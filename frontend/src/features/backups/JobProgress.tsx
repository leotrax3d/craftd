import { Loader2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { JobView } from '@/api/types/JobView'
import { formatBytes } from '@/features/files/paths'
import { hasByteProgress, percent } from './progress'

/** What a running backup or restore is doing, with a bar while bytes are processed. */
export function JobProgress({ job, serverName }: { job: JobView; serverName?: string }) {
  const { t } = useTranslation()
  const pct = hasByteProgress(job.phase) ? percent(job) : null
  const label = t(`backups.job.${job.kind}`)
  return (
    <div className="flex flex-col gap-1.5 rounded-lg border p-3" aria-live="polite">
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <Loader2 className="size-4 animate-spin" aria-hidden />
        <span className="font-medium">{serverName ? `${serverName}: ${label}` : label}</span>
        <span className="text-muted-foreground">{t(`backups.phase.${job.phase}`)}</span>
        {hasByteProgress(job.phase) && (
          <span className="ml-auto tabular-nums text-muted-foreground">
            {formatBytes(job.bytes_done)}
            {job.bytes_total ? ` / ${formatBytes(job.bytes_total)}` : ''}
          </span>
        )}
      </div>
      {pct !== null && (
        <div
          role="progressbar"
          aria-label={label}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={pct}
          className="h-1.5 overflow-hidden rounded-full bg-muted"
        >
          <div className="h-full bg-primary transition-[width]" style={{ width: `${pct}%` }} />
        </div>
      )}
    </div>
  )
}
