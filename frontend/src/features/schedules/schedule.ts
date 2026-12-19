import type { AnnounceTexts } from '@/api/types/AnnounceTexts'
import type { Frequency } from '@/api/types/Frequency'
import type { ScheduleKind } from '@/api/types/ScheduleKind'
import type { ScheduleRequest } from '@/api/types/ScheduleRequest'
import type { ScheduleView } from '@/api/types/ScheduleView'

/** Same limits as the backend; it checks everything again. */
export const INTERVAL_MAX_HOURS = 720
export const KEEP_MAX = 1000
export const TEXT_MAX_CHARS = 200
export const CRASH_ATTEMPTS_MAX = 20
export const CRASH_WINDOW_MAX_MIN = 1440

export const KINDS: readonly ScheduleKind[] = ['restart', 'backup', 'command']
export const FREQUENCIES: readonly Frequency[] = ['daily', 'weekly', 'interval', 'cron']

/** What the schedule dialog edits. Numbers are text until they are validated. */
export interface ScheduleForm {
  kind: ScheduleKind
  enabled: boolean
  frequency: Frequency
  /** `HH:MM` in `timezone`. */
  time: string
  /** 0 = Monday ... 6 = Sunday. */
  weekday: number
  intervalHours: string
  cron: string
  /** IANA name such as `Europe/Berlin`. */
  timezone: string
  keepLast: string
  restartAfterBackup: boolean
  command: string
  announce: boolean
  tenMin: string
  oneMin: string
  tenSec: string
}

/** The browser's IANA time zone, `UTC` if it cannot tell. */
export function browserTimeZone(): string {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
  } catch {
    return 'UTC'
  }
}

/** Zone names for the suggestions; the server accepts any IANA name. */
export function timeZoneNames(current: string): string[] {
  let names: string[] = []
  try {
    names = Intl.supportedValuesOf('timeZone')
  } catch {
    // Old browsers: the typed name is still validated by the server.
  }
  return [...new Set(['UTC', current, ...names])]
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

/** A new schedule: restarts at 04:00 every day, backups at 03:00, and so on. */
export function newForm(
  kind: ScheduleKind,
  timezone: string,
  texts: readonly [string, string, string],
): ScheduleForm {
  return {
    kind,
    enabled: true,
    frequency: 'daily',
    time: kind === 'backup' ? '03:00' : '04:00',
    weekday: 0,
    intervalHours: kind === 'backup' ? '24' : '6',
    cron: kind === 'command' ? '*/30 * * * *' : '0 4 * * *',
    timezone,
    keepLast: '7',
    restartAfterBackup: false,
    command: '',
    announce: kind === 'restart',
    tenMin: texts[0],
    oneMin: texts[1],
    tenSec: texts[2],
  }
}

/** The form for a stored schedule; texts without a custom value use the defaults. */
export function toForm(view: ScheduleView, texts: readonly [string, string, string]): ScheduleForm {
  return {
    kind: view.kind,
    enabled: view.enabled,
    frequency: view.frequency,
    time: minutesToTime(view.minute_of_day),
    weekday: view.weekday,
    intervalHours: String(view.interval_hours),
    cron: view.cron ?? '',
    timezone: view.timezone,
    keepLast: String(view.keep_last),
    restartAfterBackup: view.restart_after_backup,
    command: view.command ?? '',
    announce: view.announce,
    tenMin: view.messages.ten_min ?? texts[0],
    oneMin: view.messages.one_min ?? texts[1],
    tenSec: view.messages.ten_sec ?? texts[2],
  }
}

/** The request that stores a schedule as it is (used to pause and resume). */
export function viewToRequest(view: ScheduleView, enabled: boolean): ScheduleRequest {
  return {
    kind: view.kind,
    enabled,
    frequency: view.frequency,
    minute_of_day: view.minute_of_day,
    weekday: view.weekday,
    interval_hours: view.interval_hours,
    cron: view.cron ?? undefined,
    timezone: view.timezone,
    keep_last: view.keep_last,
    restart_after_backup: view.restart_after_backup,
    command: view.command ?? undefined,
    announce: view.announce,
    messages: view.kind === 'restart' ? view.messages : undefined,
  }
}

/** Whole numbers only: `Number('1e1')` or `Number('')` must not slip through. */
function parseInteger(text: string, min: number, max: number): number | null {
  if (!/^\d{1,5}$/.test(text.trim())) return null
  const n = Number(text)
  return n >= min && n <= max ? n : null
}

export type ScheduleProblem = 'time' | 'interval' | 'keep' | 'cron' | 'timezone' | 'command' | 'text'

function text(value: string): string | null | undefined {
  const trimmed = value.trim()
  if (trimmed === '') return null
  return [...trimmed].length > TEXT_MAX_CHARS ? undefined : trimmed
}

/** Validates the form like the backend does and builds the request. */
export function toRequest(form: ScheduleForm): { request: ScheduleRequest } | { problem: ScheduleProblem } {
  const minutes = timeToMinutes(form.time)
  if (form.frequency !== 'cron' && form.frequency !== 'interval' && minutes === null)
    return { problem: 'time' }
  const interval = parseInteger(form.intervalHours, 1, INTERVAL_MAX_HOURS)
  if (form.frequency === 'interval' && interval === null) return { problem: 'interval' }
  const keep = parseInteger(form.keepLast, 1, KEEP_MAX)
  if (form.kind === 'backup' && keep === null) return { problem: 'keep' }
  const cron = form.cron.trim().split(/\s+/).filter(Boolean)
  if (form.frequency === 'cron' && cron.length !== 5) return { problem: 'cron' }
  const timezone = form.timezone.trim()
  if (timezone === '') return { problem: 'timezone' }
  const command = form.command.trim()
  if (form.kind === 'command' && command === '') return { problem: 'command' }

  let messages: AnnounceTexts | undefined
  if (form.kind === 'restart') {
    const texts = [text(form.tenMin), text(form.oneMin), text(form.tenSec)]
    if (texts.includes(undefined)) return { problem: 'text' }
    messages = {
      ten_min: texts[0] ?? null,
      one_min: texts[1] ?? null,
      ten_sec: texts[2] ?? null,
    }
  }
  return {
    request: {
      kind: form.kind,
      enabled: form.enabled,
      frequency: form.frequency,
      minute_of_day: minutes ?? 0,
      weekday: form.weekday,
      interval_hours: interval ?? 24,
      cron: form.frequency === 'cron' ? cron.join(' ') : undefined,
      timezone,
      keep_last: keep ?? 7,
      restart_after_backup: form.kind === 'backup' && form.restartAfterBackup,
      command: form.kind === 'command' ? command : undefined,
      announce: form.kind === 'restart' && form.announce,
      messages,
    },
  }
}
