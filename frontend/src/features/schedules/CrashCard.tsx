import { useState, type FormEvent } from 'react'
import { useTranslation } from 'react-i18next'
import type { CrashSettings } from '@/api/types/CrashSettings'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { errorMessage } from '@/features/auth/errors'
import { useSaveCrashPolicy } from './api'
import { parseCrashPolicy } from './crash'

/** Auto-restart after a crash: on/off and how many attempts within which time. */
export function CrashCard({ serverId, settings }: { serverId: string; settings: CrashSettings }) {
  const { t } = useTranslation()
  const save = useSaveCrashPolicy(serverId)
  const [enabled, setEnabled] = useState(settings.enabled)
  const [attempts, setAttempts] = useState(String(settings.max_attempts))
  const [window, setWindow] = useState(String(settings.window_min))
  const [problem, setProblem] = useState<string | null>(null)
  const [saved, setSaved] = useState(false)
  const dirty = () => {
    setSaved(false)
    setProblem(null)
  }

  const submit = (e: FormEvent) => {
    e.preventDefault()
    const request = parseCrashPolicy(enabled, attempts, window)
    if (!request) {
      setProblem(t('schedules.crash.invalid'))
      return
    }
    save.mutate(request, { onSuccess: () => setSaved(true) })
  }

  return (
    <Card>
      <form onSubmit={submit} noValidate>
        <CardHeader>
          <CardTitle>{t('schedules.crash.title')}</CardTitle>
          <CardDescription>{t('schedules.crash.description')}</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-4 pt-4">
          {settings.crashed && (
            <Alert variant="destructive" role="alert">
              <AlertDescription>{t('schedules.crash.crashed')}</AlertDescription>
            </Alert>
          )}
          <div className="flex items-center gap-2">
            <Checkbox
              id="crash-enabled"
              checked={enabled}
              disabled={!settings.can_edit}
              onCheckedChange={(checked) => {
                setEnabled(checked === true)
                dirty()
              }}
            />
            <Label htmlFor="crash-enabled">{t('schedules.crash.enabled')}</Label>
          </div>
          {enabled && (
            <div className="grid gap-4 sm:grid-cols-2">
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="crash-attempts">{t('schedules.crash.attempts')}</Label>
                <Input
                  id="crash-attempts"
                  inputMode="numeric"
                  value={attempts}
                  disabled={!settings.can_edit}
                  onChange={(e) => {
                    setAttempts(e.target.value)
                    dirty()
                  }}
                />
              </div>
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="crash-window">{t('schedules.crash.window')}</Label>
                <Input
                  id="crash-window"
                  inputMode="numeric"
                  value={window}
                  disabled={!settings.can_edit}
                  onChange={(e) => {
                    setWindow(e.target.value)
                    dirty()
                  }}
                />
              </div>
            </div>
          )}
          <p className="text-sm text-muted-foreground">{t('schedules.crash.hint')}</p>
          {(problem || save.isError) && (
            <Alert variant="destructive" role="alert">
              <AlertDescription>{problem ?? errorMessage(t, save.error)}</AlertDescription>
            </Alert>
          )}
          {saved && (
            <p className="text-sm text-emerald-600 dark:text-emerald-400">{t('schedules.crash.saved')}</p>
          )}
        </CardContent>
        {settings.can_edit && (
          <CardFooter>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending ? t('auth.pending') : t('schedules.crash.save')}
            </Button>
          </CardFooter>
        )}
      </form>
    </Card>
  )
}
