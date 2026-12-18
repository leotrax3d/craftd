import { describe, expect, it } from 'vitest'
import { ICON_MAX_BYTES, iconProblem, PRESET_ICONS, randomPreset } from './icons'

describe('icons', () => {
  it('accepts PNG, JPEG and WebP up to 1 MiB', () => {
    for (const type of ['image/png', 'image/jpeg', 'image/webp']) {
      expect(iconProblem({ type, size: ICON_MAX_BYTES })).toBeUndefined()
    }
    expect(iconProblem({ type: 'image/png', size: ICON_MAX_BYTES + 1 })).toBe('size')
    for (const type of ['image/gif', 'image/svg+xml', 'text/plain', '']) {
      expect(iconProblem({ type, size: 10 })).toBe('type')
    }
  })

  it('offers twelve presets', () => {
    expect(PRESET_ICONS).toHaveLength(12)
    expect(new Set(PRESET_ICONS).size).toBe(12)
    expect(randomPreset(() => 0)).toBe(PRESET_ICONS[0])
    expect(randomPreset(() => 0.999)).toBe(PRESET_ICONS[11])
  })
})
