import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Navigate, useLocation, useNavigate } from 'react-router-dom'
import { useMutation } from '@tanstack/react-query'
import type { LoginResponse } from '@/api/types/LoginResponse'
import { apiFetch, ApiError } from '@/api/client'
import { Button } from '@/components/ui/button'
import { useLogin, useMe, useSetupStatus, useTotpLogin } from './api'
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
  const totpLogin = useTotpLogin()
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [step, setStep] = useState<'password' | 'totp'>('password')
  const [code, setCode] = useState('')
  const passkey = useMutation({
    mutationFn:async()=>{
      const options=await apiFetch<{publicKey:PublicKeyCredentialRequestOptionsJSON}>('/api/v1/auth/passkey/start',{method:'POST',body:{username}})
      const credential=await navigator.credentials.get({publicKey:PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey)})
      if(!credential) throw new Error()
      return apiFetch<LoginResponse>('/api/v1/auth/passkey/finish',{method:'POST',body:credential})
    },
    onSuccess:res=>{
      setPassword('')
      if(res.status==='ok') window.location.reload()
      else setStep('totp')
    }
  })
  const target = redirectTarget(location.state)

  if (status.isError) return <FullScreenMessage>{errorMessage(t, status.error)}</FullScreenMessage>
  if (status.isPending) return <FullScreenMessage>{t('auth.loading')}</FullScreenMessage>
  if (status.data.needs_setup) return <Navigate to="/setup" replace />
  if (me.isPending) return <FullScreenMessage>{t('auth.loading')}</FullScreenMessage>
  if (me.data) return <Navigate to={target} replace />

  const restart = () => {
    totpLogin.reset()
    login.reset()
    setCode('')
    setStep('password')
  }

  const submit = () => {
    if (!username.trim() || !password) return
    passkey.reset()
    login.mutate(
      { username: username.trim(), password },
      {
        onSuccess: (res) => {
          setPassword('')
          if (res.status === 'ok') void navigate(target, { replace: true })
          else setStep('totp')
        },
        onError: () => setPassword(''),
      },
    )
  }

  const submitCode = () => {
    if (!code.trim()) return
    totpLogin.mutate(
      { code: code.trim() },
      {
        onSuccess: () => void navigate(target, { replace: true }),
        onError: (error) => {
          setCode('')
          // The pending sign-in timed out: start over with the password.
          if (error instanceof ApiError && error.code === 'login_expired') {
            setStep('password')
          }
        },
      },
    )
  }

  if (step === 'totp') {
    return (
      <AuthCard
        title={t('auth.totp.title')}
        submitLabel={t('auth.totp.submit')}
        pending={totpLogin.isPending}
        error={totpLogin.isError ? errorMessage(t, totpLogin.error) : undefined}
        onSubmit={submitCode}
      >
        <Field
          id="totp-code"
          label={t('auth.totp.code')}
          value={code}
          onChange={setCode}
          autoComplete="one-time-code"
          autoFocus
        />
        <Button type="button" variant="link" className="self-start px-0" onClick={restart}>
          {t('auth.totp.back')}
        </Button>
      </AuthCard>
    )
  }

  return (
    <AuthCard
      title={t('auth.login.title')}
      submitLabel={t('auth.login.submit')}
      pending={login.isPending || passkey.isPending}
      error={
        passkey.isError ? t('access.failed') : login.isError
          ? errorMessage(t, login.error)
          : totpLogin.isError
            ? errorMessage(t, totpLogin.error)
            : undefined
      }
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
      {typeof PublicKeyCredential !== 'undefined' && typeof PublicKeyCredential.parseRequestOptionsFromJSON === 'function' && (
        <Button type="button" variant="outline" disabled={!username.trim() || passkey.isPending || login.isPending} onClick={()=>passkey.mutate()}>{t('access.login')}</Button>
      )}
    </AuthCard>
  )
}
