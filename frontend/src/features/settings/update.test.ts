import { expect, test } from 'vitest'
import type { UpdateInfo } from '@/api/types/UpdateInfo'
import { busy, updateView } from './update'

const base: UpdateInfo = { host_updater: true, installed: '1.0.0', pending: null, status: null, running: false }
const status = { phase: 'done', version: '1.1.0', result: 'ok', started_at: 1, updated_at: 2, error: null } as const

test('a request or a running update blocks the button', () => {
  expect(busy(undefined)).toBe(false)
  expect(busy(base)).toBe(false)
  expect(busy({ ...base, pending: { version: '1.1.0', requested_by: 'a', requested_at: 1 } })).toBe(true)
  expect(busy({ ...base, running: true })).toBe(true)
})

test('view follows the host status', () => {
  expect(updateView(undefined, 'v1.0.0')).toEqual({ kind: 'idle' })
  expect(updateView({ ...base, pending: { version: '1.1.0', requested_by: 'a', requested_at: 1 } }, 'v1.0.0'))
    .toEqual({ kind: 'busy', phase: 'queued', version: '1.1.0' })
  expect(updateView({ ...base, running: true, status: { ...status, phase: 'deploying', result: null } }, 'v1.0.0'))
    .toEqual({ kind: 'busy', phase: 'deploying', version: '1.1.0' })
  // Still the old bundle in the browser: ask for a reload.
  expect(updateView({ ...base, status }, 'v1.0.0')).toEqual({ kind: 'ok', version: '1.1.0', reload: true })
  expect(updateView({ ...base, status }, 'v1.1.0')).toEqual({ kind: 'ok', version: '1.1.0', reload: false })
  expect(updateView({ ...base, status: { ...status, phase: 'rolled_back', result: 'rolled_back', error: 'x' } }, 'v1.0.0'))
    .toEqual({ kind: 'failed', version: '1.1.0', error: 'x', rolledBack: true })
})
