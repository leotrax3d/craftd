import { useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import type { HeatmapCell } from '@/api/types/HeatmapCell'
import { formatNumber, heatLevel, heatmapGrid, HOURS } from './format'

/** Short weekday names, Monday first. 2024-01-01 was a Monday. */
function weekdayNames(language: string): string[] {
  const fmt = new Intl.DateTimeFormat(language, { weekday: 'short', timeZone: 'UTC' })
  return Array.from({ length: 7 }, (_, i) => fmt.format(new Date(Date.UTC(2024, 0, 1 + i))))
}

export function Heatmap({ cells }: { cells: HeatmapCell[] }) {
  const { t, i18n } = useTranslation()
  const grid = useMemo(() => heatmapGrid(cells), [cells])
  const days = useMemo(() => weekdayNames(i18n.language), [i18n.language])
  const max = Math.max(0, ...cells.map((c) => c.avg))
  return (
    <div className="overflow-x-auto">
      <div className="grid min-w-[28rem] gap-0.5" style={{ gridTemplateColumns: `2.5rem repeat(${HOURS}, 1fr)` }}>
        <span />
        {Array.from({ length: HOURS }, (_, h) => (
          <span key={h} className="text-center text-[10px] text-muted-foreground">
            {h % 3 === 0 ? h : ''}
          </span>
        ))}
        {grid.map((row, day) => (
          <div key={day} className="contents">
            <span className="pr-1 text-right text-xs leading-5 text-muted-foreground">{days[day]}</span>
            {row.map((cell, hour) => (
              <div
                key={hour}
                className="h-5 rounded-[3px] bg-emerald-500"
                style={{ opacity: cell ? heatLevel(cell.avg, max) : 0.06 }}
                title={
                  cell
                    ? `${days[day]} ${hour}:00 · ${t('stats.avg')} ${formatNumber(cell.avg)} · ${t('stats.peak')} ${formatNumber(cell.peak)}`
                    : undefined
                }
              />
            ))}
          </div>
        ))}
      </div>
    </div>
  )
}
