import { useState, type FormEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { errorMessage } from '@/features/auth/errors'
import { useBackupSettings, useSaveBackupSettings } from './api'

/** Admins choose where backups are stored. */
export function BackupDirCard() {
  const { t } = useTranslation()
  const settings = useBackupSettings(true)
  const save = useSaveBackupSettings()
  const [value, setValue] = useState<string | null>(null)

  if (!settings.data) {
    return settings.isError ? (
      <Alert variant="destructive" role="alert">
        <AlertDescription>{errorMessage(t, settings.error)}</AlertDescription>
      </Alert>
    ) : null
  }
  const current = settings.data
  const text = value ?? current.dir
  const submit = (e: FormEvent) => {
    e.preventDefault()
    const dir = text.trim()
    if (dir && dir !== current.dir) save.mutate(dir, { onSuccess: () => setValue(null) })
  }
  const reset = () => save.mutate(null, { onSuccess: () => setValue(null) })

  return (
    <Card>
      <form onSubmit={submit} noValidate>
        <CardHeader>
          <CardTitle>{t('backups.dir.title')}</CardTitle>
          <CardDescription>{t('backups.dir.description')}</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3 pt-4">
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="backup-dir">{t('backups.dir.label')}</Label>
            <Input
              id="backup-dir"
              className="font-mono"
              value={text}
              spellCheck={false}
              onChange={(e) => setValue(e.target.value)}
            />
          </div>
          <p className="text-sm text-muted-foreground">
            {t(`backups.dir.source.${current.source}`, { dir: current.fallback_dir })}
          </p>
          <p className="text-sm text-muted-foreground">{t('backups.dir.hint')}</p>
          {save.isError && (
            <Alert variant="destructive" role="alert">
              <AlertDescription>{errorMessage(t, save.error)}</AlertDescription>
            </Alert>
          )}
        </CardContent>
        <CardFooter className="gap-2">
          <Button type="submit" disabled={save.isPending || text.trim() === current.dir}>
            {save.isPending ? t('auth.pending') : t('backups.dir.save')}
          </Button>
          {current.source === 'setting' && (
            <Button type="button" variant="outline" disabled={save.isPending} onClick={reset}>
              {t('backups.dir.reset')}
            </Button>
          )}
        </CardFooter>
      </form>
    </Card>
  )
}
