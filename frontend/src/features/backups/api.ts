import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import type { BackupItem } from '@/api/types/BackupItem'
import type { BackupList } from '@/api/types/BackupList'
import type { BackupSettings } from '@/api/types/BackupSettings'
import type { ScheduleRequest } from '@/api/types/ScheduleRequest'
import type { ScheduleView } from '@/api/types/ScheduleView'
import type { ServerBackups } from '@/api/types/ServerBackups'
import { pollInterval } from './progress'

const backupsKey = ['backups'] as const
const allKey = [...backupsKey, 'all'] as const
const serverKey = (id: string) => [...backupsKey, 'server', id] as const
const settingsKey = [...backupsKey, 'settings'] as const

const base = (serverId: string) => `/api/v1/servers/${serverId}/backups`

export function downloadUrl(serverId: string, backupId: string): string {
  return `${base(serverId)}/${backupId}/download`
}

/** Backups of all servers the user may manage; polled fast while a job runs. */
export function useAllBackups() {
  return useQuery({
    queryKey: allKey,
    queryFn: () => apiFetch<BackupList>('/api/v1/backups'),
    refetchInterval: (query) => pollInterval((query.state.data?.jobs.length ?? 0) > 0),
  })
}

export function useServerBackups(serverId: string) {
  return useQuery({
    queryKey: serverKey(serverId),
    queryFn: () => apiFetch<ServerBackups>(base(serverId)),
    refetchInterval: (query) => pollInterval(query.state.data?.job != null),
  })
}

/** Everything a backup action changes: the lists and the server status. */
function useRefresh() {
  const queryClient = useQueryClient()
  return () =>
    Promise.all([
      queryClient.invalidateQueries({ queryKey: backupsKey }),
      queryClient.invalidateQueries({ queryKey: ['servers'] }),
    ])
}

export function useCreateBackup() {
  const refresh = useRefresh()
  return useMutation({
    mutationFn: (serverId: string) => apiFetch<BackupItem>(base(serverId), { method: 'POST' }),
    onSettled: refresh,
  })
}

export function useDeleteBackup() {
  const refresh = useRefresh()
  return useMutation({
    mutationFn: ({ serverId, backupId }: { serverId: string; backupId: string }) =>
      apiFetch<void>(`${base(serverId)}/${backupId}`, { method: 'DELETE' }),
    onSettled: refresh,
  })
}

export function useRestoreBackup() {
  const refresh = useRefresh()
  return useMutation({
    mutationFn: ({
      serverId,
      backupId,
      startAfter,
    }: {
      serverId: string
      backupId: string
      startAfter: boolean
    }) =>
      apiFetch<void>(`${base(serverId)}/${backupId}/restore`, {
        method: 'POST',
        body: { confirm: true, start_after: startAfter },
      }),
    onSettled: refresh,
  })
}

export function useSaveSchedule(serverId: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (request: ScheduleRequest) =>
      apiFetch<ScheduleView>(`${base(serverId)}/schedule`, { method: 'PUT', body: request }),
    onSuccess: (schedule) =>
      queryClient.setQueryData<ServerBackups>(serverKey(serverId), (old) =>
        old ? { ...old, schedule } : old,
      ),
  })
}

export function useBackupSettings(enabled: boolean) {
  return useQuery({
    queryKey: settingsKey,
    queryFn: () => apiFetch<BackupSettings>('/api/v1/backups/settings'),
    enabled,
  })
}

export function useSaveBackupSettings() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (backupDir: string | null) =>
      apiFetch<BackupSettings>('/api/v1/backups/settings', {
        method: 'PUT',
        body: { backup_dir: backupDir },
      }),
    onSuccess: (settings) => queryClient.setQueryData(settingsKey, settings),
  })
}
