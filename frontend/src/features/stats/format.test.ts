import { describe, expect, it } from 'vitest'
import {
  formatDuration,
  formatMegabytes,
  formatNumber,
  formatRate,
  hasData,
  heatLevel,
  heatmapGrid,
  niceCeil,
} from './format'

describe('formatting', () => {
  it('formats sizes and rates', () => {
    expect(formatMegabytes(768)).toBe('768 MB')
    expect(formatMegabytes(1536)).toBe('1.5 GB')
    expect(formatRate(12)).toBe('12 B/s')
    expect(formatRate(340 * 1024)).toBe('340 KB/s')
    expect(formatRate(1.5 * 1024 * 1024)).toBe('1.5 MB/s')
  })

  it('formats durations', () => {
    expect(formatDuration(30)).toBe('30 s')
    expect(formatDuration(45 * 60)).toBe('45 min')
    expect(formatDuration(3 * 3600 + 20 * 60)).toBe('3 h 20 min')
    expect(formatDuration(5 * 3600)).toBe('5 h')
    expect(formatDuration(250 * 3600 + 600)).toBe('250 h')
  })

  it('drops a trailing .0', () => {
    expect(formatNumber(20)).toBe('20')
    expect(formatNumber(19.96)).toBe('20')
    expect(formatNumber(18.5)).toBe('18.5')
  })
})

describe('series', () => {
  it('detects missing data', () => {
    expect(hasData([null, null], [null])).toBe(false)
    expect(hasData([null, 0], [null])).toBe(true)
  })

  it('picks round axis ceilings', () => {
    expect(niceCeil(0)).toBe(1)
    expect(niceCeil(3)).toBe(5)
    expect(niceCeil(20)).toBe(20)
    expect(niceCeil(21)).toBe(25)
    expect(niceCeil(1300)).toBe(2000)
    expect(niceCeil(0.3)).toBe(0.5)
  })
})

describe('heatmap', () => {
  it('places cells by weekday and hour', () => {
    const grid = heatmapGrid([
      { weekday: 0, hour: 10, avg: 2, peak: 4 },
      { weekday: 6, hour: 23, avg: 1, peak: 1 },
      { weekday: 7, hour: 0, avg: 9, peak: 9 },
      { weekday: 0, hour: 24, avg: 9, peak: 9 },
    ])
    expect(grid).toHaveLength(7)
    expect(grid[0]).toHaveLength(24)
    expect(grid[0][10]?.avg).toBe(2)
    expect(grid[6][23]?.peak).toBe(1)
    expect(grid.flat().filter((c) => c !== null)).toHaveLength(2)
  })

  it('scales the opacity with activity', () => {
    expect(heatLevel(0, 5)).toBeLessThan(heatLevel(1, 5))
    expect(heatLevel(5, 5)).toBe(1)
    expect(heatLevel(9, 5)).toBe(1)
    expect(heatLevel(3, 0)).toBeLessThan(0.1)
  })
})
