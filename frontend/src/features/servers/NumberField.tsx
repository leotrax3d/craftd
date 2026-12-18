import { ChevronDown, ChevronUp } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'

/** Text field with up/down steppers (arrow keys work too). */
export function NumberField(props: {
  id: string
  label: string
  value: string
  onChange: (value: string) => void
  min: number
  max: number
  step: number
  invalid?: boolean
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
          aria-invalid={props.invalid || undefined}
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
