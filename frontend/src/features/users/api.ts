import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import type { AuditPage } from '@/api/types/AuditPage'
import type { CreateUserRequest } from '@/api/types/CreateUserRequest'
import type { Role } from '@/api/types/Role'
import type { UserSummary } from '@/api/types/UserSummary'

export const ROLES: readonly Role[] = ['admin', 'moderator', 'viewer']
export const AUDIT_PER_PAGE = 50

const usersKey = ['users'] as const
const auditKey = ['audit'] as const

export function useUsers() {
  return useQuery({
    queryKey: usersKey,
    queryFn: () => apiFetch<UserSummary[]>('/api/v1/users'),
  })
}

export function useAuditLog(page: number) {
  return useQuery({
    queryKey: [...auditKey, page],
    queryFn: () =>
      apiFetch<AuditPage>(`/api/v1/audit?page=${page}&per_page=${AUDIT_PER_PAGE}`),
    placeholderData: keepPreviousData,
  })
}

/** Mutation that refreshes the user list and audit log afterwards. */
function useUserMutation<T>(fn: (vars: T) => Promise<unknown>) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: fn,
    onSuccess: () =>
      Promise.all([
        queryClient.invalidateQueries({ queryKey: usersKey }),
        queryClient.invalidateQueries({ queryKey: auditKey }),
      ]),
  })
}

export function useCreateUser() {
  return useUserMutation((body: CreateUserRequest) =>
    apiFetch<UserSummary>('/api/v1/users', { method: 'POST', body }),
  )
}

export function useUpdateRole() {
  return useUserMutation(({ id, role }: { id: number; role: Role }) =>
    apiFetch<UserSummary>(`/api/v1/users/${id}/role`, { method: 'PUT', body: { role } }),
  )
}

export function useResetPassword() {
  return useUserMutation(({ id, password }: { id: number; password: string }) =>
    apiFetch<void>(`/api/v1/users/${id}/password`, { method: 'PUT', body: { password } }),
  )
}

export function useDeleteUser() {
  return useUserMutation((id: number) =>
    apiFetch<void>(`/api/v1/users/${id}`, { method: 'DELETE' }),
  )
}

export function useResetTotp() {
  return useUserMutation((id: number) =>
    apiFetch<void>(`/api/v1/users/${id}/totp`, { method: 'DELETE' }),
  )
}
