import { describe, expect, it } from 'vitest'
import type { ScheduleView } from '@/api/types/ScheduleView'
import {
  formatOffset,
  minutesToTime,
  timeToMinutes,
  toForm,
  toRequest,
  type ScheduleForm,
} from './schedule'

const view = (patch: Partial<ScheduleView> = {}): ScheduleView => ({
  enabled: true,
  frequency: 'daily',
  minute_of_day: 180,
  weekday: 0,
  interval_hours: 24,
  utc_offset_min: 120,
  keep_last: 7,
  next_run_at: null,
  last_run_at: null,
  ...patch,
})

const form = (patch: Partial<ScheduleForm> = {}): ScheduleForm => ({
  mode: 'daily',
  time: '03:00',
  weekday: 0,
  intervalHours: '24',
  keepLast: '7',
  ...patch,
})

describe('time of day', () => {
  it('converts between minutes and HH:MM', () => {
    expect(minutesToTime(0)).toBe('00:00')
    expect(minutesToTime(1439)).toBe('23:59')
    expect(minutesToTime(270)).toBe('04:30')
    expect(timeToMinutes('04:30')).toBe(270)
    expect(timeToMinutes('23:59')).toBe(1439)
  })

  it('rejects things that are not a time', () => {
    for (const bad of ['', '24:00', '3:00', '03:60', '03:00:00', 'ab:cd', '03-00']) {
      expect(timeToMinutes(bad)).toBeNull()
    }
  })

  it('formats offsets', () => {
    expect(formatOffset(0)).toBe('UTC+0')
    expect(formatOffset(120)).toBe('UTC+2')
    expect(formatOffset(-210)).toBe('UTC-3:30')
    expect(formatOffset(345)).toBe('UTC+5:45')
  })
})

describe('toForm', () => {
  it('shows a schedule from the same time zone as saved', () => {
    expect(toForm(view(), 120)).toEqual(form())
  })

  it('shows the time in the browser time zone', () => {
    // 03:00 at UTC+2 is 01:00 at UTC+0.
    expect(toForm(view(), 0).time).toBe('01:00')
    expect(toForm(view(), 0).weekday).toBe(0)
  })

  it('moves the weekday along when crossing midnight', () => {
    // Monday 01:00 at UTC+2 is Sunday 23:00 at UTC+0.
    const monday = view({ frequency: 'weekly', minute_of_day: 60, weekday: 0 })
    expect(toForm(monday, 0)).toMatchObject({ time: '23:00', weekday: 6 })
    // Sunday 23:00 at UTC+0 is Monday 01:00 at UTC+2.
    const sunday = view({ frequency: 'weekly', minute_of_day: 23 * 60, weekday: 6, utc_offset_min: 0 })
    expect(toForm(sunday, 120)).toMatchObject({ time: '01:00', weekday: 0 })
  })

  it('is off when disabled but keeps the other values', () => {
    const f = toForm(view({ enabled: false, frequency: 'interval', interval_hours: 6, keep_last: 3 }), 120)
    expect(f).toMatchObject({ mode: 'off', intervalHours: '6', keepLast: '3' })
  })
})

describe('toRequest', () => {
  it('builds the request with the browser offset', () => {
    const result = toRequest(form({ mode: 'weekly', time: '04:30', weekday: 6, keepLast: '14' }), -300)
    expect(result).toEqual({
      request: {
        enabled: true,
        frequency: 'weekly',
        minute_of_day: 270,
        weekday: 6,
        interval_hours: 24,
        utc_offset_min: -300,
        keep_last: 14,
      },
    })
  })

  it('turns the schedule off with a valid frequency', () => {
    const result = toRequest(form({ mode: 'off' }), 0)
    expect('request' in result && result.request).toMatchObject({ enabled: false, frequency: 'daily' })
  })

  it('reports the first invalid field', () => {
    expect(toRequest(form({ time: '' }), 0)).toEqual({ problem: 'time' })
    for (const bad of ['', '0', '721', '1.5', '1e1', '-1', 'abc', ' ']) {
      expect(toRequest(form({ mode: 'interval', intervalHours: bad }), 0)).toEqual({ problem: 'interval' })
    }
    for (const bad of ['', '0', '1001', '2.5', '1e2']) {
      expect(toRequest(form({ keepLast: bad }), 0)).toEqual({ problem: 'keep' })
    }
    expect('request' in toRequest(form({ intervalHours: '720', keepLast: '1000' }), 0)).toBe(true)
  })
})
