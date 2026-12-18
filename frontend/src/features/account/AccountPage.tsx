import { useState, type FormEvent } from 'react'
import { Copy, Download, KeyRound, ShieldCheck, ShieldOff } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { TotpSetup } from '@/api/types/TotpSetup'
import { FormDialog } from '@/components/FormDialog'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { useMe } from '@/features/auth/api'
import { Field } from '@/features/auth/AuthCard'
import { errorMessage } from '@/features/auth/errors'
import {
  useDisableTotp,
  useEnableTotp,
  useRegenerateBackupCodes,
  useStartTotpSetup,
  useTotpStatus,
} from './api'

type DialogState =
  | { kind: 'start' }
  | { kind: 'disable' }
  | { kind: 'regenerate' }
  | { kind: 'codes'; codes: string[] }
  | null

/** Security settings of the logged-in user. */
export default function AccountPage() {
  const { t } = useTranslation()
  const { data: me } = useMe()
  const status = useTotpStatus()
  const [setup, setSetup] = useState<TotpSetup>()
  const [dialog, setDialog] = useState<DialogState>(null)
  const close = () => setDialog(null)
  const showCodes = (codes: string[]) => setDialog({ kind: 'codes', codes })

  return (
    <div className="flex max-w-2xl flex-col gap-4">
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">{t('pages.account.title')}</h1>
        <p className="text-muted-foreground">
          {t('pages.account.description', { username: me?.username ?? '' })}
        </p>
      </div>

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            {t('account.totp.title')}
            {status.data && (
              <Badge variant={status.data.enabled ? 'default' : 'outline'}>
                {status.data.enabled ? t('users.totpOn') : t('users.totpOff')}
              </Badge>
            )}
          </CardTitle>
          <CardDescription>{t('account.totp.description')}</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-4">
          {status.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}
          {status.isError && (
            <Alert variant="destructive" role="alert">
              <AlertDescription>{errorMessage(t, status.error)}</AlertDescription>
            </Alert>
          )}
          {status.data?.enabled && (
            <p className="text-sm">
              {t('account.totp.backupLeft', { count: status.data.backup_codes_left })}
            </p>
          )}
          {status.data && !status.data.enabled && setup && (
            <EnrollPanel
              setup={setup}
              onCancel={() => setSetup(undefined)}
              onEnabled={(codes) => {
                setSetup(undefined)
                showCodes(codes)
              }}
            />
          )}
        </CardContent>
        {status.data && !(setup && !status.data.enabled) && (
          <CardFooter className="flex flex-wrap gap-2">
            {status.data.enabled ? (
              <>
                <Button variant="outline" onClick={() => setDialog({ kind: 'regenerate' })}>
                  <KeyRound />
                  {t('account.totp.regenerate')}
                </Button>
                <Button variant="destructive" onClick={() => setDialog({ kind: 'disable' })}>
                  <ShieldOff />
                  {t('account.totp.disable')}
                </Button>
              </>
            ) : (
              <Button onClick={() => setDialog({ kind: 'start' })}>
                <ShieldCheck />
                {t('account.totp.enable')}
              </Button>
            )}
          </CardFooter>
        )}
      </Card>

      {dialog?.kind === 'start' && (
        <StartDialog
          onClose={close}
          onStarted={(s) => {
            setSetup(s)
            close()
          }}
        />
      )}
      {dialog?.kind === 'disable' && <DisableDialog onClose={close} />}
      {dialog?.kind === 'regenerate' && <RegenerateDialog onClose={close} onDone={showCodes} />}
      {dialog?.kind === 'codes' && <BackupCodesDialog codes={dialog.codes} onClose={close} />}
    </div>
  )
}

function StartDialog(props: { onClose: () => void; onStarted: (setup: TotpSetup) => void }) {
  const { t } = useTranslation()
  const start = useStartTotpSetup()
  const [password, setPassword] = useState('')
  return (
    <FormDialog
      title={t('account.totp.enableTitle')}
      description={t('account.totp.passwordPrompt')}
      submitLabel={t('account.totp.continue')}
      pending={start.isPending}
      error={start.isError ? errorMessage(t, start.error) : undefined}
      onSubmit={() => {
        if (password) start.mutate({ password }, { onSuccess: props.onStarted })
      }}
      onClose={props.onClose}
    >
      <Field
        id="totp-start-password"
        type="password"
        label={t('account.currentPassword')}
        value={password}
        onChange={setPassword}
        autoComplete="current-password"
        autoFocus
      />
    </FormDialog>
  )
}

/** QR code, manual key and confirmation of the first code. */
function EnrollPanel(props: {
  setup: TotpSetup
  onCancel: () => void
  onEnabled: (codes: string[]) => void
}) {
  const { t } = useTranslation()
  const enable = useEnableTotp()
  const [code, setCode] = useState('')
  const qr = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(props.setup.qr_svg)}`
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!code.trim()) return
    enable.mutate(
      { code: code.trim() },
      { onSuccess: (res) => props.onEnabled(res.codes), onError: () => setCode('') },
    )
  }
  return (
    <form onSubmit={submit} noValidate className="flex flex-col gap-4">
      <ol className="list-decimal space-y-1 pl-5 text-sm">
        <li>{t('account.totp.step1')}</li>
        <li>{t('account.totp.step2')}</li>
      </ol>
      <div className="flex flex-col items-start gap-4 sm:flex-row">
        <img
          src={qr}
          alt={t('account.totp.qrAlt')}
          width={200}
          height={200}
          className="rounded-md bg-white p-2"
        />
        <div className="flex min-w-0 flex-col gap-1 text-sm">
          <span className="text-muted-foreground">{t('account.totp.manualKey')}</span>
          <code className="rounded bg-muted px-2 py-1 font-mono break-all select-all">
            {props.setup.secret.replace(/(.{4})/g, '$1 ').trim()}
          </code>
        </div>
      </div>
      {enable.isError && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, enable.error)}</AlertDescription>
        </Alert>
      )}
      <Field
        id="totp-enable-code"
        label={t('auth.totp.code')}
        value={code}
        onChange={setCode}
        autoComplete="one-time-code"
        hint={t('account.totp.confirmHint')}
      />
      <div className="flex flex-wrap gap-2">
        <Button type="submit" disabled={enable.isPending}>
          {enable.isPending ? t('auth.pending') : t('account.totp.confirm')}
        </Button>
        <Button type="button" variant="outline" onClick={props.onCancel}>
          {t('common.cancel')}
        </Button>
      </div>
    </form>
  )
}

/** Password plus a current code (or backup code). */
function ConfirmFields(props: {
  password: string
  setPassword: (v: string) => void
  code: string
  setCode: (v: string) => void
}) {
  const { t } = useTranslation()
  return (
    <>
      <Field
        id="totp-confirm-password"
        type="password"
        label={t('account.currentPassword')}
        value={props.password}
        onChange={props.setPassword}
        autoComplete="current-password"
        autoFocus
      />
      <Field
        id="totp-confirm-code"
        label={t('auth.totp.code')}
        value={props.code}
        onChange={props.setCode}
        autoComplete="one-time-code"
        hint={t('auth.totp.hint')}
      />
    </>
  )
}

function DisableDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation()
  const disable = useDisableTotp()
  const [password, setPassword] = useState('')
  const [code, setCode] = useState('')
  return (
    <FormDialog
      title={t('account.totp.disableTitle')}
      description={t('account.totp.disableDescription')}
      submitLabel={t('account.totp.disable')}
      destructive
      pending={disable.isPending}
      error={disable.isError ? errorMessage(t, disable.error) : undefined}
      onSubmit={() => {
        if (password && code.trim()) {
          disable.mutate(
            { password, code: code.trim() },
            { onSuccess: onClose, onError: () => setCode('') },
          )
        }
      }}
      onClose={onClose}
    >
      <ConfirmFields password={password} setPassword={setPassword} code={code} setCode={setCode} />
    </FormDialog>
  )
}

function RegenerateDialog(props: { onClose: () => void; onDone: (codes: string[]) => void }) {
  const { t } = useTranslation()
  const regenerate = useRegenerateBackupCodes()
  const [password, setPassword] = useState('')
  const [code, setCode] = useState('')
  return (
    <FormDialog
      title={t('account.totp.regenerateTitle')}
      description={t('account.totp.regenerateDescription')}
      submitLabel={t('account.totp.regenerate')}
      pending={regenerate.isPending}
      error={regenerate.isError ? errorMessage(t, regenerate.error) : undefined}
      onSubmit={() => {
        if (password && code.trim()) {
          regenerate.mutate(
            { password, code: code.trim() },
            { onSuccess: (res) => props.onDone(res.codes), onError: () => setCode('') },
          )
        }
      }}
      onClose={props.onClose}
    >
      <ConfirmFields password={password} setPassword={setPassword} code={code} setCode={setCode} />
    </FormDialog>
  )
}

/** Shows new backup codes once, with copy and download. */
function BackupCodesDialog({ codes, onClose }: { codes: string[]; onClose: () => void }) {
  const { t } = useTranslation()
  const [copied, setCopied] = useState(false)
  const text = codes.join('\n') + '\n'
  const copy = () =>
    void navigator.clipboard.writeText(text).then(
      () => setCopied(true),
      () => setCopied(false),
    )
  const download = () => {
    const url = URL.createObjectURL(new Blob([text], { type: 'text/plain' }))
    const a = document.createElement('a')
    a.href = url
    a.download = 'craftd-backup-codes.txt'
    a.click()
    URL.revokeObjectURL(url)
  }
  return (
    <FormDialog
      title={t('account.totp.codesTitle')}
      description={t('account.totp.codesDescription')}
      onSubmit={onClose}
      onClose={onClose}
    >
      <ul className="grid grid-cols-2 gap-2 rounded-md bg-muted p-3 font-mono text-sm">
        {codes.map((c) => (
          <li key={c}>{c}</li>
        ))}
      </ul>
      <div className="flex flex-wrap gap-2">
        <Button type="button" variant="outline" onClick={copy}>
          <Copy />
          {copied ? t('account.totp.copied') : t('account.totp.copy')}
        </Button>
        <Button type="button" variant="outline" onClick={download}>
          <Download />
          {t('account.totp.download')}
        </Button>
      </div>
    </FormDialog>
  )
}
