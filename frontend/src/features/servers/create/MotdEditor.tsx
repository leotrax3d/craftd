import { useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { Label } from '@/components/ui/label'
import { cn } from '@/lib/utils'
import { COLORS, parseMotd, type Segment } from './motd'

const FORMATS = [
  { code: 'l', key: 'bold', style: 'font-bold' },
  { code: 'o', key: 'italic', style: 'italic' },
  { code: 'n', key: 'underline', style: 'underline' },
  { code: 'r', key: 'reset', style: '' },
] as const

function Span({ seg }: { seg: Segment }) {
  return (
    <span
      style={{ color: seg.color }}
      className={cn(
        seg.bold && 'font-bold',
        seg.italic && 'italic',
        (seg.underline || seg.strike) && 'underline',
        seg.strike && !seg.underline && 'line-through',
      )}
    >
      {seg.obfuscated ? '▒'.repeat(seg.text.length) : seg.text}
    </span>
  )
}

/** The server list entry as Minecraft shows it. */
export function ServerListPreview(props: { name: string; motd: string; icon?: string; maxPlayers: string }) {
  const { t } = useTranslation()
  const lines = parseMotd(props.motd.trim() === '' ? t('wizard.basics.motdDefault') : props.motd).slice(0, 2)
  return (
    <div
      className="flex items-center gap-3 rounded-lg border border-black/60 bg-[#1b1b1b] p-2 font-mono text-sm leading-snug text-white sm:gap-4"
      aria-label={t('wizard.basics.preview')}
      role="img"
    >
      {props.icon ? (
        <img src={props.icon} alt="" className="size-14 shrink-0 [image-rendering:pixelated] sm:size-16" />
      ) : (
        <span className="size-14 shrink-0 bg-[#333] sm:size-16" />
      )}
      <div className="min-w-0 flex-1">
        <div className="flex justify-between gap-2">
          <span className="truncate">{props.name.trim() || t('wizard.basics.nameDefault')}</span>
          <span className="shrink-0 text-[#8a8a8a]">0/{props.maxPlayers}</span>
        </div>
        {lines.map((line, i) => (
          <div key={i} className="truncate text-[#aaaaaa]">
            {line.length === 0 ? '\u00a0' : line.map((seg, j) => <Span key={j} seg={{ ...seg, color: seg.color ?? '#aaaaaa' }} />)}
          </div>
        ))}
      </div>
    </div>
  )
}

/** Text with `&` color codes, a small palette and format buttons. */
export function MotdEditor(props: {
  id: string
  value: string
  onChange: (value: string) => void
  invalid?: boolean
  max: number
}) {
  const { t } = useTranslation()
  const area = useRef<HTMLTextAreaElement>(null)
  const insert = (code: string) => {
    const el = area.current
    const at = el?.selectionEnd ?? props.value.length
    const text = `&${code}`
    props.onChange(props.value.slice(0, at) + text + props.value.slice(at))
    requestAnimationFrame(() => {
      el?.focus()
      el?.setSelectionRange(at + text.length, at + text.length)
    })
  }
  return (
    <div className="flex flex-col gap-2">
      <Label htmlFor={props.id}>{t('wizard.basics.description')}</Label>
      <textarea
        id={props.id}
        ref={area}
        rows={2}
        value={props.value}
        onChange={(e) => props.onChange(e.target.value)}
        placeholder={t('wizard.basics.motdDefault')}
        aria-invalid={props.invalid || undefined}
        className="min-h-16 w-full resize-y rounded-lg border border-input bg-transparent px-2.5 py-2 font-mono text-base outline-none transition-colors placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 aria-invalid:border-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/20 md:text-sm dark:bg-input/30"
      />
      <div className="flex flex-wrap items-center gap-1.5">
        {Object.entries(COLORS).map(([code, color]) => (
          <button
            key={code}
            type="button"
            className="size-6 rounded border border-black/40 outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
            style={{ backgroundColor: color }}
            aria-label={t('wizard.basics.color', { code })}
            onClick={() => insert(code)}
          />
        ))}
        <span className="mx-1 h-5 w-px bg-border" aria-hidden />
        {FORMATS.map((f) => (
          <button
            key={f.code}
            type="button"
            className={cn(
              'h-6 rounded border border-input px-2 text-xs outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50',
              f.style,
            )}
            onClick={() => insert(f.code)}
          >
            {t(`wizard.basics.format.${f.key}`)}
          </button>
        ))}
      </div>
    </div>
  )
}
