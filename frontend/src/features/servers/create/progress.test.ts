import { describe, expect, it } from 'vitest'
import { creationProgress, START_WINDOW_MS } from './progress'

const at = 1_000_000
const fresh = { autostart: true, at }
const now = at + 1000

describe('creationProgress', () => {
  it('shows the image pull while the server is created', () => {
    expect(creationProgress('creating', fresh, now)).toEqual({ image: 'active', start: 'pending' })
    expect(creationProgress('creating', { autostart: false, at }, now)).toEqual({ image: 'active', start: null })
    // Also after a reload, without the wizard's state.
    expect(creationProgress('creating', undefined, now)).toEqual({ image: 'active', start: null })
  })

  it('follows the first start', () => {
    expect(creationProgress('stopped', fresh, now)).toEqual({ image: 'done', start: 'active' })
    expect(creationProgress('starting', fresh, now)).toEqual({ image: 'done', start: 'active' })
    expect(creationProgress('running', fresh, now)).toEqual({ image: 'done', start: 'done' })
  })

  it('goes away when nothing is expected any more', () => {
    expect(creationProgress('stopped', fresh, at + START_WINDOW_MS)).toBeNull()
    expect(creationProgress('stopped', { autostart: false, at }, now)).toBeNull()
    expect(creationProgress('stopped', undefined, now)).toBeNull()
    expect(creationProgress('running', undefined, now)).toBeNull()
    expect(creationProgress('running', fresh, at + START_WINDOW_MS)).toBeNull()
  })

  it('reports a failed setup', () => {
    expect(creationProgress('failed', undefined, now)).toEqual({ image: 'failed', start: null })
  })
})
