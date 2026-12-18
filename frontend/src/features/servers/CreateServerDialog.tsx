import { ChevronDown, ChevronUp } from 'lucide-react'
import { memoryMb } from './format'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { ServerType } from '@/api/types/ServerType'
import { FormDialog } from '@/components/FormDialog'
import { modpackServerType } from '@/features/mods/format'
import { ModpackPicker, type ModpackChoice } from '@/features/mods/ModpackPicker'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Field } from '@/features/auth/AuthCard'
import { errorMessage } from '@/features/auth/errors'
import { SERVER_TYPES, useCreateServer, useMinecraftVersions } from './api'
import {
  DEFAULT_MEMORY_MB,
  MEMORY_MAX_MB,
  MEMORY_MIN_MB,
  NAME_MAX,
  PORT_MAX,
  PORT_MIN,
  suggestPort,
  validateCreateForm,
} from './validation'

const LATEST = 'LATEST'

export function CreateServerDialog(props: { usedPorts: readonly number[]; onClose: () => void }) {
  const { t } = useTranslation()
  const create = useCreateServer()
  const [snapshots, setSnapshots] = useState(false)
  const versions = useMinecraftVersions(snapshots)
  const [name, setName] = useState('')
  const [type, setType] = useState<ServerType>('PAPER')
  const [version, setVersion] = useState(LATEST)
  const [memory, setMemory] = useState(String(DEFAULT_MEMORY_MB / 1024))
  const [port, setPort] = useState(String(suggestPort(props.usedPorts)))
  const [autopause, setAutopause] = useState(true)
  const [eula, setEula] = useState(false)
  const [useModpack, setUseModpack] = useState(false)
  const [modpack, setModpack] = useState<ModpackChoice>()
  const [invalid, setInvalid] = useState<string>()

  const typeItems = Object.fromEntries(SERVER_TYPES.map((s) => [s, t(`servers.types.${s}`)]))
  const versionItems: Record<string, string> = {
    [LATEST]: t('servers.create.latest', { version: versions.data?.latest_release ?? '' }).trim(),
    ...Object.fromEntries((versions.data?.versions ?? []).map((v) => [v.id, v.id])),
  }
  // A selected snapshot disappears from the list when snapshots are hidden.
  const versionValue = version in versionItems ? version : LATEST

  const submit = () => {
    const packType = modpack && modpackServerType(modpack.version.loaders)
    const packVersion = modpack?.version.game_versions[0]
    const form = {
      name,
      version: useModpack ? (packVersion ?? versionValue) : versionValue,
      port: /^\d+$/.test(port) ? Number(port) : NaN,
      memoryMb: memoryMb(memory),
    }
    const field = validateCreateForm(form)
    const problem = field
      ? t(`servers.validation.${field}`, {
          max: NAME_MAX,
          portMin: PORT_MIN,
          portMax: PORT_MAX,
          memoryMin: MEMORY_MIN_MB / 1024,
          memoryMax: MEMORY_MAX_MB / 1024,
        })
      : !eula
        ? t('servers.validation.eula')
        : undefined
    setInvalid(problem)
    if (problem) return
    create.mutate(
      {
        name: name.trim(),
        // With a modpack the backend takes type and version from the pack.
        type: useModpack ? (packType ?? type) : type,
        version: form.version,
        modpack:
          useModpack && modpack
            ? { project_id: modpack.project.project_id, version_id: modpack.version.id }
            : undefined,
        port: form.port,
        memory_mb: form.memoryMb,
        autopause,
        accept_eula: eula,
      },
      { onSuccess: props.onClose },
    )
  }

  const error =
    invalid ??
    (create.isError ? errorMessage(t, create.error) : undefined) ??
    (versions.isError ? errorMessage(t, versions.error) : undefined)

  return (
    <FormDialog
      title={t('servers.create.title')}
      submitLabel={t('servers.create.submit')}
      pending={create.isPending}
      error={error}
      onSubmit={submit}
      onClose={props.onClose}
    >
      <Field
        id="server-name"
        label={t('servers.create.name')}
        value={name}
        onChange={setName}
        autoComplete="off"
        autoFocus
      />
      <label className="flex items-center gap-2 text-sm">
        <Checkbox checked={useModpack} onCheckedChange={setUseModpack} />
        <span>
          {t('servers.create.modpack')}
        </span>
      </label>
      {useModpack ? (
        <ModpackPicker onChange={setModpack} />
      ) : (
        <>
      <div className="grid grid-cols-2 gap-4">
        <div className="flex flex-col gap-2">
          <Label htmlFor="server-type">{t('servers.create.type')}</Label>
          <Select items={typeItems} value={type} onValueChange={(v) => v && setType(v as ServerType)}>
            <SelectTrigger id="server-type" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {SERVER_TYPES.map((s) => (
                <SelectItem key={s} value={s}>
                  {typeItems[s]}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <div className="flex flex-col gap-2">
          <Label htmlFor="server-version">{t('servers.create.version')}</Label>
          <Select
            items={versionItems}
            value={versionValue}
            onValueChange={(v) => v && setVersion(v)}
          >
            <SelectTrigger id="server-version" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {Object.entries(versionItems).map(([id, label]) => (
                <SelectItem key={id} value={id}>
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      </div>
      <label className="flex items-center gap-2 text-sm">
        <Checkbox checked={snapshots} onCheckedChange={setSnapshots} />
        {t('servers.create.snapshots')}
      </label>
        </>
      )}
      <div className="grid grid-cols-2 gap-4">
        <NumberField
          id="server-memory"
          label={t('servers.create.memory')}
          value={memory}
          onChange={setMemory}
          min={MEMORY_MIN_MB / 1024}
          max={MEMORY_MAX_MB / 1024}
          step={0.25}
        />
        <NumberField
          id="server-port"
          label={t('servers.create.port')}
          value={port}
          onChange={setPort}
          min={PORT_MIN}
          max={PORT_MAX}
          step={1}
        />
      </div>
      <label className="flex items-center gap-2 text-sm">
        <Checkbox checked={autopause} onCheckedChange={setAutopause} />
        <span>
          {t('servers.create.autopause')}
        </span>
      </label>
      <label className="flex items-center gap-2 text-sm">
        <Checkbox checked={eula} onCheckedChange={setEula} />
        <span>
          {t('servers.create.eula')}{' '}
          <a
            href="https://aka.ms/MinecraftEULA"
            target="_blank"
            rel="noreferrer noopener"
            className="underline underline-offset-4"
          >
            {t('servers.create.eulaLink')}
          </a>
        </span>
      </label>
    </FormDialog>
  )
}

function NumberField(props: {
  id: string
  label: string
  value: string
  onChange: (value: string) => void
  min: number
  max: number
  step: number
}) {
  const { t } = useTranslation()
  const decimal = props.step < 1
  const number = Number(props.value.replace(',', '.'))
  const adjust = (direction: number) => {
    const next = props.value && Number.isFinite(number) ? number + direction * props.step : props.min
    props.onChange(String(Number(Math.min(props.max, Math.max(props.min, next)).toFixed(4))))
  }
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <Label htmlFor={props.id}>{props.label}</Label>
      <div className="relative">
        <Input
          id={props.id}
          className="h-10 pr-10 tabular-nums"
          type="text"
          inputMode={decimal ? 'decimal' : 'numeric'}
          role="spinbutton"
          aria-valuemin={props.min}
          aria-valuemax={props.max}
          aria-valuenow={props.value && Number.isFinite(number) ? number : undefined}
          value={props.value}
          onChange={(e) => props.onChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
              e.preventDefault()
              adjust(e.key === 'ArrowUp' ? 1 : -1)
            }
          }}
        />
        <div className="absolute inset-y-px right-px grid w-8 grid-rows-2 overflow-hidden rounded-r-lg border-l border-input">
          {[ChevronUp, ChevronDown].map((Icon, index) => (
            <button
              key={index}
              type="button"
              className="grid place-items-center text-muted-foreground transition-colors first:border-b first:border-input hover:bg-muted hover:text-foreground focus-visible:bg-muted focus-visible:text-foreground disabled:opacity-30"
              aria-label={t(index ? 'serverUi.down' : 'serverUi.up', { field: props.label })}
              disabled={!!props.value && (index ? number <= props.min : number >= props.max)}
              onClick={() => adjust(index ? -1 : 1)}
            >
              <Icon className="size-3.5" aria-hidden />
            </button>
          ))}
        </div>
      </div>
    </div>
  )
}
