/**
 * Keeps colour codes (SGR) and drops everything else that could move the
 * cursor, clear the screen or otherwise let log content (player names, chat
 * messages) rewrite what the terminal shows.
 */
const ESC = String.fromCharCode(0x1b)
const BEL = String.fromCharCode(0x07)

function isSgrParams(params: string): boolean {
  return /^[0-9;]*$/.test(params)
}

export function sanitizeLine(line: string): string {
  let out = ''
  let i = 0
  while (i < line.length) {
    const c = line[i]
    if (c !== ESC) {
      const code = c.charCodeAt(0)
      // C0 controls (except tab), DEL and C1 controls.
      if (!((code < 0x20 && c !== '\t') || (code >= 0x7f && code <= 0x9f))) out += c
      i += 1
      continue
    }
    const kind = line[i + 1]
    if (kind === '[') {
      // CSI: parameters, then a final byte in @..~. Only colours are kept.
      let end = i + 2
      while (end < line.length && !(line.charCodeAt(end) >= 0x40 && line.charCodeAt(end) <= 0x7e)) {
        end += 1
      }
      if (end >= line.length) break // unterminated: drop the rest
      if (line[end] === 'm' && isSgrParams(line.slice(i + 2, end))) out += line.slice(i, end + 1)
      i = end + 1
    } else if (kind === ']') {
      // OSC (title, clipboard, ...): up to BEL or ESC \.
      let end = i + 2
      while (end < line.length && line[end] !== BEL && !(line[end] === ESC && line[end + 1] === '\\')) {
        end += 1
      }
      if (end >= line.length) break
      i = line[end] === BEL ? end + 1 : end + 2
    } else {
      // Any other two-character escape.
      i += 2
    }
  }
  return out
}

/** Command history navigated with the arrow keys, like a shell. */
export class CommandHistory {
  private entries: string[] = []
  /** Index into `entries`; `entries.length` is the line being typed. */
  private cursor = 0
  private draft = ''

  private readonly max: number

  constructor(max = 100) {
    this.max = max
  }

  /** Records a sent command (consecutive duplicates are skipped). */
  push(command: string) {
    if (command && this.entries[this.entries.length - 1] !== command) {
      this.entries.push(command)
      if (this.entries.length > this.max) this.entries.shift()
    }
    this.cursor = this.entries.length
    this.draft = ''
  }

  /** ArrowUp: the previous command, or `undefined` at the oldest one. */
  previous(current: string): string | undefined {
    if (this.cursor === 0) return undefined
    if (this.cursor === this.entries.length) this.draft = current
    this.cursor -= 1
    return this.entries[this.cursor]
  }

  /** ArrowDown: the next command, ending at what was being typed. */
  next(): string | undefined {
    if (this.cursor >= this.entries.length) return undefined
    this.cursor += 1
    return this.cursor === this.entries.length ? this.draft : this.entries[this.cursor]
  }
}
