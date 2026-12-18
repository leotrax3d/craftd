import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import type { Server } from '@/api/types/Server'
import { apiFetch } from '@/api/client'
import { Button } from '@/components/ui/button'
import { errorMessage } from '@/features/auth/errors'
import { NumberField } from '../NumberField'
import { CheckField } from '../create/fields'
import { memoryMb } from '../format'
import { isValidPort, PORT_MIN, PORT_MAX, MEMORY_MIN_MB, MEMORY_MAX_MB } from '../validation'

export function Resources({ server }: { server: Server }) {
  const { t } = useTranslation()
  const cache = useQueryClient()
  const [memory, setMemory] = useState(String(server.memory_mb / 1024))
  const [port, setPort] = useState(String(server.port))
  const [autopause, setAutopause] = useState(server.autopause)
  const memory_mb = memoryMb(memory)
  const validPort = /^\d+$/.test(port) && isValidPort(Number(port))
  const dirty = memory_mb !== server.memory_mb || Number(port) !== server.port || autopause !== server.autopause
  const allowed = server.permissions.includes('control')
  const stopped = server.status === 'stopped'
  const save = useMutation({
    mutationFn: () => apiFetch<boolean>(`/api/v1/servers/${server.id}/resources`, {
      method: 'POST', body: { memory_mb, port: Number(port), autopause },
    }),
    onSuccess: () => cache.invalidateQueries({ queryKey: ['servers'] }),
  })
  const disabled = !allowed || !stopped || save.isPending
  return (
    <div className="space-y-4">
      {!allowed ? <p>{t('resourceSettings.control')}</p> : !stopped && <p>{t('errors.stop_for_resources')}</p>}
      <fieldset disabled={disabled} className="space-y-4 disabled:opacity-70">
        <div className="grid gap-4 sm:grid-cols-2">
          <NumberField id="ram" label={t('servers.create.memory')} min={MEMORY_MIN_MB / 1024}
            max={MEMORY_MAX_MB / 1024} step={0.25} value={memory} onChange={setMemory} invalid={Number.isNaN(memory_mb)} />
          <NumberField id="port" label={t('servers.create.port')} min={PORT_MIN}
            max={PORT_MAX} step={1} value={port} onChange={setPort} invalid={!validPort} />
        </div>
        <CheckField disabled={disabled} label={t('servers.create.autopause')} checked={autopause} onChange={setAutopause} />
      </fieldset>
      <p className="text-sm text-muted-foreground">{t('resourceSettings.hint')}</p>
      {save.error && <p role="alert" className="text-destructive">{errorMessage(t, save.error)}</p>}
      <Button disabled={disabled || !dirty || !validPort || Number.isNaN(memory_mb)} onClick={() => save.mutate()}>
        {t(save.isPending ? 'serverSettings.saving' : 'serverSettings.save')}
      </Button>
      {save.isSuccess && !dirty && <p role="status">{t('resourceSettings.saved')}</p>}
    </div>
  )
}
