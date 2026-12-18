import type { ServerType } from '@/api/types/ServerType'

/** `1234` -> `1.2K`, `3_400_000` -> `3.4M`. */
export function formatCount(n: number): string {
  if (n >= 1_000_000) return `${trim(n / 1_000_000)}M`
  if (n >= 1_000) return `${trim(n / 1_000)}K`
  return String(n)
}

function trim(n: number): string {
  return (Math.floor(n * 10) / 10).toString()
}

/**
 * Server software for a modpack version's loaders, in the same order as the
 * backend (Fabric, NeoForge, Forge). The backend decides again; this only
 * fills the form.
 */
export function modpackServerType(loaders: readonly string[]): ServerType | undefined {
  if (loaders.includes('fabric')) return 'FABRIC'
  if (loaders.includes('neoforge')) return 'NEOFORGE'
  if (loaders.includes('forge')) return 'FORGE'
  return undefined
}

/** Modrinth project IDs and slugs: what the backend accepts in a URL. */
export function isProjectRef(s: string): boolean {
  return /^[A-Za-z0-9_-]{2,64}$/.test(s)
}

const UNRESOLVED_REASONS = [
  'no_compatible_version',
  'modrinth_not_found',
  'not_a_mod',
  'file_exists',
  'too_many_dependencies',
] as const

/** i18n key for why a required dependency could not be installed. */
export function unresolvedReasonKey(reason: string): string {
  const known = (UNRESOLVED_REASONS as readonly string[]).includes(reason)
  return `mods.unresolved.${known ? reason : 'unknown'}`
}
