import { expect, test } from 'vitest'
import { formatMb, memoryMb } from './format'

test('converts GB to the API unit, including localized decimals', () => {
  expect(memoryMb('2')).toBe(2048)
  expect(memoryMb('2,5')).toBe(2560)
  expect(memoryMb('0.5')).toBe(512)
  expect(memoryMb('32')).toBe(32768)
  expect(formatMb(768)).toBe('0.75 GB')
  for (const invalid of ['', '0.4999', '32.0001', '2e1', 'GB']) {
    expect(memoryMb(invalid)).toBeNaN()
  }
})
