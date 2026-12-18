import { useState, type FormEvent, type ReactNode } from 'react'
import { Plus, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { ApiError } from '@/api/client'
import type { ExtraEntry } from '@/api/types/ExtraEntry'
import type { FieldView } from '@/api/types/FieldView'
import type { PropertiesView } from '@/api/types/PropertiesView'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { errorMessage } from '@/features/auth/errors'
import { buildUpdate, isDirty, useProperties, useSaveProperties, validateExtra, validateField } from '../properties'
import { Field } from './Field'

export interface SectionContext {
  values: Record<string, string>
  setValue: (key: string, value: string) => void
}

/**
 * One group of `server.properties` fields with its own save button. Only the
 * fields of this group are sent; the free-form entries stay as they are
 * unless `withExtra` is set.
 */
export function PropertiesSection(props: {
  serverId: string
  /** Keys to show, in order; a function picks them from all known fields. */
  pick: readonly string[] | ((field: FieldView) => boolean)
  withExtra?: boolean
  /** Replaces the generic control of a field (or hides it with `null`). */
  renderField?: (field: FieldView, ctx: SectionContext) => ReactNode | undefined
  /** Content above the fields. */
  lead?: (ctx: SectionContext) => ReactNode
  /** Content below the fields (inside the form). */
  children?: ReactNode
}) {
  const { t } = useTranslation()
  const query = useProperties(props.serverId)
  const save = useSaveProperties(props.serverId)
  const [saved, setSaved] = useState<number | null>(null)

  const error = query.error ?? save.error
  return (
    <div className="flex flex-col gap-3">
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
      {query.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}
      {query.data && (
        <Form
          // A fresh copy of the file resets the form after saving.
          key={query.dataUpdatedAt}
          view={query.data}
          pick={props.pick}
          withExtra={props.withExtra ?? false}
          renderField={props.renderField}
          lead={props.lead}
          pending={save.isPending}
          saved={saved}
          onSave={(update) => {
            setSaved(null)
            save.mutate(update, { onSuccess: (r) => setSaved(r.changed.length) })
          }}
        >
          {props.children}
        </Form>
      )}
    </div>
  )
}

function Form(props: {
  view: PropertiesView
  pick: readonly string[] | ((field: FieldView) => boolean)
  withExtra: boolean
  renderField?: (field: FieldView, ctx: SectionContext) => ReactNode | undefined
  lead?: (ctx: SectionContext) => ReactNode
  pending: boolean
  saved: number | null
  onSave: (update: ReturnType<typeof buildUpdate>) => void
  children?: ReactNode
}) {
  const { t } = useTranslation()
  const { view } = props
  const [values, setValues] = useState<Record<string, string>>(() =>
    Object.fromEntries(view.fields.map((f) => [f.key, f.value ?? f.default])),
  )
  const [extra, setExtra] = useState<ExtraEntry[]>(view.extra)

  const { pick } = props
  const fields = Array.isArray(pick)
    ? (pick as readonly string[]).flatMap((k) => view.fields.filter((f) => f.key === k))
    : view.fields.filter(pick as (f: FieldView) => boolean)
  const mine = new Set(fields.map((f) => f.key))
  // Only this section's keys are compared and sent.
  const scoped = { ...view, fields }
  const scopedValues = Object.fromEntries(Object.entries(values).filter(([k]) => mine.has(k)))
  const sentExtra = props.withExtra ? extra : view.extra

  const fieldProblems = fields.filter((f) => validateField(f, values[f.key]) !== null)
  const extraProblems = props.withExtra ? validateExtra(extra, view) : []
  const invalid = fieldProblems.length > 0 || extraProblems.some((p) => p !== null)
  const dirty = isDirty(scoped, scopedValues, sentExtra)

  const ctx: SectionContext = { values, setValue: (key, v) => setValues((cur) => ({ ...cur, [key]: v })) }

  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!invalid && dirty) props.onSave(buildUpdate(scoped, scopedValues, sentExtra))
  }

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      {!view.exists && <p className="text-sm text-muted-foreground">{t('serverSettings.noFile')}</p>}
      {props.lead?.(ctx)}
      {fields.length > 0 && (
        <div className="grid gap-x-6 gap-y-3 sm:grid-cols-2">
          {fields.map((f) => {
            const custom = props.renderField?.(f, ctx)
            if (custom !== undefined) return custom === null ? null : <div key={f.key} className="sm:col-span-2">{custom}</div>
            return <Field key={f.key} field={f} value={values[f.key]} onChange={(v) => ctx.setValue(f.key, v)} />
          })}
        </div>
      )}
      {props.withExtra && (
        <ExtraEditor view={view} rows={extra} problems={extraProblems} onChange={setExtra} />
      )}
      {props.children}
      <div className="sticky bottom-0 z-10 flex flex-wrap items-center gap-3 border-t bg-background py-3">
        <Button type="submit" size="sm" disabled={props.pending || invalid || !dirty}>
          {props.pending ? t('serverSettings.saving') : t('serverSettings.save')}
        </Button>
        {invalid && <span className="text-sm text-destructive">{t('serverSettings.fixErrors')}</span>}
        {props.saved !== null && !dirty && (
          <span role="status" className="text-sm text-muted-foreground">
            {t('serverSettings.restartRequired', { count: props.saved })}
          </span>
        )}
      </div>
    </form>
  )
}

function ExtraEditor(props: {
  view: PropertiesView
  rows: ExtraEntry[]
  problems: (string | null)[]
  onChange: (rows: ExtraEntry[]) => void
}) {
  const { t } = useTranslation()
  const { view, rows, problems } = props
  const patch = (i: number, p: Partial<ExtraEntry>) =>
    props.onChange(rows.map((r, j) => (j === i ? { ...r, ...p } : r)))
  return (
    <div className="flex flex-col gap-2">
      <h3 className="text-sm font-medium">{t('serverSettings.extra.title')}</h3>
      {rows.length === 0 && <p className="text-sm text-muted-foreground">{t('serverSettings.extra.empty')}</p>}
      {rows.map((row, i) => (
        <div key={i} className="flex flex-col gap-1">
          <div className="flex items-center gap-2">
            <Input
              aria-label={t('serverSettings.extra.key')}
              placeholder={t('serverSettings.extra.key')}
              value={row.key}
              maxLength={view.max_key_len}
              aria-invalid={problems[i] !== null}
              onChange={(e) => patch(i, { key: e.target.value })}
            />
            <Input
              aria-label={t('serverSettings.extra.value')}
              placeholder={t('serverSettings.extra.value')}
              value={row.value}
              aria-invalid={problems[i] === 'value'}
              onChange={(e) => patch(i, { value: e.target.value })}
            />
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label={t('serverSettings.extra.remove', { key: row.key })}
              onClick={() => props.onChange(rows.filter((_, j) => j !== i))}
            >
              <Trash2 />
            </Button>
          </div>
          {problems[i] && (
            <p className="text-sm text-destructive" role="alert">
              {t(`serverSettings.extra.problem.${problems[i]}`)}
            </p>
          )}
        </div>
      ))}
      <div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={rows.length >= view.max_extra}
          onClick={() => props.onChange([...rows, { key: '', value: '' }])}
        >
          <Plus />
          {t('serverSettings.extra.add')}
        </Button>
      </div>
    </div>
  )
}
