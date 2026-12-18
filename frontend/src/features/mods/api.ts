import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import type { DependencyCheck } from '@/api/types/DependencyCheck'
import type { InstallResult } from '@/api/types/InstallResult'
import type { ModRef } from '@/api/types/ModRef'
import type { ModsOverview } from '@/api/types/ModsOverview'
import type { RemoveResult } from '@/api/types/RemoveResult'
import type { SearchResult } from '@/api/types/SearchResult'
import type { UpdateAvailable } from '@/api/types/UpdateAvailable'
import type { VersionInfo } from '@/api/types/VersionInfo'

/** Results per page; the backend allows up to 20. */
export const PAGE_SIZE = 10

const modsKey = (id: string) => ['servers', 'mods', id] as const

export function useMods(id: string) {
  return useQuery({
    queryKey: modsKey(id),
    queryFn: () => apiFetch<ModsOverview>(`/api/v1/servers/${id}/mods`),
  })
}

export function useModSearch(id: string, query: string, page: number, enabled: boolean) {
  return useQuery({
    queryKey: [...modsKey(id), 'search', query, page],
    queryFn: () =>
      apiFetch<SearchResult>(
        `/api/v1/servers/${id}/mods/search?${new URLSearchParams({
          query,
          offset: String(page * PAGE_SIZE),
          limit: String(PAGE_SIZE),
        })}`,
      ),
    enabled,
    placeholderData: keepPreviousData,
    // Modrinth results are cached by the backend; do not refetch on focus.
    staleTime: 5 * 60 * 1000,
  })
}

/** Share the Modrinth cache window and skip checks on empty servers. */
export function useModUpdates(id: string, enabled: boolean) {
  return useQuery({
    queryKey: [...modsKey(id), 'updates'],
    queryFn: () => apiFetch<UpdateAvailable[]>(`/api/v1/servers/${id}/mods/updates`),
    enabled,
    staleTime: 10 * 60 * 1000,
    retry: false,
  })
}

export function useInstallMod(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (projectId: string) =>
      apiFetch<InstallResult>(`/api/v1/servers/${id}/mods`, {
        method: 'POST',
        body: { project_id: projectId },
      }),
    onSettled: () => queryClient.invalidateQueries({ queryKey: modsKey(id) }),
  })
}

export function useUpdateMod(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (projectId: string) =>
      apiFetch<InstallResult>(`/api/v1/servers/${id}/mods/${encodeURIComponent(projectId)}/update`, {
        method: 'POST',
      }),
    onSettled: () => queryClient.invalidateQueries({ queryKey: modsKey(id) }),
  })
}

export function useRemoveMod(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (projectId: string) =>
      apiFetch<RemoveResult>(`/api/v1/servers/${id}/mods/${encodeURIComponent(projectId)}`, {
        method: 'DELETE',
      }),
    onSettled: () => queryClient.invalidateQueries({ queryKey: modsKey(id) }),
  })
}

/** Installs the missing required dependencies of everything installed. */
export function useCheckDependencies(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: () => apiFetch<DependencyCheck>(`/api/v1/servers/${id}/mods/check-dependencies`, { method: 'POST' }),
    onSettled: () => queryClient.invalidateQueries({ queryKey: modsKey(id) }),
  })
}

/** Removes auto-installed dependencies nothing needs any more. */
export function useRemoveOrphans(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: () => apiFetch<ModRef[]>(`/api/v1/servers/${id}/mods/remove-orphans`, { method: 'POST' }),
    onSettled: () => queryClient.invalidateQueries({ queryKey: modsKey(id) }),
  })
}

export function useModpackSearch(query: string, gameVersion: string | undefined) {
  return useQuery({
    queryKey: ['modrinth', 'modpacks', query, gameVersion ?? ''],
    queryFn: () =>
      apiFetch<SearchResult>(
        `/api/v1/modrinth/modpacks?${new URLSearchParams({
          query,
          limit: String(PAGE_SIZE),
          ...(gameVersion ? { game_version: gameVersion } : {}),
        })}`,
      ),
    placeholderData: keepPreviousData,
    staleTime: 5 * 60 * 1000,
  })
}

export function useModpackVersions(projectId: string | undefined) {
  return useQuery({
    queryKey: ['modrinth', 'modpack-versions', projectId ?? ''],
    queryFn: () =>
      apiFetch<VersionInfo[]>(`/api/v1/modrinth/modpacks/${encodeURIComponent(projectId ?? '')}/versions`),
    enabled: projectId !== undefined,
    staleTime: 5 * 60 * 1000,
  })
}

export function useAutomaticUpdates(id: string) {
  const client = useQueryClient()
  return useMutation({
    mutationFn: (enabled: boolean) =>
      apiFetch<void>(`/api/v1/servers/${id}/mods/automatic`, { method: 'PUT', body: { enabled } }),
    onSuccess: () => client.invalidateQueries({ queryKey: modsKey(id), exact: true }),
  })
}
