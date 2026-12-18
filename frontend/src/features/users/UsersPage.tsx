import { useState, type FormEvent, type ReactNode } from 'react'
import { KeyRound, Trash2, UserPlus } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { Role } from '@/api/types/Role'
import type { UserSummary } from '@/api/types/UserSummary'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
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
  useUpdateRole,
  useUsers,
} from './api'

type DialogState =
  | { kind: 'create' }
  | { kind: 'password'; user: UserSummary }
  | { kind: 'delete'; user: UserSummary }
  | null

export default function UsersPage() {
  const { t, i18n } = useTranslation()
  const { data: me } = useMe()
  const users = useUsers()
  const updateRole = useUpdateRole()
  const [dialog, setDialog] = useState<DialogState>(null)
  const close = () => setDialog(null)
  const dateFormat = new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: 'medium' })

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div>
          <h1 className="text-2xl font-semibold tracking-tight">{t('pages.users.title')}</h1>
          <p className="text-muted-foreground">{t('pages.users.description')}</p>
        </div>
        <Button onClick={() => setDialog({ kind: 'create' })}>
          <UserPlus />
          {t('users.create')}
        </Button>
      </div>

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
                        value={user.role}
                        disabled={self || updateRole.isPending}
                        onChange={(role) => updateRole.mutate({ id: user.id, role })}
                      />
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

      <p className="text-sm text-muted-foreground">{t('users.rolesHelp')}</p>

      {dialog?.kind === 'create' && <CreateUserDialog onClose={close} />}
      {dialog?.kind === 'password' && <ResetPasswordDialog user={dialog.user} onClose={close} />}
      {dialog?.kind === 'delete' && <DeleteUserDialog user={dialog.user} onClose={close} />}
    </div>
  )
}

function RoleSelect(props: {
  id: string
  label?: string
  value: Role
  disabled?: boolean
  onChange: (role: Role) => void
}) {
  const { t } = useTranslation()
  const items = Object.fromEntries(ROLES.map((r) => [r, t(`roles.${r}`)]))
  return (
    <Select
      items={items}
      value={props.value}
      disabled={props.disabled}
      onValueChange={(v) => {
        if (v && v !== props.value) props.onChange(v as Role)
      }}
    >
      <SelectTrigger id={props.id} aria-label={props.label} className="min-w-36">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {ROLES.map((r) => (
          <SelectItem key={r} value={r}>
            {items[r]}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}

/** Dialog with a form; submitting runs `onSubmit`. */
function FormDialog(props: {
  title: string
  description: string
  submitLabel: string
  destructive?: boolean
  pending: boolean
  error?: string
  onSubmit: () => void
  onClose: () => void
  children?: ReactNode
}) {
  const { t } = useTranslation()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    props.onSubmit()
  }
  return (
    <Dialog open onOpenChange={(open) => !open && props.onClose()}>
      <DialogContent>
        <form onSubmit={submit} noValidate className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>{props.title}</DialogTitle>
            <DialogDescription>{props.description}</DialogDescription>
          </DialogHeader>
          {props.error && (
            <Alert variant="destructive" role="alert">
              <AlertDescription>{props.error}</AlertDescription>
            </Alert>
          )}
          {props.children}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={props.onClose}>
              {t('common.cancel')}
            </Button>
            <Button
              type="submit"
              variant={props.destructive ? 'destructive' : 'default'}
              disabled={props.pending}
            >
              {props.pending ? t('auth.pending') : props.submitLabel}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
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
      description={t('users.createDescription')}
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
        hint={t('auth.usernameHint')}
        autoFocus
      />
      <div className="flex flex-col gap-2">
        <Label htmlFor="new-role">{t('users.role')}</Label>
        <RoleSelect id="new-role" value={role} onChange={setRole} />
      </div>
      <Field
        id="new-password"
        type="password"
        label={t('auth.password')}
        value={password}
        onChange={setPassword}
        autoComplete="new-password"
        hint={t('auth.passwordHint', { min: PASSWORD_MIN })}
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
        hint={t('auth.passwordHint', { min: PASSWORD_MIN })}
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
