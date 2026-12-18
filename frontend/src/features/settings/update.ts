import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import type { UpdateInfo } from '@/api/types/UpdateInfo'

const key = ['craftd-update'] as const
const url = '/api/v1/system/update'

/** Host updater state; polled fast while an update is requested or running. */
export function useUpdateInfo(admin: boolean) {
  return useQuery({
    queryKey: key,
    enabled: admin,
    retry: false,
    // Errors keep the last data: the panel is down while it restarts.
    refetchInterval: (query) => (busy(query.state.data) ? 2000 : 60000),
    queryFn: () => apiFetch<UpdateInfo>(url),
  })
}

export function useRequestUpdate() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (version: string) => apiFetch<UpdateInfo>(url, { method: 'POST', body: { version } }),
    onSuccess: (info) => queryClient.setQueryData(key, info),
  })
}

export function busy(info: UpdateInfo | undefined): boolean {
  return info != null && (info.running || info.pending != null)
}

export const bare = (version: string) => version.replace(/^v/, '')

export type UpdateView =
  | { kind: 'busy'; phase: string; version: string | null }
  | { kind: 'ok'; version: string; reload: boolean }
  | { kind: 'failed'; version: string | null; error: string | null; rolledBack: boolean }
  | { kind: 'idle' }

/** What the update card shows, from the host's status and the running build. */
export function updateView(info: UpdateInfo | undefined, current: string): UpdateView {
  if (!info) return { kind: 'idle' }
  if (info.pending) return { kind: 'busy', phase: 'queued', version: info.pending.version }
  const status = info.status
  if (!status) return { kind: 'idle' }
  if (info.running) return { kind: 'busy', phase: status.phase, version: status.version }
  if (status.result === 'ok' && status.version) {
    return { kind: 'ok', version: status.version, reload: bare(current) !== status.version }
  }
  if (status.result === 'failed' || status.result === 'rolled_back') {
    return { kind: 'failed', version: status.version, error: status.error, rolledBack: status.result === 'rolled_back' }
  }
  return { kind: 'idle' }
}
