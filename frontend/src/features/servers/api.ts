import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import type { CreateServerRequest } from '@/api/types/CreateServerRequest'
import type { MinecraftVersions } from '@/api/types/MinecraftVersions'
import type { PlayerProfile } from '@/api/types/PlayerProfile'
import type { Permission } from '@/api/types/Permission'
import type { Server } from '@/api/types/Server'
import type { ServerGrant } from '@/api/types/ServerGrant'
import type { ServerLive } from '@/api/types/ServerLive'

export const SERVER_TYPES = ['VANILLA', 'PAPER', 'FABRIC', 'FORGE', 'NEOFORGE'] as const
/** All permissions in display order. `view` is implied by every other one. */
export const PERMISSIONS: readonly Permission[] = [
  'view',
  'console',
  'control',
  'files',
  'players',
  'backups',
  'settings',
]

/** How often live data is refreshed. TanStack Query pauses it in hidden tabs. */
export const POLL_INTERVAL_MS = 5000

const serversKey = ['servers'] as const
const listKey = [...serversKey, 'list'] as const
const liveKey = [...serversKey, 'live'] as const
const grantsKey = (id: string) => [...serversKey, 'grants', id] as const

export function useServers() {
  return useQuery({
    queryKey: listKey,
    queryFn: () => apiFetch<Server[]>('/api/v1/servers'),
  })
}

/**
 * Live status of all visible servers in one request, polled while the tab is
 * visible (`refetchIntervalInBackground` is off by default).
 */
export function useServersLive() {
  return useQuery({
    queryKey: liveKey,
    queryFn: () => apiFetch<ServerLive[]>('/api/v1/servers/status'),
    refetchInterval: POLL_INTERVAL_MS,
    placeholderData: keepPreviousData,
  })
}

export function useMinecraftVersions(snapshots: boolean) {
  return useQuery({
    queryKey: ['minecraft', 'versions', snapshots],
    queryFn: () =>
      apiFetch<MinecraftVersions>(`/api/v1/minecraft/versions?snapshots=${snapshots}`),
    // The backend caches the manifest for an hour as well.
    staleTime: 60 * 60 * 1000,
  })
}

export type ServerAction = 'start' | 'stop' | 'restart' | 'kill'

/** Start, stop, restart or kill; refreshes all server data afterwards. */
export function useServerAction() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ id, action }: { id: string; action: ServerAction }) =>
      apiFetch<Server>(`/api/v1/servers/${id}/${action}`, { method: 'POST' }),
    onSettled: () => queryClient.invalidateQueries({ queryKey: serversKey }),
  })
}

export function useCreateServer() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (body: CreateServerRequest) =>
      apiFetch<Server>('/api/v1/servers', { method: 'POST', body }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: serversKey }),
  })
}

export function useDeleteServer() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ id, keepData }: { id: string; keepData: boolean }) =>
      apiFetch<void>(`/api/v1/servers/${id}`, {
        method: 'DELETE',
        body: { confirm: true, keep_data: keepData },
      }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: serversKey }),
  })
}

export function useServerGrants(id: string) {
  return useQuery({
    queryKey: grantsKey(id),
    queryFn: () => apiFetch<ServerGrant[]>(`/api/v1/servers/${id}/permissions`),
  })
}

/** Sets (or, for an empty list, revokes) the permissions of a user on a server. */
export function useSetGrant(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({
      userId,
      permissions,
    }: {
      userId: number
      permissions: Permission[]
    }): Promise<unknown> =>
      permissions.length === 0
        ? apiFetch<void>(`/api/v1/servers/${id}/permissions/${userId}`, { method: 'DELETE' })
        : apiFetch<ServerGrant>(`/api/v1/servers/${id}/permissions/${userId}`, {
            method: 'PUT',
            body: { permissions },
          }),
    onSettled: () => queryClient.invalidateQueries({ queryKey: grantsKey(id) }),
  })
}

/** Looks a player name up at Mojang (through craftd). */
export function lookupPlayer(name: string): Promise<PlayerProfile> {
  return apiFetch<PlayerProfile>(`/api/v1/minecraft/players/${encodeURIComponent(name)}`)
}

/** URL of a server's icon; `version` (`Server.icon`) changes with the file. */
export function iconUrl(id: string, version: number): string {
  return `/api/v1/servers/${id}/icon?v=${version}`
}

/** Replaces the icon with an image; the backend converts it to a 64x64 PNG. */
export function useSetIcon(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (image: Blob) => apiFetch<void>(`/api/v1/servers/${id}/icon`, { method: 'PUT', blob: image }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: serversKey }),
  })
}

export function useRemoveIcon(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: () => apiFetch<void>(`/api/v1/servers/${id}/icon`, { method: 'DELETE' }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: serversKey }),
  })
}
