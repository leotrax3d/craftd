import { describe, expect, it } from 'vitest'
import { parseCrashPolicy } from './crash'

describe('parseCrashPolicy', () => {
  it('accepts the allowed ranges', () => {
    expect(parseCrashPolicy(true, '3', '10')).toEqual({
      enabled: true,
      max_attempts: 3,
      window_min: 10,
    })
    expect(parseCrashPolicy(false, '20', '1440')).toEqual({
      enabled: false,
      max_attempts: 20,
      window_min: 1440,
    })
  })

  it('rejects numbers outside the ranges and non-numbers', () => {
    for (const [attempts, window] of [
      ['0', '10'],
      ['21', '10'],
      ['3', '0'],
      ['3', '1441'],
      ['', '10'],
      ['3', '1e1'],
      ['-1', '10'],
    ]) {
      expect(parseCrashPolicy(true, attempts, window)).toBeNull()
    }
  })
})
