import { describe, expect, it } from 'vitest'
import { avatarUrl, isValidPlayerName, isValidReason } from './validation'

describe('isValidPlayerName', () => {
  it('accepts 3 to 16 letters, digits and underscores', () => {
    for (const n of ['abc', 'Steve_123', 'ABCDEFGHIJKLMNOP']) expect(isValidPlayerName(n)).toBe(true)
  })
  it('rejects everything else', () => {
    for (const n of ['', 'ab', 'abcdefghijklmnopq', 'a b', 'a-b', 'x;y', 'Ünï', 'a\nb']) {
      expect(isValidPlayerName(n)).toBe(false)
    }
  })
})

describe('isValidReason', () => {
  it('limits length and control characters', () => {
    expect(isValidReason('griefing')).toBe(true)
    expect(isValidReason('a\nb')).toBe(false)
    expect(isValidReason('x'.repeat(101))).toBe(false)
  })
})

describe('avatarUrl', () => {
  it('uses the uuid, falls back to the name, refuses anything else', () => {
    const uuid = '069a79f4-44e9-4726-a5be-fca90e38aaf5'
    expect(avatarUrl({ uuid, name: 'Notch' })).toBe(`https://mc-heads.net/avatar/${uuid}/32`)
    expect(avatarUrl({ name: 'Notch' })).toBe('https://mc-heads.net/avatar/Notch/32')
    expect(avatarUrl({ name: '../x' })).toBeNull()
  })
})
