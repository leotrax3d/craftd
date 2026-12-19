import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import type { ChunkyRequest } from '@/api/types/ChunkyRequest'
import { apiFetch } from '@/api/client'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { FormDialog } from '@/components/FormDialog'
import { errorMessage } from '../auth/errors'
import { NumberField } from './NumberField'

export function ChunkyPanel({ id, running, admin }: { id: string; running: boolean; admin: boolean }) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const path = `/api/v1/servers/${id}/chunky`
  const key = ['chunky', id]
  const [world, setWorld] = useState('world')
  const [x, setX] = useState('0')
  const [z, setZ] = useState('0')
  const [radius, setRadius] = useState('1000')
  const [confirm, setConfirm] = useState<'cancel' | 'trim'>()
  const progress = useQuery({
    queryKey: key,
    queryFn: () => apiFetch<string>(path),
    enabled: running,
    refetchInterval: 5000,
    retry: false,
  })
  const bounds = { world: world.trim(), x: Number(x), z: Number(z), radius: Number(radius) }
  const action = useMutation({
    mutationFn: (command: ChunkyRequest['action'] | 'trim') =>
      apiFetch<string>(path + (command === 'trim' ? '/trim' : ''), {
        method: 'POST',
        body: command === 'trim' ? { ...bounds, confirmed: true } :
          command === 'start' ? { action: command, ...bounds } : { action: command, world: bounds.world },
      }),
    onSuccess: () => {
      setConfirm(undefined)
      void client.invalidateQueries({ queryKey: key })
    },
  })
  const validWorld = /^[a-zA-Z0-9_.:/-]{1,80}$/.test(world.trim())
  const validArea = [x, z, radius].every(value => /^-?\d+$/.test(value))
    && bounds.radius >= 16
    && [bounds.x, bounds.z].every(value => Math.abs(value) + bounds.radius <= 30_000_000)
  const disabled = action.isPending || !running || !validWorld || !progress.data || progress.isError

  return (
    <div className="space-y-3 text-sm">
      <p className="text-muted-foreground">{t('chunky.requirement')}</p>
      {!running && <p>{t('chunky.runServer')}</p>}
      <fieldset disabled={!running || action.isPending} className="grid gap-3 sm:grid-cols-4">
        <label className="grid gap-2">
          {t('chunky.world')}
          <Input value={world} onChange={(e) => setWorld(e.target.value)} />
        </label>
        <NumberField id="chunky-x" label="X" min={-30_000_000} max={30_000_000} value={x} step={1} onChange={setX} />
        <NumberField id="chunky-z" label="Z" min={-30_000_000} max={30_000_000} value={z} step={1} onChange={setZ} />
        <NumberField id="chunky-radius" label={t('chunky.radius')} min={16} max={30_000_000} value={radius} step={16} onChange={setRadius} />
      </fieldset>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" disabled={disabled || !validArea} onClick={() => action.mutate('start')}>{t('chunky.start')}</Button>
        {(['pause', 'resume', 'cancel'] as const).map((cmd) => (
          <Button key={cmd} size="sm" variant="outline" disabled={disabled}
            onClick={() => cmd === 'cancel' ? setConfirm(cmd) : action.mutate(cmd)}>{t('chunky.' + cmd)}</Button>
        ))}
        {admin && (
          <Button size="sm" variant="outline" disabled={disabled || !validArea} onClick={() => setConfirm('trim')}>
            {t('chunky.trim')}
          </Button>
        )}
      </div>
      {running && progress.data && (
        <div className="space-y-2 rounded-md bg-muted p-3">
          {progress.data.split('[Chunky]').filter(line => line.trim()).map((line, index) => {
            const match = /\((\d+(?:[.,]\d+)?)\s*%\)/.exec(line)
            const value = match ? Math.min(100, Number(match[1].replace(',', '.'))) : null
            return (
              <div key={index} className="space-y-1">
                <p className="break-words">{line.trim()}</p>
                {value !== null && <progress className="block h-2 w-full" max={100} value={value}
                  aria-label={t('chunky.progress')} />}
              </div>
            )
          })}
        </div>
      )}
      {action.data && <p role="status">{action.data || t('chunky.submitted')}</p>}
      {(progress.error || (!confirm && action.error)) && (
        <p role="alert" className="text-destructive">{errorMessage(t, progress.error ?? action.error)}</p>
      )}
      {confirm && <FormDialog
        title={t('chunky.' + confirm)}
        description={t('chunky.' + confirm + 'Confirm', bounds)}
        submitLabel={t('chunky.' + confirm)}
        pending={action.isPending}
        destructive
        error={action.error ? errorMessage(t, action.error) : undefined}
        onSubmit={() => action.mutate(confirm)}
        onClose={() => { setConfirm(undefined); action.reset() }}
      />}
    </div>
  )
}
