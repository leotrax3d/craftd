import { describe, expect, it } from 'vitest'
import { hasByteProgress, percent, pollInterval } from './progress'

describe('progress', () => {
  it('computes percent, or null while the total is unknown', () => {
    expect(percent({ bytes_done: 50, bytes_total: 200 })).toBe(25)
    expect(percent({ bytes_done: 0, bytes_total: 200 })).toBe(0)
    expect(percent({ bytes_done: 10, bytes_total: null })).toBeNull()
    expect(percent({ bytes_done: 10, bytes_total: 0 })).toBeNull()
  })

  it('never exceeds 100 even if files grew while reading', () => {
    expect(percent({ bytes_done: 300, bytes_total: 200 })).toBe(100)
  })

  it('shows a bar only while bytes are processed', () => {
    expect(hasByteProgress('archiving')).toBe(true)
    expect(hasByteProgress('extracting')).toBe(true)
    for (const p of ['queued', 'saving', 'stopping', 'swapping', 'starting', 'cleaning'] as const) {
      expect(hasByteProgress(p)).toBe(false)
    }
  })

  it('polls faster while a job runs', () => {
    expect(pollInterval(true)).toBeLessThan(pollInterval(false))
  })
})
