export const groups = ['error', 'warn', 'chat', 'rcon', 'air', 'info', 'command'] as const
export type Group = (typeof groups)[number]
export function group(line: string): Group {
  if (/\/(ERROR|FATAL)\]|\bException:/.test(line)) return 'error'
  if (/\/WARN(?:ING)?\]/.test(line)) return 'warn'
  if (
    /\[RCON (?:Listener|Client)[^\]]*\/INFO\]: Thread RCON Client \/[\da-fA-F.:]+ (started|shutting down)\s*$/.test(
      line,
    )
  )
    return 'rcon'
  if (/\[Server thread\/INFO\]: Player \w+ standing on air - force-sending blocks below\s*$/.test(line)) return 'air'
  if (/\]: (?:\[Not Secure\] )?<\w+>| joined the game$| left the game$/.test(line)) return 'chat'
  return 'info'
}
