import type { HeatmapCell } from '@/api/types/HeatmapCell'

/** Whether a series has any value. */
export function hasData(...columns: (number | null)[][]): boolean {
  return columns.some((c) => c.some((v) => v !== null))
}

/** "1.5 GB" / "768 MB". */
export function formatMegabytes(mb: number): string {
  if (mb >= 1024 * 1024) return `${(mb / 1024 / 1024).toFixed(1)} TB`
  if (mb >= 1024) return `${(mb / 1024).toFixed(1)} GB`
  return `${Math.round(mb)} MB`
}

/** "1.2 MB/s" / "340 KB/s" / "12 B/s". */
export function formatRate(bytesPerSecond: number): string {
  if (bytesPerSecond >= 1024 * 1024) return `${(bytesPerSecond / 1024 / 1024).toFixed(1)} MB/s`
  if (bytesPerSecond >= 1024) return `${Math.round(bytesPerSecond / 1024)} KB/s`
  return `${Math.round(bytesPerSecond)} B/s`
}

/** "3 h 20 min" / "45 min" / "30 s". */
export function formatDuration(seconds: number): string {
  if (seconds < 60) return `${Math.max(0, Math.round(seconds))} s`
  const minutes = Math.round(seconds / 60)
  if (minutes < 60) return `${minutes} min`
  const hours = Math.floor(minutes / 60)
  if (hours < 100) return minutes % 60 === 0 ? `${hours} h` : `${hours} h ${minutes % 60} min`
  return `${hours} h`
}

/** Number with at most one decimal, without a trailing ".0". */
export function formatNumber(value: number): string {
  return String(Number(value.toFixed(1)))
}

export const WEEKDAYS = 7
export const HOURS = 24

/** 7x24 grid of average players (Monday first); `null` where nothing was measured. */
export function heatmapGrid(cells: HeatmapCell[]): (HeatmapCell | null)[][] {
  const grid: (HeatmapCell | null)[][] = Array.from({ length: WEEKDAYS }, () =>
    Array.from({ length: HOURS }, () => null),
  )
  for (const cell of cells) {
    if (cell.weekday < WEEKDAYS && cell.hour < HOURS) grid[cell.weekday][cell.hour] = cell
  }
  return grid
}

/** Opacity of a cell: faint for little activity, up to full for the busiest hour. */
export function heatLevel(avg: number, max: number): number {
  if (max <= 0 || avg <= 0) return 0.06
  return 0.15 + 0.85 * Math.min(1, avg / max)
}

/** The y axis ceiling for a chart whose values reach `max`: a round number above it. */
export function niceCeil(max: number): number {
  if (max <= 0) return 1
  const magnitude = 10 ** Math.floor(Math.log10(max))
  for (const step of [1, 2, 2.5, 5, 10]) {
    if (max <= step * magnitude) return step * magnitude
  }
  return 10 * magnitude
}
