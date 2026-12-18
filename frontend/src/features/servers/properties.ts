import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import type { ExtraEntry } from '@/api/types/ExtraEntry'
import type { FieldView } from '@/api/types/FieldView'
import type { PropertiesSaved } from '@/api/types/PropertiesSaved'
import type { PropertiesUpdate } from '@/api/types/PropertiesUpdate'
import type { PropertiesView } from '@/api/types/PropertiesView'

const propertiesKey = (id: string) => ['servers', 'properties', id] as const

export function useProperties(id: string) {
  return useQuery({
    queryKey: propertiesKey(id),
    queryFn: () => apiFetch<PropertiesView>(`/api/v1/servers/${id}/properties`),
  })
}

export function useSaveProperties(id: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (update: PropertiesUpdate) =>
      apiFetch<PropertiesSaved>(`/api/v1/servers/${id}/properties`, { method: 'PUT', body: update }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: propertiesKey(id) }),
  })
}

export type FieldProblem = 'number' | 'range' | 'option' | 'long' | 'control'

// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u001f\u007f-\u009f]/
// eslint-disable-next-line no-control-regex
const CONTROL_EXCEPT_NEWLINE = /[\u0000-\u0009\u000b-\u001f\u007f-\u009f]/

/** Mirrors `properties::fields::validate_value` in the backend. */
export function validateField(field: FieldView, value: string): FieldProblem | null {
  const kind = field.kind
  switch (kind.type) {
    case 'bool':
      return value === 'true' || value === 'false' ? null : 'option'
    case 'enum':
      return kind.options.includes(value) ? null : 'option'
    case 'int': {
      if (!/^-?\d+$/.test(value)) return 'number'
      const n = Number(value)
      return String(n) === value && n >= kind.min && n <= kind.max ? null : 'range'
    }
    case 'text':
      if ([...value].length > kind.max_len) return 'long'
      return (kind.multiline ? CONTROL_EXCEPT_NEWLINE : CONTROL).test(value) ? 'control' : null
  }
}

export type ExtraProblem = 'key' | 'duplicate' | 'known' | 'managed' | 'value'

const KEY_PATTERN = /^[A-Za-z0-9._-]+$/

/** Mirrors the free-form entry rules of the backend; one result per row. */
export function validateExtra(
  rows: ExtraEntry[],
  view: Pick<PropertiesView, 'fields' | 'managed' | 'max_key_len' | 'max_value_len'>,
): (ExtraProblem | null)[] {
  const known = new Set(view.fields.map((f) => f.key))
  const managed = new Set(view.managed)
  const seen = new Set<string>()
  return rows.map((row) => {
    let problem: ExtraProblem | null = null
    if (managed.has(row.key)) problem = 'managed'
    else if (row.key.length === 0 || row.key.length > view.max_key_len || !KEY_PATTERN.test(row.key)) problem = 'key'
    else if (known.has(row.key)) problem = 'known'
    else if (seen.has(row.key)) problem = 'duplicate'
    else if ([...row.value].length > view.max_value_len || CONTROL.test(row.value)) problem = 'value'
    seen.add(row.key)
    return problem
  })
}

/** Only fields that differ from what the file effectively says are sent. */
export function buildUpdate(
  view: PropertiesView,
  values: Record<string, string>,
  extra: ExtraEntry[],
): PropertiesUpdate {
  const fields: Record<string, string> = {}
  for (const f of view.fields) {
    const current = f.value ?? f.default
    if (values[f.key] !== undefined && values[f.key] !== current) fields[f.key] = values[f.key]
  }
  return { fields, extra }
}

export function isDirty(view: PropertiesView, values: Record<string, string>, extra: ExtraEntry[]): boolean {
  const update = buildUpdate(view, values, extra)
  return (
    Object.keys(update.fields).length > 0 ||
    extra.length !== view.extra.length ||
    extra.some((e, i) => e.key !== view.extra[i].key || e.value !== view.extra[i].value)
  )
}
