import { describe, expect, it } from 'vitest'
import { CommandHistory, sanitizeLine } from './text'

describe('sanitizeLine', () => {
  it('keeps plain text and colour codes', () => {
    expect(sanitizeLine('[12:00:00 INFO]: Done (3.2s)!')).toBe('[12:00:00 INFO]: Done (3.2s)!')
    expect(sanitizeLine('\x1b[31mred\x1b[0m')).toBe('\x1b[31mred\x1b[0m')
    expect(sanitizeLine('tab\tstays')).toBe('tab\tstays')
  })

  it('drops other escape sequences and control characters', () => {
    expect(sanitizeLine('\x1b[2Jcleared')).toBe('cleared')
    expect(sanitizeLine('\x1b[1;1Hhome')).toBe('home')
    expect(sanitizeLine('\x1b]0;title\x07x')).toBe('x')
    expect(sanitizeLine('a\rb\x00c\x07d\x7fe\x9bf')).toBe('abcdef')
  })

  it('drops unterminated escapes and non-colour parameters', () => {
    expect(sanitizeLine('ok\x1b[31')).toBe('ok')
    expect(sanitizeLine('ok\x1b]0;title')).toBe('ok')
    expect(sanitizeLine('\x1b[?25lhidden')).toBe('hidden')
    expect(sanitizeLine('\x1b[1;31mbold red\x1b[m')).toBe('\x1b[1;31mbold red\x1b[m')
    expect(sanitizeLine('\x1b]52;c;SGVsbG8=\x1b\\after')).toBe('after')
  })
})

describe('CommandHistory', () => {
  it('walks back and forth and restores the draft', () => {
    const h = new CommandHistory()
    h.push('list')
    h.push('say hi')
    expect(h.previous('draft')).toBe('say hi')
    expect(h.previous('ignored')).toBe('list')
    expect(h.previous('ignored')).toBeUndefined()
    expect(h.next()).toBe('say hi')
    expect(h.next()).toBe('draft')
    expect(h.next()).toBeUndefined()
  })

  it('skips consecutive duplicates and empty commands and is bounded', () => {
    const h = new CommandHistory(3)
    for (const c of ['a', 'a', '', 'b', 'c', 'd']) h.push(c)
    expect(h.previous('')).toBe('d')
    expect(h.previous('')).toBe('c')
    expect(h.previous('')).toBe('b')
    expect(h.previous('')).toBeUndefined()
  })
})
