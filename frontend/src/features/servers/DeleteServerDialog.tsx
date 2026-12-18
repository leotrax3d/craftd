import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { Server } from '@/api/types/Server'
import { FormDialog } from '@/components/FormDialog'
import { Checkbox } from '@/components/ui/checkbox'
import { errorMessage } from '@/features/auth/errors'
import { useDeleteServer } from './api'

export function DeleteServerDialog({ server, onClose }: { server: Server; onClose: () => void }) {
  const { t } = useTranslation()
  const remove = useDeleteServer()
  // Keeping the files is the safe default: deleting them cannot be undone.
  const [keepData, setKeepData] = useState(true)
  return (
    <FormDialog
      title={t('servers.delete.title', { name: server.name })}
      description={t('servers.delete.description')}
      submitLabel={t('servers.delete.action')}
      destructive
      pending={remove.isPending}
      error={remove.isError ? errorMessage(t, remove.error) : undefined}
      onSubmit={() => remove.mutate({ id: server.id, keepData }, { onSuccess: onClose })}
      onClose={onClose}
    >
      <label className="flex items-start gap-2 text-sm">
        <Checkbox checked={keepData} onCheckedChange={setKeepData} className="mt-0.5" />
        <span>
          {t('servers.delete.keepData')}
          <span className="block text-muted-foreground">
            {keepData ? t('servers.delete.keepHint') : t('servers.delete.wipeHint')}
          </span>
        </span>
      </label>
    </FormDialog>
  )
}
