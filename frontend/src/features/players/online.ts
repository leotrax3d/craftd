import type { OnlineSource } from '@/api/types/OnlineSource'

/** i18n key and values for the "Online" card when it has no names to list. */
export function onlineEmptyMessage(
  source: OnlineSource,
  count: number | null,
): { key: string; values?: { count: number } } {
  switch (source) {
    case 'rcon':
      return { key: 'players.online.empty' }
    case 'ping':
      return count === null || count === 0
        ? { key: 'players.online.empty' }
        : { key: 'players.online.countOnly', values: { count } }
    case 'unavailable':
      return { key: 'players.online.failed' }
    case 'not_running':
      return { key: 'players.online.unavailable' }
  }
}
