import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { Frequency } from '@/api/types/Frequency'
import type { ScheduleRequest } from '@/api/types/ScheduleRequest'
import { FormDialog } from '@/components/FormDialog'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import {
  FREQUENCIES,
  INTERVAL_MAX_HOURS,
  KEEP_MAX,
  TEXT_MAX_CHARS,
  timeZoneNames,
  toRequest,
  type ScheduleForm,
} from './schedule'

const WEEKDAYS = [0, 1, 2, 3, 4, 5, 6] as const
const ZONE_LIST_ID = 'schedule-zones'

/** Create or edit one schedule. `error` is a problem reported by the server. */
export function ScheduleDialog(props: {
  initial: ScheduleForm
  editing: boolean
  pending: boolean
  error?: string
  onSubmit: (request: ScheduleRequest) => void
  onClose: () => void
}) {
  const { t } = useTranslation()
  const [form, setForm] = useState(props.initial)
  const [problem, setProblem] = useState<string | null>(null)
  const change = (patch: Partial<ScheduleForm>) => {
    setForm((f) => ({ ...f, ...patch }))
    setProblem(null)
  }

  const frequencyItems = Object.fromEntries(FREQUENCIES.map((f) => [f, t(`schedules.frequency.${f}`)]))
  const weekdayItems = Object.fromEntries(WEEKDAYS.map((d) => [String(d), t(`schedules.weekdays.${d}`)]))
  const timed = form.frequency === 'daily' || form.frequency === 'weekly'

  const submit = () => {
    const result = toRequest(form)
    if ('problem' in result) {
      setProblem(
        t(`schedules.invalid.${result.problem}`, {
          max: INTERVAL_MAX_HOURS,
          keepMax: KEEP_MAX,
          textMax: TEXT_MAX_CHARS,
        }),
      )
      return
    }
    props.onSubmit(result.request)
  }

  const kind = form.kind
  return (
    <FormDialog
      title={t(props.editing ? 'schedules.dialog.editTitle' : 'schedules.dialog.createTitle', {
        kind: t(`schedules.kinds.${kind}`),
      })}
      description={t(`schedules.dialog.description.${kind}`)}
      submitLabel={t('schedules.dialog.save')}
      pending={props.pending}
      error={problem ?? props.error}
      onSubmit={submit}
      onClose={props.onClose}
    >
      <div className="flex max-h-[60vh] flex-col gap-4 overflow-y-auto px-0.5">
        {kind === 'command' && (
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="schedule-command">{t('schedules.dialog.command')}</Label>
            <Input
              id="schedule-command"
              value={form.command}
              maxLength={256}
              placeholder="say Hello!"
              autoComplete="off"
              spellCheck={false}
              onChange={(e) => change({ command: e.target.value })}
            />
            <p className="text-xs text-muted-foreground">{t('schedules.dialog.commandHint')}</p>
          </div>
        )}

        <div className="grid gap-4 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="schedule-frequency">{t('schedules.dialog.frequency')}</Label>
            <Select
              items={frequencyItems}
              value={form.frequency}
              onValueChange={(v) => v && change({ frequency: v as Frequency })}
            >
              <SelectTrigger id="schedule-frequency" className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {FREQUENCIES.map((f) => (
                  <SelectItem key={f} value={f}>
                    {frequencyItems[f]}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          {form.frequency === 'weekly' && (
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="schedule-weekday">{t('schedules.dialog.weekday')}</Label>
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
              <Label htmlFor="schedule-time">{t('schedules.dialog.time')}</Label>
              <Input
                id="schedule-time"
                type="time"
                value={form.time}
                onChange={(e) => change({ time: e.target.value })}
              />
            </div>
          )}
          {form.frequency === 'interval' && (
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="schedule-interval">{t('schedules.dialog.everyHours')}</Label>
              <Input
                id="schedule-interval"
                inputMode="numeric"
                value={form.intervalHours}
                onChange={(e) => change({ intervalHours: e.target.value })}
              />
            </div>
          )}
          {kind === 'backup' && (
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="schedule-keep">{t('schedules.dialog.keep')}</Label>
              <Input
                id="schedule-keep"
                inputMode="numeric"
                value={form.keepLast}
                onChange={(e) => change({ keepLast: e.target.value })}
              />
            </div>
          )}
        </div>

        {form.frequency === 'cron' && (
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="schedule-cron">{t('schedules.dialog.cron')}</Label>
            <Input
              id="schedule-cron"
              value={form.cron}
              className="font-mono"
              placeholder="0 4 * * *"
              autoComplete="off"
              spellCheck={false}
              onChange={(e) => change({ cron: e.target.value })}
            />
            <p className="text-xs text-muted-foreground">
              {t('schedules.dialog.cronHint', {
                kind: t(`schedules.minSpacing.${kind}`),
              })}
            </p>
          </div>
        )}

        {form.frequency !== 'interval' && (
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="schedule-timezone">{t('schedules.dialog.timezone')}</Label>
            <Input
              id="schedule-timezone"
              list={ZONE_LIST_ID}
              value={form.timezone}
              autoComplete="off"
              spellCheck={false}
              onChange={(e) => change({ timezone: e.target.value })}
            />
            <datalist id={ZONE_LIST_ID}>
              {timeZoneNames(props.initial.timezone).map((zone) => (
                <option key={zone} value={zone} />
              ))}
            </datalist>
            <p className="text-xs text-muted-foreground">{t('schedules.dialog.timezoneHint')}</p>
          </div>
        )}

        {kind === 'backup' && (
          <p className="text-xs text-muted-foreground">{t('schedules.dialog.keepHint')}</p>
        )}

        {kind === 'restart' && (
          <fieldset className="flex flex-col gap-3 rounded-lg border p-3">
            <legend className="px-1 text-sm font-medium">{t('schedules.dialog.announcements')}</legend>
            <div className="flex items-center gap-2">
              <Checkbox
                id="schedule-announce"
                checked={form.announce}
                onCheckedChange={(checked) => change({ announce: checked === true })}
              />
              <Label htmlFor="schedule-announce">{t('schedules.dialog.announce')}</Label>
            </div>
            {form.announce && (
              <>
                <p className="text-xs text-muted-foreground">{t('schedules.dialog.announceHint')}</p>
                <TextField
                  id="schedule-msg-10m"
                  label={t('schedules.dialog.msgTenMin')}
                  value={form.tenMin}
                  onChange={(tenMin) => change({ tenMin })}
                />
                <TextField
                  id="schedule-msg-1m"
                  label={t('schedules.dialog.msgOneMin')}
                  value={form.oneMin}
                  onChange={(oneMin) => change({ oneMin })}
                />
                <TextField
                  id="schedule-msg-10s"
                  label={t('schedules.dialog.msgTenSec')}
                  value={form.tenSec}
                  onChange={(tenSec) => change({ tenSec })}
                />
              </>
            )}
          </fieldset>
        )}

        <div className="flex items-center gap-2">
          <Checkbox
            id="schedule-enabled"
            checked={form.enabled}
            onCheckedChange={(checked) => change({ enabled: checked === true })}
          />
          <Label htmlFor="schedule-enabled">{t('schedules.dialog.enabled')}</Label>
        </div>
      </div>
    </FormDialog>
  )
}

function TextField(props: { id: string; label: string; value: string; onChange: (value: string) => void }) {
  return (
    <div className="flex flex-col gap-1.5">
      <Label htmlFor={props.id}>{props.label}</Label>
      <Input
        id={props.id}
        value={props.value}
        maxLength={TEXT_MAX_CHARS}
        autoComplete="off"
        onChange={(e) => props.onChange(e.target.value)}
      />
    </div>
  )
}
