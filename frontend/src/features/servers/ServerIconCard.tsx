import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { Server } from '@/api/types/Server'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { errorMessage } from '@/features/auth/errors'
import { useRemoveIcon, useSetIcon } from './api'
import { iconBlob, iconProblem } from './create/icons'
import { IconPicker } from './create/IconPicker'
import { ServerIcon } from './ServerIcon'

/** Change or remove the icon of an existing server. */
export function ServerIconCard({ server }: { server: Server }) {
  const { t } = useTranslation()
  const set = useSetIcon(server.id)
  const remove = useRemoveIcon(server.id)
  const [local, setLocal] = useState<string>()
  const pending = set.isPending || remove.isPending
  const error = set.error ?? remove.error
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-3">
          <ServerIcon server={server} className="size-12" />
          {t('serverSettings.icon.title')}
        </CardTitle>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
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
        <div className="flex flex-wrap items-center gap-3">
          {server.icon != null && (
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
          )}
          <span className="text-xs text-muted-foreground">{t('serverSettings.icon.restart')}</span>
        </div>
        {(local || error) && (
          <Alert variant="destructive" role="alert">
            <AlertDescription>{local ?? errorMessage(t, error)}</AlertDescription>
          </Alert>
        )}
      </CardContent>
    </Card>
  )
}
