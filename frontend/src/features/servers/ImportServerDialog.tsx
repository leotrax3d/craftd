import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { useTranslation } from 'react-i18next'
import { apiFetch } from '@/api/client'
import type { Server } from '@/api/types/Server'
import type { ServerImportSettings } from '@/api/types/ServerImportSettings'
import { FormDialog } from '@/components/FormDialog'
import { Input } from '@/components/ui/input'
import { errorMessage } from '@/features/auth/errors'
import { CheckField } from './create/fields'
import { SERVER_TYPES } from './api'
import { isValidVersion, suggestPort, validateCreateForm } from './validation'
import { memoryMb } from './format'

export function ImportServerDialog({ ports, onClose }: { ports: number[]; onClose: () => void }) {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const client = useQueryClient()
  const [file, setFile] = useState<File>()
  const [name, setName] = useState('')
  const [type, setType] = useState<ServerImportSettings['type']>('PAPER')
  const [version, setVersion] = useState('')
  const [port, setPort] = useState(String(suggestPort(ports)))
  const [memory, setMemory] = useState('2')
  const [accepted, setAccepted] = useState(false)
  const [problem, setProblem] = useState('')
  const upload = useMutation({
    mutationFn: ({ zip, settings }: { zip: File; settings: ServerImportSettings }) =>
      apiFetch<Server>('/api/v1/servers/import?' + new URLSearchParams(
        Object.entries(settings).map(([key, value]) => [key, String(value)]),
      ), { method: 'POST', blob: zip }),
    onSuccess: async (created) => {
      await client.invalidateQueries({ queryKey: ['servers'] })
      navigate('/servers/' + created.id)
    },
  })
  const submit = () => {
    const mb = memoryMb(memory)
    const issue = validateCreateForm({ name, version, port: Number(port), memoryMb: mb })
    if (!file || issue || !accepted || !isValidVersion(version) || /^(latest|snapshot)$/i.test(version.trim())) {
      setProblem(t('serverImport.invalid'))
      return
    }
    setProblem('')
    upload.mutate({ zip: file, settings: {
      name, type, version: version.trim(), port: Number(port), memory_mb: mb, accept_eula: accepted,
    } })
  }
  return (
    <FormDialog title={t('serverImport.title')} description={t('serverImport.hint')}
      submitLabel={t('serverImport.title')} pending={upload.isPending}
      error={problem || (upload.error ? errorMessage(t, upload.error) : undefined)}
      onSubmit={submit} onClose={() => { if (!upload.isPending) onClose() }}>
      <fieldset disabled={upload.isPending} className="grid gap-3 text-sm sm:grid-cols-2">
        <label className="grid gap-1">
          {t('servers.create.name')}
          <Input value={name} onChange={event => setName(event.target.value)} />
        </label>
        <label className="grid gap-1">
          {t('servers.create.type')}
          <select value={type} onChange={event => setType(event.target.value as ServerImportSettings['type'])}
            className="rounded-lg border bg-background px-2">
            {SERVER_TYPES.map(loader => <option key={loader} value={loader}>{t('servers.types.' + loader)}</option>)}
          </select>
        </label>
        <label className="grid gap-1">
          {t('servers.create.version')}
          <Input placeholder="1.21.4" value={version} onChange={event => setVersion(event.target.value)} />
        </label>
        <label className="grid gap-1">
          {t('servers.create.port')}
          <Input value={port} inputMode="numeric" onChange={event => setPort(event.target.value)} />
        </label>
        <label className="grid gap-1">
          {t('serverImport.memory')}
          <Input value={memory} inputMode="decimal" onChange={event => setMemory(event.target.value)} />
        </label>
        <label className="grid gap-1 sm:col-span-2">
          {t('serverImport.archive')}
          <Input type="file" accept=".zip,application/zip" onChange={event => setFile(event.target.files?.[0])} />
        </label>
        <div className="flex flex-wrap gap-2 sm:col-span-2">
          <CheckField checked={accepted} onChange={setAccepted} label={t('tools.eula')} />
          <a className="underline" href="https://aka.ms/MinecraftEULA" target="_blank" rel="noreferrer">
            {t('servers.create.eulaLink')}
          </a>
        </div>
      </fieldset>
    </FormDialog>
  )
}
