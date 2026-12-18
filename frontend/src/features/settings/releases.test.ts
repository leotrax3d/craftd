import { expect, test } from 'vitest'
import { newer } from './releases'

test('only newer stable releases qualify', () => {
  expect(newer('v1.10.0', 'v1.9.9')).toBe(true)
  for (const tag of ['1.2.3', 'v1.2.2', 'v0.9.9', 'v2.0.0-beta', 'invalid']) {
    expect(newer(tag, 'v1.2.3')).toBe(false)
  }
  expect(newer('v1.2.3', 'dev')).toBe(false)
})
