/** Preset server icons (`public/server-icons/<name>.png`, 64x64) and uploads. */

export const PRESET_ICONS = [
  'sword',
  'pickaxe',
  'tree',
  'house',
  'monster',
  'gem',
  'castle',
  'rocket',
  'heart',
  'flame',
  'map',
  'potion',
] as const

export type PresetIcon = (typeof PRESET_ICONS)[number]

export type IconChoice =
  | { kind: 'none' }
  | { kind: 'preset'; name: PresetIcon }
  | { kind: 'upload'; file: File }

/** Same limit as the backend (`icon::MAX_INPUT_BYTES`). */
export const ICON_MAX_BYTES = 1024 * 1024
export const ICON_TYPES: readonly string[] = ['image/png', 'image/jpeg', 'image/webp']

export type IconProblem = 'type' | 'size'

/** A quick check before the upload; the backend decodes and validates the image again. */
export function iconProblem(file: { type: string; size: number }): IconProblem | undefined {
  if (!ICON_TYPES.includes(file.type)) return 'type'
  if (file.size > ICON_MAX_BYTES) return 'size'
  return undefined
}

export function presetUrl(name: PresetIcon): string {
  return `/server-icons/${name}.png`
}

export function randomPreset(random: () => number = Math.random): PresetIcon {
  return PRESET_ICONS[Math.floor(random() * PRESET_ICONS.length)]
}

/** The image of a choice, or `null` for no icon. */
export async function iconBlob(choice: IconChoice): Promise<Blob | null> {
  if (choice.kind === 'none') return null
  if (choice.kind === 'upload') return choice.file
  const res = await fetch(presetUrl(choice.name))
  if (!res.ok) throw new TypeError('icon not available')
  return res.blob()
}

/** Base64 of a blob, without a `data:` prefix. */
export function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onerror = () => reject(reader.error ?? new TypeError('read failed'))
    reader.onload = () => {
      const url = String(reader.result)
      resolve(url.slice(url.indexOf(',') + 1))
    }
    reader.readAsDataURL(blob)
  })
}
