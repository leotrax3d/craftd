/** Minecraft color and format codes (`&a` or `§a`) for the MOTD preview. */

export const COLORS: Record<string, string> = {
  '0': '#000000',
  '1': '#0000aa',
  '2': '#00aa00',
  '3': '#00aaaa',
  '4': '#aa0000',
  '5': '#aa00aa',
  '6': '#ffaa00',
  '7': '#aaaaaa',
  '8': '#555555',
  '9': '#5555ff',
  a: '#55ff55',
  b: '#55ffff',
  c: '#ff5555',
  d: '#ff55ff',
  e: '#ffff55',
  f: '#ffffff',
}

export interface Segment {
  text: string
  /** Hex color; the default text color when unset. */
  color?: string
  bold: boolean
  italic: boolean
  underline: boolean
  strike: boolean
  obfuscated: boolean
}

const CODE = /[&§]([0-9a-fk-orA-FK-OR])/g

/** One list of segments per line. */
export function parseMotd(text: string): Segment[][] {
  return text.split('\n').map((line) => {
    const out: Segment[] = []
    let style = { bold: false, italic: false, underline: false, strike: false, obfuscated: false }
    let color: string | undefined
    let last = 0
    const push = (end: number) => {
      if (end > last) out.push({ text: line.slice(last, end), color, ...style })
    }
    for (const m of line.matchAll(CODE)) {
      push(m.index)
      last = m.index + m[0].length
      const code = m[1].toLowerCase()
      if (code in COLORS) {
        // A color resets the formats.
        color = COLORS[code]
        style = { bold: false, italic: false, underline: false, strike: false, obfuscated: false }
      } else if (code === 'r') {
        color = undefined
        style = { bold: false, italic: false, underline: false, strike: false, obfuscated: false }
      } else if (code === 'l') style = { ...style, bold: true }
      else if (code === 'o') style = { ...style, italic: true }
      else if (code === 'n') style = { ...style, underline: true }
      else if (code === 'm') style = { ...style, strike: true }
      else if (code === 'k') style = { ...style, obfuscated: true }
    }
    push(line.length)
    return out
  })
}

/** The text without codes. */
export function stripCodes(text: string): string {
  return text.replace(CODE, '')
}
