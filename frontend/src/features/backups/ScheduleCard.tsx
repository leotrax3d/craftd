import { useState, type FormEvent } from 'react'
import { useTranslation } from 'react-i18next'
import type { ScheduleView } from '@/api/types/ScheduleView'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { errorMessage } from '@/features/auth/errors'
import { useSaveSchedule } from './api'
import {
  browserOffsetMin,
  formatOffset,
  INTERVAL_MAX_HOURS,
  KEEP_MAX,
  toForm,
  toRequest,
  type ScheduleMode,
} from './schedule'

const MODES: readonly ScheduleMode[] = ['off', 'daily', 'weekly', 'interval']
const WEEKDAYS = [0, 1, 2, 3, 4, 5, 6] as const

/** Per-server backup schedule: off, daily, weekly or every N hours, plus retention. */
export function ScheduleCard({ serverId, schedule }: { serverId: string; schedule: ScheduleView }) {
  const { t, i18n } = useTranslation()
  const save = useSaveSchedule(serverId)
  const offset = browserOffsetMin()
  // The saved schedule is the starting point; edits live in this state.
  const [form, setForm] = useState(() => toForm(schedule, offset))
  const [problem, setProblem] = useState<string | null>(null)
  const [saved, setSaved] = useState(false)
  const change = (patch: Partial<typeof form>) => {
    setForm((f) => ({ ...f, ...patch }))
    setSaved(false)
    setProblem(null)
  }

  const modeItems = Object.fromEntries(MODES.map((m) => [m, t(`backups.schedule.mode.${m}`)]))
  const weekdayItems = Object.fromEntries(WEEKDAYS.map((d) => [String(d), t(`backups.schedule.weekdays.${d}`)]))
  const timeFormat = new Intl.DateTimeFormat(i18n.resolvedLanguage, {
    dateStyle: 'medium',
    timeStyle: 'short',
  })

  const submit = (e: FormEvent) => {
    e.preventDefault()
    const result = toRequest(form, offset)
    if ('problem' in result) {
      setProblem(t(`backups.schedule.invalid.${result.problem}`, { max: INTERVAL_MAX_HOURS, keepMax: KEEP_MAX }))
      return
    }
    save.mutate(result.request, { onSuccess: () => setSaved(true) })
  }

  const timed = form.mode === 'daily' || form.mode === 'weekly'
  return (
    <Card>
      <form onSubmit={submit} noValidate>
        <CardHeader>
          <CardTitle>{t('backups.schedule.title')}</CardTitle>
          <CardDescription>{t('backups.schedule.description')}</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-4 pt-4">
          <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="schedule-mode">{t('backups.schedule.frequency')}</Label>
              <Select items={modeItems} value={form.mode} onValueChange={(v) => v && change({ mode: v as ScheduleMode })}>
                <SelectTrigger id="schedule-mode" className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {MODES.map((m) => (
                    <SelectItem key={m} value={m}>
                      {modeItems[m]}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
            {form.mode === 'weekly' && (
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="schedule-weekday">{t('backups.schedule.weekday')}</Label>
                <Select
                  items={weekdayItems}
                  value={String(form.weekday)}
                  onValueChange={(v) => v && change({ weekday: Number(v) })}
                >
                  <SelectTrigger id="schedule-weekday" className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {WEEKDAYS.map((d) => (
                      <SelectItem key={d} value={String(d)}>
                        {weekdayItems[String(d)]}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            )}
            {timed && (
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="schedule-time">{t('backups.schedule.time')}</Label>
                <Input
                  id="schedule-time"
                  type="time"
                  value={form.time}
                  onChange={(e) => change({ time: e.target.value })}
                />
              </div>
            )}
            {form.mode === 'interval' && (
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="schedule-interval">{t('backups.schedule.everyHours')}</Label>
                <Input
                  id="schedule-interval"
                  inputMode="numeric"
                  value={form.intervalHours}
                  onChange={(e) => change({ intervalHours: e.target.value })}
                />
              </div>
            )}
            {form.mode !== 'off' && (
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="schedule-keep">{t('backups.schedule.keep')}</Label>
                <Input
                  id="schedule-keep"
                  inputMode="numeric"
                  value={form.keepLast}
                  onChange={(e) => change({ keepLast: e.target.value })}
                />
              </div>
            )}
          </div>
          {form.mode !== 'off' && (
            <p className="text-sm text-muted-foreground">
              {t('backups.schedule.keepHint')}
              {timed && ` ${t('backups.schedule.timezone', { offset: formatOffset(offset) })}`}
            </p>
          )}
          {schedule.enabled && schedule.next_run_at != null && (
            <p className="text-sm">
              {t('backups.schedule.next', { date: timeFormat.format(new Date(schedule.next_run_at * 1000)) })}
            </p>
          )}
          {schedule.last_run_at != null && (
            <p className="text-sm text-muted-foreground">
              {t('backups.schedule.last', { date: timeFormat.format(new Date(schedule.last_run_at * 1000)) })}
            </p>
          )}
          {(problem || save.isError) && (
            <Alert variant="destructive" role="alert">
              <AlertDescription>{problem ?? errorMessage(t, save.error)}</AlertDescription>
            </Alert>
          )}
          {saved && <p className="text-sm text-emerald-600 dark:text-emerald-400">{t('backups.schedule.saved')}</p>}
        </CardContent>
        <CardFooter>
          <Button type="submit" disabled={save.isPending}>
            {save.isPending ? t('auth.pending') : t('backups.schedule.save')}
          </Button>
        </CardFooter>
      </form>
    </Card>
  )
}
