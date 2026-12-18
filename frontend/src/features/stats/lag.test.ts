import { expect, test } from 'vitest'
import { analyze } from './lag'
test('lag suggestions use only simultaneous measurements', () => {
  const series = {
    tps: [null, 20, 15],
    mspt: [null, 22, 55],
    cpu: [100, 100, 30],
    mem: [null, 100, 95],
    mem_limit: 100,
  }
  expect(analyze(series)).toEqual({ sampled: 2, slow: 1, hints: ['ram'] })
  expect(analyze({ ...series, tps: [null] }).hints).toEqual(['noData'])
  expect(analyze({ ...series, tps: [20], mspt: [50] }).hints).toEqual(['healthy'])
})
