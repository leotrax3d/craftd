import { useMe } from '@/features/auth/api'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { Map, Globe, Copy, Grid2X2 } from 'lucide-react'
import type { Server } from '@/api/types/Server'
import { apiFetch } from '@/api/client'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { errorMessage } from '../auth/errors'
import { uploadFile } from '../files/api'
import { filesUrl } from '../files/paths'
import { useCreateServer, useServers } from './api'
import { isValidName, isValidPort, suggestPort, PORT_MIN, PORT_MAX } from './validation'
import { useProperties } from './properties'
import { NumberField } from './NumberField'
import { CheckField } from './create/fields'
import { waitForContainer } from './create/submit'
import { ChunkyPanel } from './ChunkyPanel'
import { ChunkMap } from './ChunkMap'

export function WorldTools({ server, admin }: { server: Server; admin: boolean }) {
  const { t } = useTranslation()
  const [tab, select] = useState('')
  const canMap = server.permissions.includes('players')
  const canChunky = server.permissions.includes('console')
  if (!admin && !canMap && !canChunky) return null
  return (
    <section className="space-y-3 rounded-xl border bg-card p-4 text-card-foreground">
      <div className="flex flex-wrap gap-2">
        {(['map', 'world', 'copy', 'chunky'] as const).map((key) => {
          if (!(key === 'map' ? canMap : key === 'chunky' ? canChunky : admin)) return null
          const Icon = { map: Map, world: Globe, copy: Copy, chunky: Grid2X2 }[key]
          return (
            <Button
              key={key}
              variant={tab === key ? 'secondary' : 'outline'}
              size="sm"
              aria-expanded={tab === key}
              onClick={() => select(tab === key ? '' : key)}
            >
              <Icon />
              {t('tools.' + key)}
            </Button>
          )
        })}
      </div>
      {tab === 'chunky' && canChunky && <ChunkyPanel id={server.id} running={server.status === 'running'} admin={admin} />}
      {tab === 'map' && <ChunkMap id={server.id} />}
      {tab === 'world' && admin && <World server={server} />}
      {tab === 'copy' && admin && <Clone server={server} />}
    </section>
  )
}

function World({ server }: { server: Server }) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const url = `/api/v1/servers/${server.id}/world`
  const info = useQuery({
    queryKey: ['servers', 'world', server.id, server.status],
    queryFn: () => apiFetch<{ seed: string; name: string; live: boolean }>(url),
  })
  const [file, setFile] = useState<File>()
  const [progress, setProgress] = useState(0)
  const load = useMutation({
    mutationFn: async (zip: File) => {
      const archive = 'import-' + crypto.getRandomValues(new Uint32Array(3)).join('-') + '.zip'
      await uploadFile(server.id, '', new File([zip], archive, { type: 'application/zip' }), false, setProgress)
      try {
        return await apiFetch<string>(url, { method: 'POST', body: { archive } })
      } finally {
        await apiFetch(filesUrl(server.id, '', archive), { method: 'DELETE' }).catch(() => undefined)
      }
    },
    onSuccess: () => client.invalidateQueries({ queryKey: ['servers'] }),
  })
  const error = load.error ?? info.error
  return (
    <div className="space-y-3 text-sm">
      <p>
        {info.data?.name} · {info.data?.live ? 'Seed' : t('tools.seed')} <code>{info.data?.seed || '—'}</code>
      </p>
      {error && <p role="alert">{errorMessage(t, error)}</p>}
      {server.status !== 'stopped' ? (
        <p>{t('tools.stop')}</p>
      ) : (
        <>
          <Button render={<a href={url + '/export'} download />} variant="outline">
            {t('tools.export')}
          </Button>
          <p>{t('tools.zip')}</p>
          <Input
            type="file"
            accept=".zip"
            disabled={load.isPending}
            onChange={(e) => {
              load.reset()
              setFile(e.target.files?.[0])
            }}
          />
          <Button disabled={!file || load.isPending || load.isSuccess} onClick={() => file && load.mutate(file)}>
            {t('tools.import')}
          </Button>
          {load.isPending && <progress value={progress} />}
          {load.data && (
            <p role="status">
              {t('tools.active')} {load.data}
            </p>
          )}
        </>
      )}
    </div>
  )
}

type Template = Pick<Server, 'name' | 'version' | 'memory_mb' | 'type' | 'autopause'> & {
  fields: Record<string, string>
}
function Clone({ server }: { server: Server }) {
  const { t } = useTranslation()
  const servers = useServers()
  const create = useCreateServer()
  const properties = useProperties(server.id)
  const key = 'craftd-templates-' + useMe().data?.id
  const [templates, setTemplates] = useState<Template[]>(() => JSON.parse(localStorage.getItem(key) ?? '[]'))
  const [selection, select] = useState(-1)
  const [name, setName] = useState('')
  const [port, setPort] = useState(String(suggestPort(servers.data?.map((s) => s.port) ?? [])))
  const [accepted, accept] = useState(false)
  const [include, copy] = useState(false)
  const [created, setCreated] = useState('')
  const fields = Object.fromEntries(
    (properties.data?.fields ?? [])
      .filter(
        (f) => f.value != null && !['level-name', 'online-mode', 'white-list', 'enforce-whitelist'].includes(f.key),
      )
      .map((f) => [f.key, f.value!]),
  )
  const current: Template = {
    name: server.name,
    version: server.version,
    type: server.type,
    memory_mb: server.memory_mb,
    autopause: server.autopause,
    fields,
  }
  const picked = templates[selection] ?? current
  const store = (list: Template[]) => {
    localStorage.setItem(key, JSON.stringify(list))
    setTemplates(list)
    select(list.length > templates.length ? 0 : -1)
    copy(false)
  }
  const task = useMutation({
    mutationFn: async () => {
      const { fields, ...settings } = picked
      const newServer = await create.mutateAsync({
        ...settings,
        name,
        port: Number(port),
        accept_eula: accepted,
        start_after_create: false,
        autostart: false,
      })
      setCreated(newServer.id)
      await waitForContainer(newServer.id, new AbortController().signal)
      const base = '/api/v1/servers/' + newServer.id
      if (Object.keys(fields).length)
        await apiFetch(base + '/properties', { method: 'PUT', body: { fields, extra: [] } })
      if (include) await apiFetch(base + '/world', { method: 'POST', body: { source: server.id } })
    },
  })
  return (
    <fieldset disabled={task.isPending} className="grid gap-3 text-sm">
      <p>{t('tools.templateHint')}</p>
      <div className="flex flex-wrap items-center gap-2">
        <select
          aria-label={t('tools.copy')}
          className="h-9 max-w-full rounded-lg border bg-background px-2"
          value={selection}
          onChange={(e) => {
            select(Number(e.target.value))
            copy(false)
          }}
        >
          <option value={-1}>{server.name}</option>
          {templates.map((v, i) => (
            <option key={i} value={i}>
              {v.name} · {v.type} {v.version} · {v.memory_mb / 1024} GB
            </option>
          ))}
        </select>
        {selection < 0 ? (
          <Button
            variant="outline"
            disabled={!properties.data}
            onClick={() => store([current, ...templates.filter((v) => v.name !== server.name)].slice(0, 30))}
          >
            {t('tools.saveTemplate')}
          </Button>
        ) : (
          <Button variant="outline" onClick={() => store(templates.filter((_, i) => i !== selection))}>
            {t('tools.deleteTemplate')}
          </Button>
        )}
      </div>
      <div className="grid items-end gap-3 sm:grid-cols-2">
        <label className="grid gap-2">
          {t('servers.create.name')}
          <Input className="h-10" value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        <NumberField
          id="copy-port"
          label={t('servers.create.port')}
          min={PORT_MIN}
          max={PORT_MAX}
          step={1}
          value={port}
          onChange={setPort}
        />
      </div>
      {selection < 0 && (
        <CheckField
          checked={include}
          onChange={copy}
          disabled={server.status !== 'stopped'}
          label={t('tools.withWorld')}
        />
      )}
      <div className="flex flex-wrap items-center gap-2">
        <CheckField checked={accepted} onChange={accept} label={t('tools.eula')} />
        <a className="underline" href="https://aka.ms/MinecraftEULA" target="_blank" rel="noreferrer">
          {t('servers.create.eulaLink')}
        </a>
      </div>
      <Button
        className="w-fit"
        disabled={
          !accepted ||
          !isValidName(name) ||
          !isValidPort(Number(port)) ||
          !!created ||
          (selection < 0 && !properties.data) ||
          (include && server.status !== 'stopped')
        }
        onClick={() => task.mutate()}
      >
        {t(task.isPending ? 'auth.loading' : 'tools.create')}
      </Button>
      {task.error && <p role="alert">{errorMessage(t, task.error)}</p>}
      {created && (
        <Link className="underline" to={'/servers/' + created}>
          {name} · {t(task.error ? 'tools.partial' : 'tools.open')}
        </Link>
      )}
    </fieldset>
  )
}
