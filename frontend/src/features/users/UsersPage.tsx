import { useState } from 'react'
import { KeyRound, ShieldOff, Trash2, UserPlus } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { CustomRoles } from './CustomRoles'
import type { CustomRole } from '@/api/types/CustomRole'
import type { Role } from '@/api/types/Role'
import type { UserSummary } from '@/api/types/UserSummary'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { FormDialog } from '@/components/FormDialog'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { useMe } from '@/features/auth/api'
import { Field } from '@/features/auth/AuthCard'
import { errorMessage, PASSWORD_MIN, USERNAME_PATTERN } from '@/features/auth/errors'
import {
  ROLES,
  useCreateUser,
  useDeleteUser,
  useResetPassword,
  useResetTotp,
  useUpdateRole,
  useUsers,
  useCustomRoles,
} from './api'

type DialogState =
  | { kind: 'create' }
  | { kind: 'password'; user: UserSummary }
  | { kind: 'delete'; user: UserSummary }
  | { kind: 'totp'; user: UserSummary }
  | null

export default function UsersPage() {
  const { t, i18n } = useTranslation()
  const { data: me } = useMe()
  const users = useUsers()
  const roles = useCustomRoles()
  const updateRole = useUpdateRole()
  const [dialog, setDialog] = useState<DialogState>(null)
  const close = () => setDialog(null)
  const dateFormat = new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: 'medium' })

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div>
          <h1 className="text-2xl font-semibold tracking-tight">{t('pages.users.title')}</h1>
        </div>
        <Button onClick={() => setDialog({ kind: 'create' })}>
          <UserPlus />
          {t('users.create')}
        </Button>
      </div>

      <CustomRoles />

      {updateRole.isError && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, updateRole.error)}</AlertDescription>
        </Alert>
      )}
      {users.isError && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, users.error)}</AlertDescription>
        </Alert>
      )}
      {users.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}

      {users.data && (
        <div className="rounded-lg border">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>{t('auth.username')}</TableHead>
                <TableHead>{t('users.role')}</TableHead>
                <TableHead className="hidden md:table-cell">{t('users.twoFactor')}</TableHead>
                <TableHead className="hidden sm:table-cell">{t('users.created')}</TableHead>
                <TableHead className="text-right">{t('users.actions')}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {users.data.map((user) => {
                const self = user.id === me?.id
                return (
                  <TableRow key={user.id}>
                    <TableCell className="font-medium">
                      {user.username}
                      {self && (
                        <Badge variant="secondary" className="ml-2">
                          {t('users.you')}
                        </Badge>
                      )}
                    </TableCell>
                    <TableCell>
                      <RoleSelect
                        id={`role-${user.id}`}
                        label={t('users.roleOf', { username: user.username })}
                        value={user.custom_role_id == null ? user.role : String(user.custom_role_id)}
                        custom={roles.data}
                        disabled={self || updateRole.isPending}
                        onChange={(value) => updateRole.mutate(/^\d+$/.test(value)
                          ? { id: user.id, role: 'viewer', custom_role_id: Number(value) }
                          : { id: user.id, role: value as Role })}
                      />
                    </TableCell>
                    <TableCell className="hidden md:table-cell">
                      <Badge variant={user.totp_enabled ? 'default' : 'outline'}>
                        {user.totp_enabled ? t('users.totpOn') : t('users.totpOff')}
                      </Badge>
                    </TableCell>
                    <TableCell className="hidden text-muted-foreground sm:table-cell">
                      {dateFormat.format(new Date(user.created_at * 1000))}
                    </TableCell>
                    <TableCell className="text-right whitespace-nowrap">
                      <Button
                        variant="ghost"
                        size="icon"
                        aria-label={t('users.resetPassword')}
                        title={t('users.resetPassword')}
                        onClick={() => setDialog({ kind: 'password', user })}
                      >
                        <KeyRound />
                      </Button>
                      {user.totp_enabled && !self && (
                        <Button
                          variant="ghost"
                          size="icon"
                          aria-label={t('users.resetTotp')}
                          title={t('users.resetTotp')}
                          onClick={() => setDialog({ kind: 'totp', user })}
                        >
                          <ShieldOff />
                        </Button>
                      )}
                      <Button
                        variant="ghost"
                        size="icon"
                        aria-label={t('users.delete')}
                        title={self ? t('errors.cannot_delete_self') : t('users.delete')}
                        disabled={self}
                        onClick={() => setDialog({ kind: 'delete', user })}
                      >
                        <Trash2 />
                      </Button>
                    </TableCell>
                  </TableRow>
                )
              })}
            </TableBody>
          </Table>
        </div>
      )}


      {dialog?.kind === 'create' && <CreateUserDialog onClose={close} />}
      {dialog?.kind === 'password' && <ResetPasswordDialog user={dialog.user} onClose={close} />}
      {dialog?.kind === 'delete' && <DeleteUserDialog user={dialog.user} onClose={close} />}
      {dialog?.kind === 'totp' && <ResetTotpDialog user={dialog.user} onClose={close} />}
    </div>
  )
}

function RoleSelect(props: {
  id: string
  label?: string
  value: string
  custom?: CustomRole[]
  disabled?: boolean
  onChange: (role: string) => void
}) {
  const { t } = useTranslation()
  const items = Object.fromEntries([
    ...ROLES.map(r => [r, t(`roles.${r}`)]),
    ...(props.custom ?? []).map(role => [String(role.id), role.name]),
  ])
  return (
    <Select
      items={items}
      value={props.value}
      disabled={props.disabled}
      onValueChange={(v) => {
        if (v && v !== props.value) props.onChange(v)
      }}
    >
      <SelectTrigger id={props.id} aria-label={props.label} className="min-w-36">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {Object.keys(items).sort((a, b) => Number(/^\d+$/.test(a)) - Number(/^\d+$/.test(b))).map((r) => (
          <SelectItem key={r} value={r}>
            {items[r]}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}

/** Client-side password checks; returns a translated message or `undefined`. */
function usePasswordCheck() {
  const { t } = useTranslation()
  return (password: string, confirm: string) => {
    if (password.length < PASSWORD_MIN) return t('auth.validation.passwordLength', { min: PASSWORD_MIN })
    if (password !== confirm) return t('auth.validation.passwordMismatch')
    return undefined
  }
}

function CreateUserDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation()
  const create = useCreateUser()
  const checkPassword = usePasswordCheck()
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [role, setRole] = useState<Role>('viewer')
  const [invalid, setInvalid] = useState<string>()

  const submit = () => {
    const name = username.trim()
    const problem = !USERNAME_PATTERN.test(name)
      ? t('auth.validation.username')
      : checkPassword(password, confirm)
    setInvalid(problem)
    if (problem) return
    create.mutate({ username: name, password, role }, { onSuccess: onClose })
  }

  return (
    <FormDialog
      title={t('users.createTitle')}
      submitLabel={t('users.create')}
      pending={create.isPending}
      error={invalid ?? (create.isError ? errorMessage(t, create.error) : undefined)}
      onSubmit={submit}
      onClose={onClose}
    >
      <Field
        id="new-username"
        label={t('auth.username')}
        value={username}
        onChange={setUsername}
        autoComplete="off"
        autoFocus
      />
      <div className="flex flex-col gap-2">
        <Label htmlFor="new-role">{t('users.role')}</Label>
        <RoleSelect id="new-role" value={role} onChange={value => setRole(value as Role)} />
      </div>
      <Field
        id="new-password"
        type="password"
        label={t('auth.password')}
        value={password}
        onChange={setPassword}
        autoComplete="new-password"
      />
      <Field
        id="new-password-confirm"
        type="password"
        label={t('auth.confirmPassword')}
        value={confirm}
        onChange={setConfirm}
        autoComplete="new-password"
      />
    </FormDialog>
  )
}

function ResetPasswordDialog({ user, onClose }: { user: UserSummary; onClose: () => void }) {
  const { t } = useTranslation()
  const reset = useResetPassword()
  const checkPassword = usePasswordCheck()
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [invalid, setInvalid] = useState<string>()

  const submit = () => {
    const problem = checkPassword(password, confirm)
    setInvalid(problem)
    if (problem) return
    reset.mutate({ id: user.id, password }, { onSuccess: onClose })
  }

  return (
    <FormDialog
      title={t('users.resetPasswordTitle', { username: user.username })}
      description={t('users.resetPasswordDescription')}
      submitLabel={t('users.resetPassword')}
      pending={reset.isPending}
      error={invalid ?? (reset.isError ? errorMessage(t, reset.error) : undefined)}
      onSubmit={submit}
      onClose={onClose}
    >
      <Field
        id="reset-password"
        type="password"
        label={t('auth.password')}
        value={password}
        onChange={setPassword}
        autoComplete="new-password"
        autoFocus
      />
      <Field
        id="reset-password-confirm"
        type="password"
        label={t('auth.confirmPassword')}
        value={confirm}
        onChange={setConfirm}
        autoComplete="new-password"
      />
    </FormDialog>
  )
}

function DeleteUserDialog({ user, onClose }: { user: UserSummary; onClose: () => void }) {
  const { t } = useTranslation()
  const remove = useDeleteUser()
  return (
    <FormDialog
      title={t('users.deleteTitle', { username: user.username })}
      description={t('users.deleteDescription')}
      submitLabel={t('users.delete')}
      destructive
      pending={remove.isPending}
      error={remove.isError ? errorMessage(t, remove.error) : undefined}
      onSubmit={() => remove.mutate(user.id, { onSuccess: onClose })}
      onClose={onClose}
    />
  )
}

function ResetTotpDialog({ user, onClose }: { user: UserSummary; onClose: () => void }) {
  const { t } = useTranslation()
  const reset = useResetTotp()
  return (
    <FormDialog
      title={t('users.resetTotpTitle', { username: user.username })}
      description={t('users.resetTotpDescription')}
      submitLabel={t('users.resetTotp')}
      destructive
      pending={reset.isPending}
      error={reset.isError ? errorMessage(t, reset.error) : undefined}
      onSubmit={() => reset.mutate(user.id, { onSuccess: onClose })}
      onClose={onClose}
    />
  )
}
