import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import type { PlayerStats } from '@/api/types/PlayerStats'
import type { StatsRange } from '@/api/types/StatsRange'
import type { StatsSeries } from '@/api/types/StatsSeries'

export const RANGES: readonly StatsRange[] = ['1h', '24h', '7d', '30d', '1y']

/** Samples come every 30 s; longer ranges change slowly. */
const refresh = (range: StatsRange) => (range === '1h' || range === '24h' ? 30_000 : 300_000)

const base = (id: string) => `/api/v1/servers/${id}/stats`

export function useStats(id: string, range: StatsRange) {
  return useQuery({
    queryKey: ['stats', id, range],
    queryFn: () => apiFetch<StatsSeries>(`${base(id)}?range=${range}`),
    refetchInterval: refresh(range),
    placeholderData: keepPreviousData,
  })
}

/** Minutes east of UTC in the browser's zone, for weekdays and hours. */
export const tzOffsetMinutes = () => -new Date().getTimezoneOffset()

export function usePlayerStats(id: string, range: StatsRange) {
  return useQuery({
    queryKey: ['stats', id, 'players', range],
    queryFn: () =>
      apiFetch<PlayerStats>(`${base(id)}/players?range=${range}&tz_offset=${tzOffsetMinutes()}`),
    refetchInterval: refresh(range),
    placeholderData: keepPreviousData,
  })
}
