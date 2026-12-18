import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ApiError, apiFetch } from '@/api/client'
import type { LoginRequest } from '@/api/types/LoginRequest'
import type { LoginResponse } from '@/api/types/LoginResponse'
import type { SetupRequest } from '@/api/types/SetupRequest'
import type { SetupStatus } from '@/api/types/SetupStatus'
import type { TotpLoginRequest } from '@/api/types/TotpLoginRequest'
import type { User } from '@/api/types/User'

export const meKey = ['auth', 'me'] as const
export const setupKey = ['setup'] as const

export function useSetupStatus() {
  return useQuery({
    queryKey: setupKey,
    queryFn: () => apiFetch<SetupStatus>('/api/v1/setup'),
    staleTime: Infinity,
  })
}

/** The logged-in user, or `null` without a valid session. */
export function useMe(enabled = true) {
  return useQuery({
    queryKey: meKey,
    enabled,
    staleTime: Infinity,
    queryFn: async () => {
      try {
        return await apiFetch<User>('/api/v1/auth/me')
      } catch (e) {
        if (e instanceof ApiError && e.status === 401) return null
        throw e
      }
    },
  })
}

function useSignedIn() {
  const queryClient = useQueryClient()
  return (user: User) => {
    queryClient.setQueryData<SetupStatus>(setupKey, { needs_setup: false })
    queryClient.setQueryData<User | null>(meKey, user)
  }
}

/** Password step. Resolves to `totp_required` when a second step is needed. */
export function useLogin() {
  const signedIn = useSignedIn()
  return useMutation({
    mutationFn: (body: LoginRequest) =>
      apiFetch<LoginResponse>('/api/v1/auth/login', { method: 'POST', body }),
    onSuccess: (res) => {
      if (res.status === 'ok') signedIn(res.user)
    },
  })
}

/** Second login step with a TOTP or backup code. */
export function useTotpLogin() {
  const onSuccess = useSignedIn()
  return useMutation({
    mutationFn: (body: TotpLoginRequest) =>
      apiFetch<User>('/api/v1/auth/login/totp', { method: 'POST', body }),
    onSuccess,
  })
}

export function useSetup() {
  const onSuccess = useSignedIn()
  return useMutation({
    mutationFn: (body: SetupRequest) => apiFetch<User>('/api/v1/setup', { method: 'POST', body }),
    onSuccess,
  })
}

export function useLogout() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: () => apiFetch<void>('/api/v1/auth/logout', { method: 'POST' }),
    onSettled: () => {
      queryClient.removeQueries({ predicate: (q) => q.queryKey[0] !== setupKey[0] })
      queryClient.setQueryData<User | null>(meKey, null)
    },
  })
}
