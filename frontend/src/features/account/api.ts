import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import type { BackupCodes } from '@/api/types/BackupCodes'
import type { TotpConfirmRequest } from '@/api/types/TotpConfirmRequest'
import type { TotpEnableRequest } from '@/api/types/TotpEnableRequest'
import type { TotpSetup } from '@/api/types/TotpSetup'
import type { TotpSetupRequest } from '@/api/types/TotpSetupRequest'
import type { TotpStatus } from '@/api/types/TotpStatus'

const totpKey = ['account', 'totp'] as const

export function useTotpStatus() {
  return useQuery({
    queryKey: totpKey,
    queryFn: () => apiFetch<TotpStatus>('/api/v1/account/totp'),
  })
}

/** Mutation that refreshes the 2FA status afterwards. */
function useTotpMutation<T, R>(fn: (vars: T) => Promise<R>) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: fn,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: totpKey }),
  })
}

export function useStartTotpSetup() {
  return useMutation({
    mutationFn: (body: TotpSetupRequest) =>
      apiFetch<TotpSetup>('/api/v1/account/totp/setup', { method: 'POST', body }),
  })
}

export function useEnableTotp() {
  return useTotpMutation((body: TotpEnableRequest) =>
    apiFetch<BackupCodes>('/api/v1/account/totp/enable', { method: 'POST', body }),
  )
}

export function useDisableTotp() {
  return useTotpMutation((body: TotpConfirmRequest) =>
    apiFetch<void>('/api/v1/account/totp/disable', { method: 'POST', body }),
  )
}

export function useRegenerateBackupCodes() {
  return useTotpMutation((body: TotpConfirmRequest) =>
    apiFetch<BackupCodes>('/api/v1/account/totp/backup-codes', { method: 'POST', body }),
  )
}
