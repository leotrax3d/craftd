import { describe, expect, it } from 'vitest'
import type { ScheduleView } from '@/api/types/ScheduleView'
import {
  minutesToTime,
  newForm,
  timeToMinutes,
  toForm,
  toRequest,
  viewToRequest,
  type ScheduleForm,
} from './schedule'

const DEFAULTS = ['ten', 'one', 'sec'] as const

const view = (patch: Partial<ScheduleView> = {}): ScheduleView => ({
  id: 1,
  kind: 'restart',
  enabled: true,
  frequency: 'weekly',
  minute_of_day: 255,
  weekday: 2,
  interval_hours: 24,
  cron: null,
  timezone: 'Europe/Berlin',
  keep_last: 7,
  restart_after_backup: false,
  command: null,
  announce: true,
  messages: { ten_min: 'custom', one_min: null, ten_sec: null },
  next_run_at: null,
  last_run_at: null,
  runs: [],
  ...patch,
})

const form = (patch: Partial<ScheduleForm> = {}): ScheduleForm => ({
  ...newForm('restart', 'Europe/Berlin', DEFAULTS),
  ...patch,
})

describe('time helpers', () => {
  it('converts between minutes and HH:MM', () => {
    expect(minutesToTime(0)).toBe('00:00')
    expect(minutesToTime(1439)).toBe('23:59')
    expect(timeToMinutes('04:15')).toBe(255)
    expect(timeToMinutes('24:00')).toBeNull()
    expect(timeToMinutes('4:00')).toBeNull()
  })
})

describe('toForm', () => {
  it('keeps the stored zone and fills default texts', () => {
    const f = toForm(view(), DEFAULTS)
    expect(f.timezone).toBe('Europe/Berlin')
    expect(f.time).toBe('04:15')
    expect(f.tenMin).toBe('custom')
    expect(f.oneMin).toBe('one')
    expect(f.tenSec).toBe('sec')
  })
})

describe('toRequest', () => {
  it('builds a daily restart with announcements', () => {
    const result = toRequest(form())
    expect(result).toMatchObject({
      request: {
        kind: 'restart',
        frequency: 'daily',
        minute_of_day: 240,
        timezone: 'Europe/Berlin',
        announce: true,
        messages: { ten_min: 'ten', one_min: 'one', ten_sec: 'sec' },
      },
    })
  })

  it('sends empty texts as null so the server default applies', () => {
    const result = toRequest(form({ tenMin: '  ', oneMin: '', tenSec: 'x' }))
    expect('request' in result && result.request.messages).toEqual({
      ten_min: null,
      one_min: null,
      ten_sec: 'x',
    })
  })

  it('rejects too long texts', () => {
    expect(toRequest(form({ tenMin: 'a'.repeat(201) }))).toEqual({
      problem: 'text',
    })
    expect(toRequest(form({ tenMin: 'a'.repeat(200) }))).toHaveProperty('request')
  })

  it('validates the time of daily and weekly schedules only', () => {
    expect(toRequest(form({ time: '25:00' }))).toEqual({ problem: 'time' })
    expect(toRequest(form({ frequency: 'weekly', time: '' }))).toEqual({
      problem: 'time',
    })
    expect(toRequest(form({ frequency: 'interval', time: '', intervalHours: '6' }))).toHaveProperty('request')
  })

  it('validates intervals as whole numbers', () => {
    for (const bad of ['', '0', '721', '1e1', '1.5', '-2']) {
      expect(toRequest(form({ frequency: 'interval', intervalHours: bad }))).toEqual({ problem: 'interval' })
    }
    expect(toRequest(form({ frequency: 'interval', intervalHours: '720' }))).toHaveProperty('request')
  })

  it('needs five cron fields and normalizes the spacing', () => {
    expect(toRequest(form({ frequency: 'cron', cron: '0 4 * *' }))).toEqual({
      problem: 'cron',
    })
    const result = toRequest(form({ frequency: 'cron', cron: '  0   4 * * 1 ' }))
    expect('request' in result && result.request.cron).toBe('0 4 * * 1')
  })

  it('needs a time zone', () => {
    expect(toRequest(form({ timezone: ' ' }))).toEqual({ problem: 'timezone' })
  })

  it('needs a command for command schedules and drops it otherwise', () => {
    const command = newForm('command', 'UTC', DEFAULTS)
    expect(toRequest(command)).toEqual({ problem: 'command' })
    const ok = toRequest({ ...command, command: ' say hi ' })
    expect('request' in ok && ok.request.command).toBe('say hi')
    expect('request' in ok && ok.request.messages).toBeUndefined()
    const restart = toRequest(form({ command: 'say hi' }))
    expect('request' in restart && restart.request.command).toBeUndefined()
  })

  it('needs a keep count for backups only', () => {
    const backup = newForm('backup', 'UTC', DEFAULTS)
    expect(toRequest({ ...backup, keepLast: '0' })).toEqual({
      problem: 'keep',
    })
    expect(toRequest({ ...backup, keepLast: '1001' })).toEqual({
      problem: 'keep',
    })
    expect(toRequest({ ...backup, keepLast: '5' })).toHaveProperty('request')
    expect(toRequest(form({ keepLast: 'x' }))).toHaveProperty('request')
  })

  it('never announces for other kinds', () => {
    const backup = toRequest({
      ...newForm('backup', 'UTC', DEFAULTS),
      announce: true,
    })
    expect('request' in backup && backup.request.announce).toBe(false)
  })
})

describe('viewToRequest', () => {
  it('keeps a schedule as it is but switches enabled', () => {
    const request = viewToRequest(view(), false)
    expect(request).toMatchObject({
      kind: 'restart',
      enabled: false,
      frequency: 'weekly',
      minute_of_day: 255,
      weekday: 2,
      timezone: 'Europe/Berlin',
      announce: true,
      messages: { ten_min: 'custom', one_min: null, ten_sec: null },
    })
  })

  it('carries cron and command', () => {
    const cron = viewToRequest(
      view({
        kind: 'command',
        frequency: 'cron',
        cron: '*/5 * * * *',
        command: 'save-all',
      }),
      true,
    )
    expect(cron).toMatchObject({ cron: '*/5 * * * *', command: 'save-all' })
    expect(cron.messages).toBeUndefined()
  })
})
