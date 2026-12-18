import { describe, expect, it } from 'vitest'
import { hasName, suggestNames } from './names'

describe('names', () => {
  it('compares names without case', () => {
    expect(hasName(['Alex'], 'alex')).toBe(true)
    expect(hasName(['Alex'], 'Alexa')).toBe(false)
    expect(hasName([], 'Alex')).toBe(false)
  })

  it('suggests online players first, then recent ones, once, minus excluded', () => {
    expect(suggestNames(['Zoe', 'Alex'], ['alex', 'Bob', 'Cara'], ['cara'])).toEqual(['Zoe', 'Alex', 'Bob'])
    expect(suggestNames(null, ['Bob'], [])).toEqual(['Bob'])
  })
})
