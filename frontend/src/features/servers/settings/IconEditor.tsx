import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { Server } from '@/api/types/Server'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { errorMessage } from '@/features/auth/errors'
import { useRemoveIcon, useSetIcon } from '../api'
import { iconBlob, iconProblem } from '../create/icons'
import { IconPicker } from '../create/IconPicker'

/** Change or remove the icon of an existing server; applied immediately. */
export function IconEditor({ server }: { server: Server }) {
  const { t } = useTranslation()
  const set = useSetIcon(server.id)
  const remove = useRemoveIcon(server.id)
  const [local, setLocal] = useState<string>()
  const pending = set.isPending || remove.isPending
  const error = set.error ?? remove.error
  return (
    <div className="flex flex-col gap-2">
      <Label>{t('serverSettings.icon.title')}</Label>
      <IconPicker
        disabled={pending}
        onChange={(choice) => {
          remove.reset()
          set.reset()
          setLocal(undefined)
          if (choice.kind === 'upload' && iconProblem(choice.file)) {
            setLocal(t('wizard.problems.icon'))
            return
          }
          iconBlob(choice).then(
            (blob) => blob && set.mutate(blob),
            () => setLocal(t('errors.network')),
          )
        }}
      />
      {server.icon != null && (
        <div>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={pending}
            onClick={() => {
              set.reset()
              setLocal(undefined)
              remove.mutate()
            }}
          >
            {t('serverSettings.icon.remove')}
          </Button>
        </div>
      )}
      {(local || error) && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{local ?? errorMessage(t, error)}</AlertDescription>
        </Alert>
      )}
    </div>
  )
}
