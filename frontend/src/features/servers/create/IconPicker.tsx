import { useRef } from 'react'
import { Ban, Upload } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/utils'
import { type IconChoice, ICON_TYPES, PRESET_ICONS, presetUrl } from './icons'
import { useIconUrl } from './useIconUrl'

const TILE =
  'relative grid aspect-square w-full place-items-center overflow-hidden rounded-lg border border-input bg-muted/40 outline-none transition-colors hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 aria-pressed:border-primary aria-pressed:ring-2 aria-pressed:ring-primary/60'

/** Preset icons, an upload and (optionally) no icon. */
export function IconPicker(props: {
  /** Leave out to show no selection (changing an existing icon). */
  value?: IconChoice
  onChange: (choice: IconChoice) => void
  allowNone?: boolean
  disabled?: boolean
}) {
  const { t } = useTranslation()
  const file = useRef<HTMLInputElement>(null)
  const uploadUrl = useIconUrl(props.value?.kind === 'upload' ? props.value : undefined)
  return (
    <div className="grid max-w-xl grid-cols-5 gap-2 sm:grid-cols-8" role="group" aria-label={t('wizard.basics.icon')}>
      {PRESET_ICONS.map((name) => (
        <button
          key={name}
          type="button"
          className={TILE}
          disabled={props.disabled}
          aria-pressed={props.value?.kind === 'preset' && props.value.name === name}
          aria-label={t(`wizard.icons.${name}`)}
          title={t(`wizard.icons.${name}`)}
          onClick={() => props.onChange({ kind: 'preset', name })}
        >
          <img src={presetUrl(name)} alt="" width={64} height={64} className="size-full [image-rendering:pixelated]" />
        </button>
      ))}
      <button
        type="button"
        className={cn(TILE, 'text-muted-foreground')}
        disabled={props.disabled}
        aria-pressed={props.value?.kind === 'upload'}
        aria-label={t('wizard.basics.iconUpload')}
        title={t('wizard.basics.iconUpload')}
        onClick={() => file.current?.click()}
      >
        {uploadUrl ? (
          <img src={uploadUrl} alt="" className="size-full object-cover [image-rendering:pixelated]" />
        ) : (
          <Upload className="size-5" aria-hidden />
        )}
      </button>
      {props.allowNone && (
        <button
          type="button"
          className={cn(TILE, 'text-muted-foreground')}
          disabled={props.disabled}
          aria-pressed={props.value?.kind === 'none'}
          aria-label={t('wizard.basics.iconNone')}
          title={t('wizard.basics.iconNone')}
          onClick={() => props.onChange({ kind: 'none' })}
        >
          <Ban className="size-5" aria-hidden />
        </button>
      )}
      <input
        ref={file}
        type="file"
        hidden
        accept={ICON_TYPES.join(',')}
        onChange={(e) => {
          const f = e.target.files?.[0]
          e.target.value = ''
          if (f) props.onChange({ kind: 'upload', file: f })
        }}
      />
    </div>
  )
}
