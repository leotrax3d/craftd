import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import type { ChangeResult } from '@/api/types/ChangeResult'
import type { PlayerList } from '@/api/types/PlayerList'
import type { PlayersView } from '@/api/types/PlayersView'

const playersKey = (id: string) => ['servers', 'players', id] as const

/** Lists change rarely; online players are refreshed while the tab is visible. */
export function usePlayers(id: string) {
  return useQuery({
    queryKey: playersKey(id),
    queryFn: () => apiFetch<PlayersView>(`/api/v1/servers/${id}/players`),
    refetchInterval: 10_000,
  })
}

export function useAddPlayer(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ list, name, reason }: { list: PlayerList; name: string; reason?: string }) =>
      apiFetch<ChangeResult>(`/api/v1/servers/${id}/players/${list}`, {
        method: 'POST',
        body: { name, reason: reason || null },
      }),
    onSettled: () => queryClient.invalidateQueries({ queryKey: playersKey(id) }),
  })
}

export function useRemovePlayer(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ list, name }: { list: PlayerList; name: string }) =>
      apiFetch<ChangeResult>(
        `/api/v1/servers/${id}/players/${list}/${encodeURIComponent(name)}`,
        { method: 'DELETE' },
      ),
    onSettled: () => queryClient.invalidateQueries({ queryKey: playersKey(id) }),
  })
}

export function useKickPlayer(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ name }: { name: string }) =>
      apiFetch<ChangeResult>(`/api/v1/servers/${id}/players/kick`, {
        method: 'POST',
        body: { name, reason: null },
      }),
    onSettled: () => queryClient.invalidateQueries({ queryKey: playersKey(id) }),
  })
}
