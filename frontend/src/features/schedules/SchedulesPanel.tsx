import { useState } from 'react'
import { CirclePause, CirclePlay, Pencil, Plus, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { TFunction } from 'i18next'
import type { RunStatus } from '@/api/types/RunStatus'
import type { ScheduleKind } from '@/api/types/ScheduleKind'
import type { ScheduleView } from '@/api/types/ScheduleView'
import { FormDialog } from '@/components/FormDialog'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { errorMessage } from '@/features/auth/errors'
import { cn } from '@/lib/utils'
import { useCreateSchedule, useDeleteSchedule, useServerSchedules, useUpdateSchedule } from './api'
import { ScheduleDialog } from './ScheduleDialog'
import { browserTimeZone, minutesToTime, newForm, toForm, viewToRequest } from './schedule'

type DialogState =
  | { type: 'create'; kind: ScheduleKind }
  | { type: 'edit'; schedule: ScheduleView }
  | { type: 'delete'; schedule: ScheduleView }
  | null

const STATUS_STYLES: Record<RunStatus, string> = {
  success: 'bg-emerald-500/15 text-emerald-600 dark:text-emerald-400',
  failed: 'bg-destructive/10 text-destructive dark:bg-destructive/20',
  skipped: 'bg-amber-500/15 text-amber-600 dark:text-amber-400',
  missed: 'bg-secondary text-secondary-foreground',
}

/** The announcement texts in the current UI language. */
function defaultTexts(t: TFunction): [string, string, string] {
  return [t('schedules.defaults.tenMin'), t('schedules.defaults.oneMin'), t('schedules.defaults.tenSec')]
}

/**
 * The schedules of one server, limited to `kinds`. The server decides which
 * of them the user may see and change.
 */
export function SchedulesPanel(props: { serverId: string; kinds: readonly ScheduleKind[]; title: string }) {
  const { serverId, kinds } = props
  const { t, i18n } = useTranslation()
  const query = useServerSchedules(serverId)
  const create = useCreateSchedule(serverId)
  const update = useUpdateSchedule(serverId)
  const remove = useDeleteSchedule(serverId)
  const [dialog, setDialog] = useState<DialogState>(null)
  const close = () => {
    setDialog(null)
    create.reset()
    update.reset()
    remove.reset()
  }

  const dateFormat = new Intl.DateTimeFormat(i18n.resolvedLanguage, {
    dateStyle: 'medium',
    timeStyle: 'short',
  })
  const schedules = (query.data?.schedules ?? []).filter((s) => kinds.includes(s.kind))
  // A server has one backup schedule.
  const addable = kinds.filter(
    (k) =>
      query.data?.manageable.includes(k) && !(k === 'backup' && schedules.some((s) => s.kind === 'backup')),
  )
  const canManage = (kind: ScheduleKind) => query.data?.manageable.includes(kind) ?? false

  return (
    <Card>
      <CardHeader>
        <CardTitle>{props.title}</CardTitle>
        <CardDescription>{t('schedules.description')}</CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-4 pt-4">
        {query.isError && (
          <Alert variant="destructive" role="alert">
            <AlertDescription>{errorMessage(t, query.error)}</AlertDescription>
          </Alert>
        )}
        {query.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}
        {query.data && schedules.length === 0 && (
          <p className="text-sm text-muted-foreground">{t('schedules.empty')}</p>
        )}
        {update.isError && dialog === null && (
          <Alert variant="destructive" role="alert">
            <AlertDescription>{errorMessage(t, update.error)}</AlertDescription>
          </Alert>
        )}

        <ul className="flex flex-col gap-3">
          {schedules.map((schedule) => (
            <li key={schedule.id} className="rounded-lg border p-3">
              <div className="flex flex-wrap items-start gap-2">
                <div className="flex min-w-0 flex-1 flex-col gap-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <Badge variant="secondary">{t(`schedules.kinds.${schedule.kind}`)}</Badge>
                    <span className="font-medium">{summary(t, schedule)}</span>
                    {!schedule.enabled && <Badge variant="outline">{t('schedules.paused')}</Badge>}
                  </div>
                  {schedule.command && (
                    <code className="truncate text-sm text-muted-foreground">/{schedule.command}</code>
                  )}
                  {schedule.kind === 'restart' && (
                    <p className="text-xs text-muted-foreground">
                      {schedule.announce ? t('schedules.announcing') : t('schedules.notAnnouncing')}
                    </p>
                  )}
                  {schedule.frequency !== 'interval' && (
                    <p className="text-xs text-muted-foreground">
                      {t('schedules.timezoneIs', { zone: schedule.timezone })}
                    </p>
                  )}
                  {schedule.enabled && schedule.next_run_at != null && (
                    <p className="text-sm">
                      {t('schedules.next', {
                        date: dateFormat.format(new Date(schedule.next_run_at * 1000)),
                      })}
                    </p>
                  )}
                  {schedule.last_run_at != null && (
                    <p className="text-sm text-muted-foreground">
                      {t('schedules.last', {
                        date: dateFormat.format(new Date(schedule.last_run_at * 1000)),
                      })}
                    </p>
                  )}
                </div>
                {canManage(schedule.kind) && (
                  <div className="flex gap-1">
                    <Button
                      variant="ghost"
                      size="icon"
                      disabled={update.isPending}
                      aria-label={t(schedule.enabled ? 'schedules.pause' : 'schedules.resume')}
                      onClick={() =>
                        update.mutate({
                          id: schedule.id,
                          request: viewToRequest(schedule, !schedule.enabled),
                        })
                      }
                    >
                      {schedule.enabled ? <CirclePause /> : <CirclePlay />}
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={t('schedules.edit')}
                      onClick={() => setDialog({ type: 'edit', schedule })}
                    >
                      <Pencil />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={t('schedules.delete.action')}
                      onClick={() => setDialog({ type: 'delete', schedule })}
                    >
                      <Trash2 />
                    </Button>
                  </div>
                )}
              </div>
              <History schedule={schedule} format={dateFormat} />
            </li>
          ))}
        </ul>

        {addable.length > 0 && (
          <div className="flex flex-wrap gap-2">
            {addable.map((kind) => (
              <Button
                key={kind}
                variant="outline"
                size="sm"
                onClick={() => setDialog({ type: 'create', kind })}
              >
                <Plus />
                {t(`schedules.add.${kind}`)}
              </Button>
            ))}
          </div>
        )}
      </CardContent>

      {dialog?.type === 'create' && (
        <ScheduleDialog
          initial={newForm(dialog.kind, browserTimeZone(), defaultTexts(t))}
          editing={false}
          pending={create.isPending}
          error={create.isError ? errorMessage(t, create.error) : undefined}
          onSubmit={(request) => create.mutate(request, { onSuccess: close })}
          onClose={close}
        />
      )}
      {dialog?.type === 'edit' && (
        <ScheduleDialog
          initial={toForm(dialog.schedule, defaultTexts(t))}
          editing
          pending={update.isPending}
          error={update.isError ? errorMessage(t, update.error) : undefined}
          onSubmit={(request) => update.mutate({ id: dialog.schedule.id, request }, { onSuccess: close })}
          onClose={close}
        />
      )}
      {dialog?.type === 'delete' && (
        <FormDialog
          title={t('schedules.delete.title')}
          description={t('schedules.delete.description')}
          submitLabel={t('schedules.delete.action')}
          destructive
          pending={remove.isPending}
          error={remove.isError ? errorMessage(t, remove.error) : undefined}
          onSubmit={() => remove.mutate(dialog.schedule.id, { onSuccess: close })}
          onClose={close}
        />
      )}
    </Card>
  )
}

function summary(t: TFunction, schedule: ScheduleView): string {
  switch (schedule.frequency) {
    case 'daily':
      return t('schedules.summary.daily', {
        time: minutesToTime(schedule.minute_of_day),
      })
    case 'weekly':
      return t('schedules.summary.weekly', {
        day: t(`schedules.weekdays.${schedule.weekday}`),
        time: minutesToTime(schedule.minute_of_day),
      })
    case 'interval':
      return t('schedules.summary.interval', {
        count: schedule.interval_hours,
      })
    case 'cron':
      return t('schedules.summary.cron', { expr: schedule.cron ?? '' })
  }
}

function History(props: { schedule: ScheduleView; format: Intl.DateTimeFormat }) {
  const { t } = useTranslation()
  const { runs } = props.schedule
  return (
    <details className="mt-2 text-sm">
      <summary className="cursor-pointer text-muted-foreground">
        {t('schedules.history.title', { count: runs.length })}
      </summary>
      {runs.length === 0 ? (
        <p className="mt-2 text-muted-foreground">{t('schedules.history.empty')}</p>
      ) : (
        <ul className="mt-2 flex flex-col gap-1.5">
          {runs.map((run) => (
            <li key={`${run.started_at}-${run.finished_at}`} className="flex flex-wrap items-center gap-2">
              <time
                className="tabular-nums text-muted-foreground"
                dateTime={new Date(run.started_at * 1000).toISOString()}
              >
                {props.format.format(new Date(run.started_at * 1000))}
              </time>
              <Badge variant="ghost" className={cn(STATUS_STYLES[run.status], 'hover:bg-inherit')}>
                {t(`schedules.history.status.${run.status}`)}
              </Badge>
              {run.message && (
                <span>
                  {t([
                    `schedules.messages.${run.message}`,
                    `errors.${run.message}`,
                    'schedules.messages.unknown',
                  ])}
                </span>
              )}
            </li>
          ))}
        </ul>
      )}
    </details>
  )
}
