import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import type { CustomRole } from '@/api/types/CustomRole'
import type { RoleDefinition } from '@/api/types/RoleDefinition'
import { apiFetch } from '@/api/client'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { FormDialog } from '@/components/FormDialog'
import { errorMessage } from '@/features/auth/errors'
import { PERMISSIONS } from '@/features/servers/api'
import { useCustomRoles } from './api'

type Dialog = { mode: 'edit'; role?: CustomRole } | { mode: 'delete'; role: CustomRole }

export function CustomRoles() {
  const { t } = useTranslation()
  const roles = useCustomRoles()
  const client = useQueryClient()
  const [dialog, open] = useState<Dialog>()
  const [form, set] = useState<RoleDefinition>({ name: '', permissions: ['view'] })
  const save = useMutation({
    mutationFn: async () => {
      const path = '/api/v1/roles' + (dialog?.role ? '/' + dialog.role.id : '')
      if (dialog?.mode === 'delete') await apiFetch<void>(path, { method: 'DELETE' })
      else await apiFetch<CustomRole>(path, { method: dialog?.role ? 'PUT' : 'POST', body: form })
    },
    onSuccess: async () => {
      await Promise.all(['roles', 'users', 'audit', 'servers'].map(key => client.invalidateQueries({ queryKey: [key] })))
      open(undefined)
    },
  })
  const edit = (role?: CustomRole) => {
    save.reset()
    set(role ? { name: role.name, permissions: role.permissions } : { name: '', permissions: ['view'] })
    open({ mode: 'edit', role })
  }
  return (
    <section className="space-y-3 rounded-lg border p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="font-semibold">{t('customRoles.title')}</h2>
        <Button size="sm" variant="outline" onClick={() => edit()}>{t('customRoles.add')}</Button>
      </div>
      <p className="text-sm text-muted-foreground">{t('customRoles.hint')}</p>
      {roles.error && <p role="alert">{errorMessage(t, roles.error)}</p>}
      <ul className="space-y-3">
        {roles.data?.map(role => (
          <li key={role.id} className="flex flex-wrap items-center justify-between gap-2">
            <div className="min-w-0">
              <p className="break-words font-medium">{role.name}</p>
              <p className="text-sm text-muted-foreground">
                {role.permissions.map(p => t(`servers.access.permissions.${p}`)).join(', ')}
              </p>
            </div>
            <div className="flex gap-2">
              <Button size="sm" variant="outline" onClick={() => edit(role)}>{t('customRoles.edit')}</Button>
              <Button size="sm" variant="ghost" onClick={() => { save.reset(); open({ mode: 'delete', role }) }}>
                {t('customRoles.delete')}
              </Button>
            </div>
          </li>
        ))}
      </ul>
      {dialog && (
        <FormDialog
          title={t(dialog.mode === 'delete' ? 'customRoles.delete' : dialog.role ? 'customRoles.edit' : 'customRoles.add')}
          description={dialog.mode === 'delete' ? t('customRoles.deleteHint', { name: dialog.role.name }) : undefined}
          submitLabel={t(dialog.mode === 'delete' ? 'customRoles.delete' : 'serverSettings.save')}
          destructive={dialog.mode === 'delete'}
          pending={save.isPending}
          error={save.error ? errorMessage(t, save.error) : undefined}
          onSubmit={() => save.mutate()}
          onClose={() => open(undefined)}
        >
          {dialog.mode === 'edit' && <>
            <label className="grid gap-2 text-sm">
              {t('customRoles.name')}
              <Input value={form.name} maxLength={48} required onChange={event => set({ ...form, name: event.target.value })} />
            </label>
            <div className="grid grid-cols-2 gap-3 text-sm">
              {PERMISSIONS.map(permission => (
                <label key={permission} className="flex items-center gap-2">
                  <Checkbox checked={form.permissions.includes(permission)} disabled={permission === 'view'}
                    onCheckedChange={on => set({ ...form, permissions: on
                      ? [...form.permissions, permission]
                      : form.permissions.filter(p => p !== permission) })} />
                  {t(`servers.access.permissions.${permission}`)}
                </label>
              ))}
            </div>
          </>}
        </FormDialog>
      )}
    </section>
  )
}
