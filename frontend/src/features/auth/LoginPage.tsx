import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Navigate, useLocation, useNavigate } from 'react-router-dom'
import { useLogin, useMe, useSetupStatus } from './api'
import { AuthCard, Field, FullScreenMessage } from './AuthCard'
import { errorMessage } from './errors'

/** Only allow redirects to local app paths. */
function redirectTarget(state: unknown): string {
  const from = (state as { from?: unknown } | null)?.from
  return typeof from === 'string' && from.startsWith('/') && !from.startsWith('//') ? from : '/'
}

export default function LoginPage() {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const location = useLocation()
  const status = useSetupStatus()
  const me = useMe(status.data?.needs_setup === false)
  const login = useLogin()
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const target = redirectTarget(location.state)

  if (status.isError) return <FullScreenMessage>{errorMessage(t, status.error)}</FullScreenMessage>
  if (status.isPending) return <FullScreenMessage>{t('auth.loading')}</FullScreenMessage>
  if (status.data.needs_setup) return <Navigate to="/setup" replace />
  if (me.isPending) return <FullScreenMessage>{t('auth.loading')}</FullScreenMessage>
  if (me.data) return <Navigate to={target} replace />

  const submit = () => {
    if (!username.trim() || !password) return
    login.mutate(
      { username: username.trim(), password },
      {
        onSuccess: () => void navigate(target, { replace: true }),
        onError: () => setPassword(''),
      },
    )
  }

  return (
    <AuthCard
      title={t('auth.login.title')}
      description={t('auth.login.description')}
      submitLabel={t('auth.login.submit')}
      pending={login.isPending}
      error={login.isError ? errorMessage(t, login.error) : undefined}
      onSubmit={submit}
    >
      <Field
        id="username"
        label={t('auth.username')}
        value={username}
        onChange={setUsername}
        autoComplete="username"
        autoFocus
      />
      <Field
        id="password"
        type="password"
        label={t('auth.password')}
        value={password}
        onChange={setPassword}
        autoComplete="current-password"
      />
    </AuthCard>
  )
}
