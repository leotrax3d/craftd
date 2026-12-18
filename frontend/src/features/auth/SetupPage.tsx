import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Navigate, useNavigate } from 'react-router-dom'
import { useSetup, useSetupStatus } from './api'
import { AuthCard, Field, FullScreenMessage } from './AuthCard'
import { PASSWORD_MAX, PASSWORD_MIN, USERNAME_PATTERN, errorMessage } from './errors'

/** First-run wizard: creates the initial admin account. */
export default function SetupPage() {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const status = useSetupStatus()
  const setup = useSetup()
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [localError, setLocalError] = useState<string>()

  if (status.isPending) return <FullScreenMessage>{t('auth.loading')}</FullScreenMessage>
  if (status.isError) return <FullScreenMessage>{errorMessage(t, status.error)}</FullScreenMessage>
  if (!status.data.needs_setup) return <Navigate to="/" replace />

  const submit = () => {
    setup.reset()
    const name = username.trim()
    if (!USERNAME_PATTERN.test(name)) return setLocalError(t('auth.validation.username'))
    if (password.length < PASSWORD_MIN || password.length > PASSWORD_MAX) {
      return setLocalError(t('auth.validation.passwordLength', { min: PASSWORD_MIN }))
    }
    if (password !== confirm) return setLocalError(t('auth.validation.passwordMismatch'))
    setLocalError(undefined)
    setup.mutate(
      { username: name, password },
      { onSuccess: () => void navigate('/', { replace: true }) },
    )
  }

  return (
    <AuthCard
      title={t('auth.setup.title')}
      description={t('auth.setup.description')}
      submitLabel={t('auth.setup.submit')}
      pending={setup.isPending}
      error={localError ?? (setup.isError ? errorMessage(t, setup.error) : undefined)}
      onSubmit={submit}
    >
      <Field
        id="username"
        label={t('auth.username')}
        value={username}
        onChange={setUsername}
        autoComplete="username"
        hint={t('auth.usernameHint')}
        autoFocus
      />
      <Field
        id="password"
        type="password"
        label={t('auth.password')}
        value={password}
        onChange={setPassword}
        autoComplete="new-password"
        hint={t('auth.passwordHint', { min: PASSWORD_MIN })}
      />
      <Field
        id="confirm"
        type="password"
        label={t('auth.confirmPassword')}
        value={confirm}
        onChange={setConfirm}
        autoComplete="new-password"
      />
    </AuthCard>
  )
}
