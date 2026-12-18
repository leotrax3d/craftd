import { useEffect, useState } from 'react'
import { Check, Circle, Loader2, X } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { ServerStatus } from '@/api/types/ServerStatus'
import { creationProgress, type StepState } from './progress'

function Icon({ state }: { state: StepState }) {
  if (state === 'active') return <Loader2 className="size-4 animate-spin" aria-hidden />
  if (state === 'done') return <Check className="size-4 text-primary" aria-hidden />
  if (state === 'failed') return <X className="size-4 text-destructive" aria-hidden />
  return <Circle className="size-4 text-muted-foreground" aria-hidden />
}

/** Pulling the image and the first start of a server that was just created. */
export function CreationProgressPanel(props: {
  status: ServerStatus
  onboarding?: { autostart: boolean; at: number }
}) {
  const { t } = useTranslation()
  // The panel disappears on its own when the expected start window is over.
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 5000)
    return () => clearInterval(timer)
  }, [])
  const progress = creationProgress(props.status, props.onboarding, now)
  if (!progress) return null
  const rows: [string, StepState][] = [
    [t('servers.progress.created'), 'done'],
    [t('servers.progress.image'), progress.image],
  ]
  if (progress.start) rows.push([t('servers.progress.start'), progress.start])
  return (
    <ul className="flex flex-col gap-2 rounded-lg border bg-muted/30 p-3 text-sm" aria-live="polite">
      {rows.map(([label, state]) => (
        <li key={label} className="flex items-center gap-2.5">
          <Icon state={state} />
          <span className={state === 'pending' ? 'text-muted-foreground' : undefined}>{label}</span>
        </li>
      ))}
    </ul>
  )
}
