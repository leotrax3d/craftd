import { useTranslation } from 'react-i18next'
import { Card, CardContent } from '@/components/ui/card'
import { Checkbox } from '@/components/ui/checkbox'
import { Label } from '@/components/ui/label'
import { errorMessage } from '@/features/auth/errors'
import { useSaveAutostart } from './api'

/** "Start automatically" after craftd or the host restarted; saves on change. */
export function AutostartToggle({
  serverId,
  enabled,
  canEdit,
}: {
  serverId: string
  enabled: boolean
  canEdit: boolean
}) {
  const { t } = useTranslation()
  const save = useSaveAutostart(serverId)
  return (
    <Card>
      <CardContent className="flex flex-col gap-2">
        <div className="flex items-center gap-2">
          <Checkbox
            id="autostart"
            checked={enabled}
            disabled={!canEdit || save.isPending}
            onCheckedChange={(checked) => save.mutate({ enabled: checked === true })}
          />
          <Label htmlFor="autostart">{t('schedules.autostart')}</Label>
        </div>
        {save.isError && (
          <p role="alert" className="text-sm text-destructive">
            {errorMessage(t, save.error)}
          </p>
        )}
      </CardContent>
    </Card>
  )
}
