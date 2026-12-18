/** Case-insensitive: Minecraft names are unique regardless of case. */
export function hasName(names: readonly string[], name: string): boolean {
  const lower = name.toLowerCase()
  return names.some((n) => n.toLowerCase() === lower)
}

/**
 * Names to suggest while typing: online players first, then recently seen
 * ones, without duplicates and without anyone in `exclude`.
 */
export function suggestNames(
  online: readonly string[] | null,
  recent: readonly string[],
  exclude: readonly string[],
): string[] {
  const out: string[] = []
  for (const name of [...(online ?? []), ...recent]) {
    if (!hasName(out, name) && !hasName(exclude, name)) out.push(name)
  }
  return out
}
