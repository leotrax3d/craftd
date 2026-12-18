import { describe, expect, it } from 'vitest'
import { formatCount, isProjectRef, modpackServerType } from './format'

describe('formatCount', () => {
  it('abbreviates thousands and millions', () => {
    expect(formatCount(0)).toBe('0')
    expect(formatCount(999)).toBe('999')
    expect(formatCount(1234)).toBe('1.2K')
    expect(formatCount(10_000)).toBe('10K')
    expect(formatCount(3_450_000)).toBe('3.4M')
  })
})

describe('modpackServerType', () => {
  it('maps loaders to server software', () => {
    expect(modpackServerType(['fabric'])).toBe('FABRIC')
    expect(modpackServerType(['forge'])).toBe('FORGE')
    expect(modpackServerType(['neoforge'])).toBe('NEOFORGE')
    expect(modpackServerType(['quilt'])).toBeUndefined()
    expect(modpackServerType([])).toBeUndefined()
  })
})

describe('isProjectRef', () => {
  it('accepts IDs and slugs only', () => {
    expect(isProjectRef('P7dR8mSH')).toBe(true)
    expect(isProjectRef('fabric-api')).toBe(true)
    for (const bad of ['', 'a', '../x', 'a b', 'a/b', 'x'.repeat(65)]) expect(isProjectRef(bad)).toBe(false)
  })
})
