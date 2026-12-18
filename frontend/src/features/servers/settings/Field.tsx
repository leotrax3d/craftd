import { Info } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { FieldView } from '@/api/types/FieldView'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { validateField } from '../properties'

export function Field(props: { field: FieldView; value: string; onChange: (value: string) => void }) {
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
