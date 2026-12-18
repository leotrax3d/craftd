import { useMe } from '@/features/auth/api'
import { SERVER_TYPES } from '../api'
import { Input } from '@/components/ui/input'
import { Link } from 'react-router-dom'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import type { Server } from '@/api/types/Server'
import { apiFetch } from '@/api/client'
import { Button } from '@/components/ui/button'
import { errorMessage } from '@/features/auth/errors'
import { NumberField } from '../NumberField'
import { CheckField } from '../create/fields'
import { memoryMb } from '../format'
import { isValidPort, PORT_MIN, PORT_MAX, MEMORY_MIN_MB, MEMORY_MAX_MB } from '../validation'

interface Revision {
  key: number
  at: number
  software: Server['type']
  version: string
  port: number
  memory_mb: number
  autopause: boolean
}

export function Resources({ server }: { server: Server }) {
  const { t } = useTranslation()
  const cache = useQueryClient()
  const [memory, setMemory] = useState(String(server.memory_mb / 1024))
  const [port, setPort] = useState(String(server.port))
  const [autopause, setAutopause] = useState(server.autopause)
  const admin = useMe().data?.role === 'admin'
  const [software, setSoftware] = useState(server.type)
  const [version, setVersion] = useState(server.version)
  const changed = software !== server.type || version !== server.version
  const revisions = useQuery({
    queryKey: ['servers', server.id, 'history'],
    queryFn: () => apiFetch<Revision[]>(`/api/v1/servers/${server.id}/history`),
  })
  const memory_mb = memoryMb(memory)
  const validPort = /^\d+$/.test(port) && isValidPort(Number(port))
  const dirty =
    changed || memory_mb !== server.memory_mb || Number(port) !== server.port || autopause !== server.autopause
  const allowed = server.permissions.includes('control')
  const stopped = server.status === 'stopped'
  const save = useMutation({
    mutationFn: () =>
      apiFetch<boolean>(`/api/v1/servers/${server.id}/resources`, {
        method: 'POST',
        body: { software, version, confirmed: changed, memory_mb, port: Number(port), autopause },
      }),
    onSuccess: () => cache.invalidateQueries({ queryKey: ['servers'] }),
  })
  const disabled = !allowed || !stopped || save.isPending
  return (
    <div className="space-y-4">
      {!allowed ? <p>{t('resourceSettings.control')}</p> : !stopped && <p>{t('errors.stop_for_resources')}</p>}
      <fieldset disabled={disabled} className="space-y-4 disabled:opacity-70">
        <div className="grid gap-4 sm:grid-cols-2">
          <NumberField
            id="ram"
            label={t('servers.create.memory')}
            min={MEMORY_MIN_MB / 1024}
            max={MEMORY_MAX_MB / 1024}
            step={0.25}
            value={memory}
            onChange={setMemory}
            invalid={Number.isNaN(memory_mb)}
          />
          <NumberField
            id="port"
            label={t('servers.create.port')}
            min={PORT_MIN}
            max={PORT_MAX}
            step={1}
            value={port}
            onChange={setPort}
            invalid={!validPort}
          />
        </div>
        {admin && (
          <div className="grid gap-3 sm:grid-cols-2">
            <label className="grid gap-2 text-sm">
              {t('tools.software')}
              <select
                className="h-9 rounded-lg border bg-background px-2"
                value={software}
                onChange={(e) => setSoftware(e.target.value as Server['type'])}
              >
                {SERVER_TYPES.map((type) => (
                  <option key={type}>{type}</option>
                ))}
              </select>
            </label>
            <label className="grid gap-2 text-sm">
              Minecraft
              <Input value={version} maxLength={32} onChange={(e) => setVersion(e.target.value)} />
            </label>
          </div>
        )}
        <CheckField
          disabled={disabled}
          label={t('servers.create.autopause')}
          checked={autopause}
          onChange={setAutopause}
        />
      </fieldset>
      <p className="text-sm text-muted-foreground">{t('resourceSettings.hint')}</p>
      {changed && (
        <p className="text-sm text-amber-500">
          {t('tools.warning')}{' '}
          <Link className="underline" to={`/servers/${server.id}/backups`}>
            Backups
          </Link>
        </p>
      )}
      {save.error && (
        <p role="alert" className="text-destructive">
          {errorMessage(t, save.error)}
        </p>
      )}
      <Button
        disabled={disabled || !dirty || !validPort || Number.isNaN(memory_mb)}
        onClick={() => {
          if (!changed || window.confirm(t('tools.warning'))) save.mutate()
        }}
      >
        {t(save.isPending ? 'serverSettings.saving' : 'serverSettings.save')}
      </Button>
      {save.isSuccess && !dirty && <p role="status">{t('resourceSettings.saved')}</p>}
      <details className="border-t pt-3">
        <summary className="cursor-pointer font-medium">{t('tools.history')}</summary>
        <p className="my-2 text-sm text-muted-foreground">{t('tools.restoreHint')}</p>
        {revisions.error && <p role="alert">{errorMessage(t, revisions.error)}</p>}
        {revisions.data?.length === 0 && <p>—</p>}
        {revisions.data?.map((r) => (
          <div key={r.key} className="flex flex-wrap items-center justify-between gap-2 border-b py-2 text-sm">
            <div>
              {new Date(r.at * 1000).toLocaleString()}
              <br />
              {r.software} {r.version} · {r.memory_mb / 1024} GB · {r.port} · {t('servers.create.autopause')}{' '}
              {t(r.autopause ? 'tools.on' : 'tools.off')}
            </div>
            <Button
              size="sm"
              variant="outline"
              disabled={disabled || (!admin && (r.software !== server.type || r.version !== server.version))}
              onClick={() => {
                setMemory(String(r.memory_mb / 1024))
                setPort(String(r.port))
                setAutopause(r.autopause)
                setSoftware(r.software)
                setVersion(r.version)
                document.getElementById('ram')?.focus()
              }}
            >
              {t('tools.undo')}
            </Button>
          </div>
        ))}
      </details>
    </div>
  )
}
