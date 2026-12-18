import { describe, expect, it } from 'vitest'
import type { FieldView } from '@/api/types/FieldView'
import type { PropertiesView } from '@/api/types/PropertiesView'
import { buildUpdate, isDirty, validateExtra, validateField } from './properties'

const field = (key: string, kind: FieldView['kind'], value: string | null = null, def = ''): FieldView => ({
  key,
  kind,
  default: def,
  value,
})

const view: PropertiesView = {
  exists: true,
  fields: [
    field('pvp', { type: 'bool' }, 'true', 'true'),
    field('view-distance', { type: 'int', min: 3, max: 32 }, null, '10'),
    field('motd', { type: 'text', max_len: 5, multiline: true }, 'hi', 'x'),
  ],
  extra: [{ key: 'a', value: '1' }],
  managed: ['rcon.password'],
  max_extra: 200,
  max_key_len: 64,
  max_value_len: 1024,
}

describe('validateField', () => {
  it('checks numbers and ranges', () => {
    const f = view.fields[1]
    expect(validateField(f, '10')).toBeNull()
    expect(validateField(f, '2')).toBe('range')
    expect(validateField(f, '1e1')).toBe('number')
    expect(validateField(f, '010')).toBe('range')
    expect(validateField(f, '')).toBe('number')
  })
  it('checks booleans and text', () => {
    expect(validateField(view.fields[0], 'yes')).toBe('option')
    expect(validateField(view.fields[2], 'a\nb')).toBeNull()
    expect(validateField(view.fields[2], 'a\tb')).toBe('control')
    expect(validateField(view.fields[2], 'abcdef')).toBe('long')
  })
})

describe('validateExtra', () => {
  it('flags bad, known, managed and duplicate keys', () => {
    const rows = [
      { key: 'ok.key-1', value: 'x' },
      { key: 'ok.key-1', value: 'y' },
      { key: 'bad key', value: '' },
      { key: 'pvp', value: '' },
      { key: 'rcon.password', value: '' },
      { key: 'v', value: 'a\nb' },
    ]
    expect(validateExtra(rows, view)).toEqual([null, 'duplicate', 'key', 'known', 'managed', 'value'])
  })
})

describe('buildUpdate', () => {
  it('sends only changed fields', () => {
    const values = { pvp: 'true', 'view-distance': '10', motd: 'hi' }
    expect(buildUpdate(view, values, view.extra).fields).toEqual({})
    expect(isDirty(view, values, view.extra)).toBe(false)
    const changed = { ...values, 'view-distance': '12' }
    expect(buildUpdate(view, changed, view.extra).fields).toEqual({ 'view-distance': '12' })
    expect(isDirty(view, values, [])).toBe(true)
  })
})
