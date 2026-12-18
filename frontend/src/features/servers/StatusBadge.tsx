import { Loader2, Moon, Play, Square, TriangleAlert } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { ServerStatus } from '@/api/types/ServerStatus'
import { Badge } from '@/components/ui/badge'
import { cn } from '@/lib/utils'

const styles: Record<ServerStatus, { className: string; icon: typeof Play }> = {
  running: { className: 'bg-emerald-500/15 text-emerald-600 dark:text-emerald-400', icon: Play },
  sleeping: { className: 'bg-sky-500/15 text-sky-600 dark:text-sky-400', icon: Moon },
  starting: { className: 'bg-amber-500/15 text-amber-600 dark:text-amber-400', icon: Loader2 },
  creating: { className: 'bg-amber-500/15 text-amber-600 dark:text-amber-400', icon: Loader2 },
  restarting: { className: 'bg-amber-500/15 text-amber-600 dark:text-amber-400', icon: Loader2 },
  stopping: { className: 'bg-amber-500/15 text-amber-600 dark:text-amber-400', icon: Loader2 },
  stopped: { className: 'bg-secondary text-secondary-foreground', icon: Square },
  paused: { className: 'bg-secondary text-secondary-foreground', icon: Square },
  crashed: { className: 'bg-destructive/10 text-destructive dark:bg-destructive/20', icon: TriangleAlert },
  failed: { className: 'bg-destructive/10 text-destructive dark:bg-destructive/20', icon: TriangleAlert },
  missing: { className: 'bg-destructive/10 text-destructive dark:bg-destructive/20', icon: TriangleAlert },
  unknown: { className: 'bg-destructive/10 text-destructive dark:bg-destructive/20', icon: TriangleAlert },
}

const busy: readonly ServerStatus[] = ['starting', 'creating', 'restarting', 'stopping']

export function StatusBadge({ status }: { status: ServerStatus }) {
  const { t } = useTranslation()
  const { className, icon: Icon } = styles[status]
  return (
    <Badge variant="ghost" className={cn(className, 'hover:bg-inherit')}>
      <Icon className={cn(busy.includes(status) && 'animate-spin')} aria-hidden />
      {t(`servers.status.${status}`)}
    </Badge>
  )
}
