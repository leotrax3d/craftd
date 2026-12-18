import { useState, type FormEvent } from 'react'
import { ArrowLeft, Info, Lock, Plus, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link, useParams } from 'react-router-dom'
import { ApiError } from '@/api/client'
import type { ExtraEntry } from '@/api/types/ExtraEntry'
import type { FieldView } from '@/api/types/FieldView'
import type { PropertiesView } from '@/api/types/PropertiesView'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { errorMessage } from '@/features/auth/errors'
import { useServers, useServersLive } from './api'
import { ServerIconCard } from './ServerIconCard'
import { StatusBadge } from './StatusBadge'
import {
  buildUpdate,
  isDirty,
  useProperties,
  useSaveProperties,
  validateExtra,
  validateField,
} from './properties'

export default function ServerSettingsPage() {
  const { id = '' } = useParams()
  return <ServerSettings key={id} id={id} />
}

function ServerSettings({ id }: { id: string }) {
  const { t } = useTranslation()
  const servers = useServers()
  const live = useServersLive()
  const props = useProperties(id)
  const save = useSaveProperties(id)
  const [saved, setSaved] = useState<number | null>(null)

  const server = servers.data?.find((s) => s.id === id)
  const status = live.data?.find((l) => l.id === id)?.status ?? server?.status
  const error = props.error ?? save.error

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="ghost" size="icon" render={<Link to={`/servers/${id}`} />} aria-label={t('serverUi.back')}>
          <ArrowLeft />
        </Button>
        <h1 className="truncate text-2xl font-semibold tracking-tight">
          {t('serverSettings.title', { name: server?.name ?? '' })}
        </h1>
        {status && <StatusBadge status={status} />}
      </div>

      {error && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>
            {errorMessage(t, error)}
            {error instanceof ApiError && ['invalid_property', 'managed_property'].includes(error.code) && (
              <> {error.message}</>
            )}
          </AlertDescription>
        </Alert>
      )}
      {saved !== null && (
        <Alert role="status">
          <AlertDescription>{t('serverSettings.restartRequired', { count: saved })}</AlertDescription>
        </Alert>
      )}
      {server && <ServerIconCard server={server} />}
      {props.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}
      {props.data && (
        <SettingsForm
          // A fresh copy of the file resets the form after saving.
          key={props.dataUpdatedAt}
          view={props.data}
          pending={save.isPending}
          onSave={(update) => {
            setSaved(null)
            save.mutate(update, { onSuccess: (r) => setSaved(r.changed.length) })
          }}
        />
      )}
    </div>
  )
}

function SettingsForm(props: {
  view: PropertiesView
  pending: boolean
  onSave: (update: ReturnType<typeof buildUpdate>) => void
}) {
  const { t } = useTranslation()
  const { view } = props
  const [values, setValues] = useState<Record<string, string>>(() =>
    Object.fromEntries(view.fields.map((f) => [f.key, f.value ?? f.default])),
  )
  const [extra, setExtra] = useState<ExtraEntry[]>(view.extra)

  const fieldProblems = view.fields.filter((f) => validateField(f, values[f.key]) !== null)
  const extraProblems = validateExtra(extra, view)
  const invalid = fieldProblems.length > 0 || extraProblems.some((p) => p !== null)
  const dirty = isDirty(view, values, extra)

  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!invalid && dirty) props.onSave(buildUpdate(view, values, extra))
  }

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      {!view.exists && <p className="text-sm text-muted-foreground">{t('serverSettings.noFile')}</p>}
      <Card>
        <CardHeader>
          <CardTitle>{t('serverSettings.known.title')}</CardTitle>
        </CardHeader>
        <CardContent className="grid gap-5 md:grid-cols-2">
          {view.fields.map((f) => (
            <Field
              key={f.key}
              field={f}
              value={values[f.key]}
              onChange={(v) => setValues((cur) => ({ ...cur, [f.key]: v }))}
            />
          ))}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t('serverSettings.extra.title')}</CardTitle>
        </CardHeader>
        <CardContent className="flex flex-col gap-2">
          {extra.length === 0 && <p className="text-sm text-muted-foreground">{t('serverSettings.extra.empty')}</p>}
          {extra.map((row, i) => (
            <div key={i} className="flex flex-col gap-1">
              <div className="flex items-center gap-2">
                <Input
                  aria-label={t('serverSettings.extra.key')}
                  placeholder={t('serverSettings.extra.key')}
                  value={row.key}
                  maxLength={view.max_key_len}
                  aria-invalid={extraProblems[i] !== null}
                  onChange={(e) => setExtra((cur) => cur.map((r, j) => (j === i ? { ...r, key: e.target.value } : r)))}
                />
                <Input
                  aria-label={t('serverSettings.extra.value')}
                  placeholder={t('serverSettings.extra.value')}
                  value={row.value}
                  aria-invalid={extraProblems[i] === 'value'}
                  onChange={(e) =>
                    setExtra((cur) => cur.map((r, j) => (j === i ? { ...r, value: e.target.value } : r)))
                  }
                />
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  aria-label={t('serverSettings.extra.remove', { key: row.key })}
                  onClick={() => setExtra((cur) => cur.filter((_, j) => j !== i))}
                >
                  <Trash2 />
                </Button>
              </div>
              {extraProblems[i] && (
                <p className="text-sm text-destructive" role="alert">
                  {t(`serverSettings.extra.problem.${extraProblems[i]}`)}
                </p>
              )}
            </div>
          ))}
          <div>
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={extra.length >= view.max_extra}
              onClick={() => setExtra((cur) => [...cur, { key: '', value: '' }])}
            >
              <Plus />
              {t('serverSettings.extra.add')}
            </Button>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <Lock className="size-4" />
            {t('serverSettings.managed.title')}
          </CardTitle>
        </CardHeader>
        <CardContent>
          <ul className="flex flex-wrap gap-2">
            {view.managed.map((key) => (
              <li key={key} className="rounded-md border bg-muted px-2 py-1 font-mono text-xs text-muted-foreground">
                {key}
              </li>
            ))}
          </ul>
        </CardContent>
      </Card>

      <div className="flex items-center gap-3">
        <Button type="submit" disabled={props.pending || invalid || !dirty}>
          {props.pending ? t('serverSettings.saving') : t('serverSettings.save')}
        </Button>
        {invalid && <span className="text-sm text-destructive">{t('serverSettings.fixErrors')}</span>}
      </div>
    </form>
  )
}

function Field(props: { field: FieldView; value: string; onChange: (value: string) => void }) {
  const { t } = useTranslation()
  const { field, value } = props
  const kind = field.kind
  const problem = validateField(field, value)
  const inputId = `prop-${field.key}`
  const label = t(`serverSettings.fields.${field.key}.label`, { defaultValue: field.key })
  const description = [
    t(`serverSettings.fields.${field.key}.description`, { defaultValue: '' }),
    kind.type === 'int' ? t('serverSettings.range', { min: kind.min, max: kind.max }) : '',
  ]
    .filter(Boolean)
    .join(' ')
  const info = description ? <InfoTip text={description} /> : null

  let control
  switch (kind.type) {
    case 'bool':
      control = (
        <div className="flex items-center gap-2">
          <Checkbox
            id={inputId}
            checked={value === 'true'}
            onCheckedChange={(c) => props.onChange(c ? 'true' : 'false')}
          />
          <Label htmlFor={inputId}>{label}</Label>
          {info}
        </div>
      )
      break
    case 'enum': {
      const items = Object.fromEntries(kind.options.map((o) => [o, t(`serverSettings.options.${o}`, { defaultValue: o })]))
      control = (
        <>
          <div className="flex items-center gap-1.5">
            <Label htmlFor={inputId}>{label}</Label>
            {info}
          </div>
          <Select items={items} value={value} onValueChange={(v) => v && props.onChange(v)}>
            <SelectTrigger id={inputId} className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {kind.options.map((o) => (
                <SelectItem key={o} value={o}>
                  {items[o]}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </>
      )
      break
    }
    case 'int':
      control = (
        <>
          <div className="flex items-center gap-1.5">
            <Label htmlFor={inputId}>{label}</Label>
            {info}
          </div>
          <Input
            id={inputId}
            inputMode="numeric"
            value={value}
            aria-invalid={problem !== null}
            onChange={(e) => props.onChange(e.target.value)}
          />
        </>
      )
      break
    case 'text':
      control = (
        <>
          <Label htmlFor={inputId}>{label}</Label>
          {kind.multiline ? (
            <textarea
              id={inputId}
              rows={2}
              value={value}
              aria-invalid={problem !== null}
              onChange={(e) => props.onChange(e.target.value)}
              className="min-h-16 w-full rounded-lg border border-input bg-transparent px-2.5 py-2 text-sm outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 aria-invalid:border-destructive dark:bg-input/30"
            />
          ) : (
            <Input
              id={inputId}
              value={value}
              aria-invalid={problem !== null}
              onChange={(e) => props.onChange(e.target.value)}
            />
          )}
        </>
      )
      break
  }

  return (
    <div className="flex flex-col gap-1.5">
      {control}
      {problem && (
        <p className="text-sm text-destructive" role="alert">
          {t(`serverSettings.problem.${problem}`)}
        </p>
      )}
    </div>
  )
}

/** Field description, shown on hover or focus. */
function InfoTip(props: { text: string }) {
  return (
    <Tooltip>
      <TooltipTrigger
        type="button"
        aria-label={props.text}
        className="text-muted-foreground hover:text-foreground"
      >
        <Info className="size-3.5" />
      </TooltipTrigger>
      <TooltipContent className="max-w-xs">{props.text}</TooltipContent>
    </Tooltip>
  )
}
