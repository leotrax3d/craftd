import { useTranslation } from 'react-i18next'
import type { UptimeSegment } from '@/api/types/UptimeSegment'
import type { UptimeState } from '@/api/types/UptimeState'
import { cn } from '@/lib/utils'

const COLORS: Record<UptimeState, string> = {
  running: 'bg-emerald-500',
  sleeping: 'bg-sky-400',
  stopped: 'bg-muted-foreground/40',
  crashed: 'bg-destructive',
}

const STATES: readonly UptimeState[] = ['running', 'sleeping', 'stopped', 'crashed']

const dateTime = (ts: number) =>
  new Date(ts * 1000).toLocaleString(undefined, { dateStyle: 'short', timeStyle: 'short' })

interface Props {
  segments: UptimeSegment[]
  /** First and last second shown. */
  from: number
  to: number
  percent: number | null
}

export function UptimeBar({ segments, from, to, percent }: Props) {
  const { t } = useTranslation()
  const span = Math.max(1, to - from)
  const present = STATES.filter((s) => segments.some((seg) => seg.state === s))
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-baseline justify-between gap-2">
        <span className="text-sm font-medium">{t('stats.uptime')}</span>
        {percent !== null && <span className="text-sm tabular-nums">{percent.toFixed(1)} %</span>}
      </div>
      <div className="relative h-3 overflow-hidden rounded-full bg-muted">
        {segments.map((seg) => (
          <div
            key={`${seg.from}-${seg.state}`}
            className={cn('absolute inset-y-0', COLORS[seg.state])}
            style={{
              left: `${((seg.from - from) / span) * 100}%`,
              width: `${((seg.to - seg.from) / span) * 100}%`,
            }}
            title={`${t(`servers.status.${seg.state}`)}: ${dateTime(seg.from)} - ${dateTime(seg.to)}`}
          />
        ))}
      </div>
      {present.length > 0 && (
        <div className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">
          {present.map((s) => (
            <span key={s} className="flex items-center gap-1.5">
              <span className={cn('size-2 rounded-full', COLORS[s])} />
              {t(`servers.status.${s}`)}
            </span>
          ))}
        </div>
      )}
    </div>
  )
}
