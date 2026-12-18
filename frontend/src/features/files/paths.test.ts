import { describe, expect, it } from 'vitest'
import {
  baseName,
  breadcrumbs,
  editorLanguage,
  filesUrl,
  formatBytes,
  isValidName,
  joinPath,
  parentPath,
} from './paths'

describe('paths', () => {
  it('joins and splits relative paths', () => {
    expect(joinPath('', 'a')).toBe('a')
    expect(joinPath('a/b', 'c')).toBe('a/b/c')
    expect(parentPath('a/b/c')).toBe('a/b')
    expect(parentPath('a')).toBe('')
    expect(baseName('a/b/c.txt')).toBe('c.txt')
    expect(breadcrumbs('')).toEqual([])
    expect(breadcrumbs('a/b')).toEqual([
      { name: 'a', path: 'a' },
      { name: 'b', path: 'a/b' },
    ])
  })

  it('encodes the path exactly once', () => {
    expect(filesUrl('x', 'content', 'a b/%2e.txt')).toBe(
      '/api/v1/servers/x/files/content?path=a%20b%2F%252e.txt',
    )
    expect(filesUrl('x', '', '')).toBe('/api/v1/servers/x/files?path=')
  })
})

describe('isValidName', () => {
  it('accepts ordinary names', () => {
    for (const n of ['world', 'my plugin.jar', 'Ünïcødé.txt', '.env']) expect(isValidName(n)).toBe(true)
  })
  it('rejects what the backend rejects', () => {
    for (const n of ['', '.', '..', ' x', 'x ', 'a/b', 'a\\b', 'c:', 'a*', 'a?', '"', '<a>', 'a|b', 'a\tb', 'x'.repeat(256)]) {
      expect(isValidName(n)).toBe(false)
    }
  })
})

describe('formatting', () => {
  it('formats sizes', () => {
    expect(formatBytes(0)).toBe('0 B')
    expect(formatBytes(1536)).toBe('1.5 KB')
    expect(formatBytes(100 * 1024 * 1024)).toBe('100 MB')
  })
  it('picks the editor language', () => {
    expect(editorLanguage('server.properties')).toBe('properties')
    expect(editorLanguage('ops.json')).toBe('json')
    expect(editorLanguage('config.YML')).toBe('yaml')
    expect(editorLanguage('mod.toml')).toBe('toml')
    expect(editorLanguage('README')).toBe('plain')
  })
})
