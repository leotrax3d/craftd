/** Mirrors `players::validate_name` in the backend. */
const NAME_PATTERN = /^[A-Za-z0-9_]{3,16}$/
export const REASON_MAX = 100

export function isValidPlayerName(name: string): boolean {
  return NAME_PATTERN.test(name)
}

/** Same rule as the backend: no control characters, at most 100 characters. */
export function isValidReason(reason: string): boolean {
  // eslint-disable-next-line no-control-regex
  return [...reason.trim()].length <= REASON_MAX && !/[\u0000-\u001f\u007f-\u009f]/.test(reason)
}

/**
 * Head image from a public avatar service. craftd sets no Content Security
 * Policy that would block it; the browser contacts mc-heads.net directly
 * (without a referrer). Only a UUID or a validated name goes into the URL.
 */
export function avatarUrl(player: { uuid?: string | null; name: string }): string | null {
  const id = player.uuid && /^[0-9a-f-]{32,36}$/i.test(player.uuid) ? player.uuid : player.name
  if (!/^[0-9a-f-]{32,36}$/i.test(id) && !isValidPlayerName(id)) return null
  return `https://mc-heads.net/avatar/${id}/32`
}
