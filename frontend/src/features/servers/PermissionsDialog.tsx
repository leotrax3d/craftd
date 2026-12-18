import { useTranslation } from 'react-i18next'
import type { Permission } from '@/api/types/Permission'
import type { Role } from '@/api/types/Role'
import type { Server } from '@/api/types/Server'
import type { ServerGrant } from '@/api/types/ServerGrant'
import type { UserSummary } from '@/api/types/UserSummary'
import { FormDialog } from '@/components/FormDialog'
import { Badge } from '@/components/ui/badge'
import { Checkbox } from '@/components/ui/checkbox'
import { errorMessage } from '@/features/auth/errors'
import { useUsers } from '@/features/users/api'
import { PERMISSIONS, useServerGrants, useSetGrant } from './api'

/** What a user of this role can effectively be allowed (viewers are read-only). */
function allowedFor(role: Role): readonly Permission[] {
  return role === 'viewer' ? ['view'] : PERMISSIONS
}

/** Admin dialog to choose which permissions each user has on one server. */
export function PermissionsDialog({ server, onClose }: { server: Server; onClose: () => void }) {
  const { t } = useTranslation()
  const users = useUsers()
  const grants = useServerGrants(server.id)
  const setGrant = useSetGrant(server.id)

  // Admins have every permission anyway.
  const candidates = (users.data ?? []).filter((u) => u.role !== 'admin')
  const grantOf = (userId: number): ServerGrant | undefined =>
    grants.data?.find((g) => g.user_id === userId)

  const toggle = (user: UserSummary, permission: Permission, on: boolean) => {
    const current = new Set(grantOf(user.id)?.permissions ?? [])
    if (on) current.add(permission)
    else current.delete(permission)
    // `view` is implied by every other permission.
    if (permission === 'view' && !on) current.clear()
    const permissions = PERMISSIONS.filter((p) => current.has(p))
    setGrant.mutate({ userId: user.id, permissions })
  }

  const error = users.error ?? grants.error ?? setGrant.error
  return (
    <FormDialog
      title={t('servers.access.title', { name: server.name })}
      description={t('servers.access.description')}
      error={error ? errorMessage(t, error) : undefined}
      onSubmit={onClose}
      onClose={onClose}
    >
      {(users.isPending || grants.isPending) && (
        <p className="text-muted-foreground">{t('auth.loading')}</p>
      )}
      {users.data && grants.data && candidates.length === 0 && (
        <p className="text-sm text-muted-foreground">{t('servers.access.noUsers')}</p>
      )}
      <div className="flex max-h-[50vh] flex-col gap-4 overflow-y-auto">
        {users.data &&
          grants.data &&
          candidates.map((user) => {
            const isOwner = user.id === server.owner_user_id
            const granted = grantOf(user.id)?.permissions ?? []
            const allowed = allowedFor(user.role)
            return (
              <fieldset key={user.id} className="flex flex-col gap-2 rounded-lg border p-3">
                <legend className="flex items-center gap-2 px-1 text-sm font-medium">
                  {user.username}
                  <Badge variant="outline">{t(`roles.${user.role}`)}</Badge>
                  {isOwner && <Badge variant="secondary">{t('servers.access.owner')}</Badge>}
                </legend>
                {isOwner ? (
                  <p className="text-sm text-muted-foreground">{t('servers.access.ownerHint')}</p>
                ) : (
                  <div className="grid grid-cols-2 gap-2 text-sm">
                    {allowed.map((p) => (
                      <label key={p} className="flex items-center gap-2">
                        <Checkbox
                          checked={granted.includes(p)}
                          disabled={setGrant.isPending}
                          // View cannot be removed while other permissions remain.
                          // Granting any permission adds it automatically.
                          onCheckedChange={(on) => toggle(user, p, on)}
                        />
                        {t(`servers.access.permissions.${p}`)}
                      </label>
                    ))}
                  </div>
                )}
                {user.role === 'viewer' && !isOwner && (
                  <p className="text-xs text-muted-foreground">{t('servers.access.viewerHint')}</p>
                )}
              </fieldset>
            )
          })}
      </div>
    </FormDialog>
  )
}
