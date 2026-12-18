/** Client-side checks that mirror the backend validation in `api::servers`. */

export const NAME_MAX = 32
export const PORT_MIN = 1024
export const PORT_MAX = 65535
export const MEMORY_MIN_MB = 512
export const MEMORY_MAX_MB = 32768
export const DEFAULT_PORT = 25565
export const DEFAULT_MEMORY_MB = 2048

const NAME_PATTERN = /^[A-Za-z0-9][A-Za-z0-9 _.-]*$/
const RELEASE_PATTERN = /^\d{1,3}\.\d{1,3}(\.\d{1,3})?(-(pre|rc|snapshot-)\d{1,2})?$/
const WEEKLY_PATTERN = /^\d{2}w\d{2}[a-z]$/

export type ValidationKey = 'name' | 'version' | 'port' | 'memory'

export function isValidName(raw: string): boolean {
  const name = raw.trim()
  return name.length >= 1 && name.length <= NAME_MAX && NAME_PATTERN.test(name)
}

export function isValidVersion(raw: string): boolean {
  const v = raw.trim()
  if (/^(latest|snapshot)$/i.test(v)) return true
  return v.length <= 32 && (RELEASE_PATTERN.test(v) || WEEKLY_PATTERN.test(v))
}

export function isValidPort(port: number): boolean {
  return Number.isInteger(port) && port >= PORT_MIN && port <= PORT_MAX
}

export function isValidMemory(mb: number): boolean {
  return Number.isInteger(mb) && mb >= MEMORY_MIN_MB && mb <= MEMORY_MAX_MB
}

/** The first port from 25565 up that no server uses yet. */
export function suggestPort(used: readonly number[]): number {
  let port = DEFAULT_PORT
  while (used.includes(port) && port < PORT_MAX) port += 1
  return port
}

/** The first invalid field of the create form, if any. */
export function validateCreateForm(form: {
  name: string
  version: string
  port: number
  memoryMb: number
}): ValidationKey | undefined {
  if (!isValidName(form.name)) return 'name'
  if (!isValidVersion(form.version)) return 'version'
  if (!isValidPort(form.port)) return 'port'
  if (!isValidMemory(form.memoryMb)) return 'memory'
  return undefined
}
