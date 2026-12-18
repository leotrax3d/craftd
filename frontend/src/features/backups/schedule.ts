import type { Frequency } from '@/api/types/Frequency'
import type { ScheduleRequest } from '@/api/types/ScheduleRequest'
import type { ScheduleView } from '@/api/types/ScheduleView'

/** What the schedule form edits. "off" keeps the other values for later. */
export type ScheduleMode = 'off' | Frequency

export interface ScheduleForm {
  mode: ScheduleMode
  /** `HH:MM` in the browser's time zone. */
  time: string
  /** 0 = Monday ... 6 = Sunday. */
  weekday: number
  intervalHours: string
  keepLast: string
}

export const INTERVAL_MAX_HOURS = 720
export const KEEP_MAX = 1000
const DAY = 1440

/** The browser's offset from UTC in minutes east (UTC+2 is 120). */
export function browserOffsetMin(date = new Date()): number {
  return -date.getTimezoneOffset() || 0
}

export function minutesToTime(minutes: number): string {
  const h = Math.floor(minutes / 60)
  const m = minutes % 60
  return `${String(h).padStart(2, '0')}:${String(m).padStart(2, '0')}`
}

/** `HH:MM` to minutes after midnight, or `null` if it is not a time. */
export function timeToMinutes(time: string): number | null {
  const match = /^([01]\d|2[0-3]):([0-5]\d)$/.exec(time)
  return match ? Number(match[1]) * 60 + Number(match[2]) : null
}

/** `UTC+2`, `UTC-3:30`. */
export function formatOffset(offsetMin: number): string {
  const sign = offsetMin < 0 ? '-' : '+'
  const abs = Math.abs(offsetMin)
  const minutes = abs % 60
  return `UTC${sign}${Math.floor(abs / 60)}${minutes ? `:${String(minutes).padStart(2, '0')}` : ''}`
}

const mod = (n: number, m: number) => ((n % m) + m) % m

/**
 * The form for a stored schedule, with its time of day shown in the
 * browser's time zone. The stored time zone can differ (the schedule was
 * saved elsewhere); the weekday moves along when the shift crosses midnight.
 */
export function toForm(view: ScheduleView, browserOffset: number): ScheduleForm {
  const shifted = view.minute_of_day + (browserOffset - view.utc_offset_min)
  const dayShift = Math.floor(shifted / DAY)
  return {
    mode: view.enabled ? view.frequency : 'off',
    time: minutesToTime(mod(shifted, DAY)),
    weekday: mod(view.weekday + dayShift, 7),
    intervalHours: String(view.interval_hours),
    keepLast: String(view.keep_last),
  }
}

/** Whole numbers only: `Number('1e1')` or `Number('')` must not slip through. */
function parseInteger(text: string, min: number, max: number): number | null {
  if (!/^\d{1,5}$/.test(text.trim())) return null
  const n = Number(text)
  return n >= min && n <= max ? n : null
}

export type ScheduleProblem = 'time' | 'interval' | 'keep'

/** Validates the form like the backend does and builds the request. */
export function toRequest(
  form: ScheduleForm,
  browserOffset: number,
): { request: ScheduleRequest } | { problem: ScheduleProblem } {
  const minutes = timeToMinutes(form.time)
  if (minutes === null) return { problem: 'time' }
  const interval = parseInteger(form.intervalHours, 1, INTERVAL_MAX_HOURS)
  if (interval === null) return { problem: 'interval' }
  const keep = parseInteger(form.keepLast, 1, KEEP_MAX)
  if (keep === null) return { problem: 'keep' }
  return {
    request: {
      enabled: form.mode !== 'off',
      // "off" still has to carry a valid frequency.
      frequency: form.mode === 'off' ? 'daily' : form.mode,
      minute_of_day: minutes,
      weekday: form.weekday,
      interval_hours: interval,
      utc_offset_min: browserOffset,
      keep_last: keep,
    },
  }
}
