import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import type { AutostartRequest } from '@/api/types/AutostartRequest'
import type { CrashRequest } from '@/api/types/CrashRequest'
import type { CrashSettings } from '@/api/types/CrashSettings'
import type { ScheduleRequest } from '@/api/types/ScheduleRequest'
import type { ScheduleView } from '@/api/types/ScheduleView'
import type { ServerSchedules } from '@/api/types/ServerSchedules'

const schedulesKey = ['schedules'] as const
const serverKey = (id: string) => [...schedulesKey, id] as const

const base = (serverId: string) => `/api/v1/servers/${serverId}`

/** Refresh interval for next/last run and history; paused in hidden tabs. */
const REFRESH_MS = 15_000

export function useServerSchedules(serverId: string) {
  return useQuery({
    queryKey: serverKey(serverId),
    queryFn: () => apiFetch<ServerSchedules>(`${base(serverId)}/schedules`),
    refetchInterval: REFRESH_MS,
  })
}

export function useCreateSchedule(serverId: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (request: ScheduleRequest) =>
      apiFetch<ScheduleView>(`${base(serverId)}/schedules`, {
        method: 'POST',
        body: request,
      }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: serverKey(serverId) }),
  })
}

export function useUpdateSchedule(serverId: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ id, request }: { id: number; request: ScheduleRequest }) =>
      apiFetch<ScheduleView>(`${base(serverId)}/schedules/${id}`, {
        method: 'PUT',
        body: request,
      }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: serverKey(serverId) }),
  })
}

export function useDeleteSchedule(serverId: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (id: number) => apiFetch<void>(`${base(serverId)}/schedules/${id}`, { method: 'DELETE' }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: serverKey(serverId) }),
  })
}

export function useSaveAutostart(serverId: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (request: AutostartRequest) =>
      apiFetch<AutostartRequest>(`${base(serverId)}/autostart`, { method: 'PUT', body: request }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: serverKey(serverId) }),
  })
}

export function useSaveCrashPolicy(serverId: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (request: CrashRequest) =>
      apiFetch<CrashSettings>(`${base(serverId)}/crash-policy`, {
        method: 'PUT',
        body: request,
      }),
    onSuccess: () =>
      Promise.all([
        queryClient.invalidateQueries({ queryKey: serverKey(serverId) }),
        queryClient.invalidateQueries({ queryKey: ['servers'] }),
      ]),
  })
}
