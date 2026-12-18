import type { ReactNode } from 'react'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import type { Problem, WizardState } from './wizard'

/** What every step receives. */
export interface StepProps {
  s: WizardState
  set: (patch: Partial<WizardState>) => void
  /** Shown after the user tried to continue. */
  problem?: Problem
}

export function TextField(props: {
  id: string
  label: string
  value: string
  onChange: (value: string) => void
  hint?: string
  invalid?: boolean
  autoFocus?: boolean
  disabled?: boolean
  maxLength?: number
  placeholder?: string
}) {
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <Label htmlFor={props.id}>{props.label}</Label>
      <Input
        id={props.id}
        className="h-10"
        value={props.value}
        onChange={(e) => props.onChange(e.target.value)}
        autoComplete="off"
        autoFocus={props.autoFocus}
        disabled={props.disabled}
        maxLength={props.maxLength}
        placeholder={props.placeholder}
        aria-invalid={props.invalid || undefined}
        aria-describedby={props.hint ? `${props.id}-hint` : undefined}
      />
      {props.hint && (
        <p id={`${props.id}-hint`} className="text-xs text-muted-foreground">
          {props.hint}
        </p>
      )}
    </div>
  )
}

export function CheckField(props: {
  label: ReactNode
  checked: boolean
  onChange: (checked: boolean) => void
  hint?: string
  disabled?: boolean
}) {
  return (
    <label className="flex items-start gap-2.5 text-sm">
      <Checkbox
        className="mt-0.5"
        checked={props.checked}
        onCheckedChange={props.onChange}
        disabled={props.disabled}
      />
      <span className="flex flex-col">
        <span>{props.label}</span>
        {props.hint && <span className="text-xs text-muted-foreground">{props.hint}</span>}
      </span>
    </label>
  )
}

export function SelectField(props: {
  id: string
  label: string
  value: string
  items: Record<string, string>
  onChange: (value: string) => void
  disabled?: boolean
}) {
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <Label htmlFor={props.id}>{props.label}</Label>
      <Select
        items={props.items}
        value={props.value}
        disabled={props.disabled}
        onValueChange={(v) => v && props.onChange(v)}
      >
        <SelectTrigger id={props.id} className="h-10 w-full">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {Object.entries(props.items).map(([value, label]) => (
            <SelectItem key={value} value={value}>
              {label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  )
}

/** Two choices as buttons. */
export function Segmented<T extends string>(props: {
  label: string
  value: T
  options: readonly { value: T; label: string }[]
  onChange: (value: T) => void
}) {
  return (
    <div role="radiogroup" aria-label={props.label} className="grid w-full grid-flow-col auto-cols-fr gap-1 rounded-lg bg-muted p-1 sm:w-fit">
      {props.options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={props.value === o.value}
          className="rounded-md px-3 py-1.5 text-sm font-medium transition-colors outline-none focus-visible:ring-3 focus-visible:ring-ring/50 aria-checked:bg-background aria-checked:shadow-sm aria-[checked=false]:text-muted-foreground aria-[checked=false]:hover:text-foreground"
          onClick={() => props.onChange(o.value)}
        >
          {o.label}
        </button>
      ))}
    </div>
  )
}
