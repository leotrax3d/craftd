import { useTranslation } from 'react-i18next'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { browserTimeZone } from '@/features/schedules/schedule'
import { NumberField } from '../NumberField'
import { type StepProps, CheckField } from './fields'
import { KEEP_RANGE } from './wizard'

function TimeField(props: { id: string; label: string; value: string; onChange: (v: string) => void; invalid: boolean }) {
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <Label htmlFor={props.id}>{props.label}</Label>
      <Input
        id={props.id}
        className="h-10"
        type="time"
        value={props.value}
        onChange={(e) => props.onChange(e.target.value)}
        aria-invalid={props.invalid || undefined}
      />
    </div>
  )
}

export function StepAutomation({ s, set, problem }: StepProps) {
  const { t } = useTranslation()
  const timeProblem = problem === 'time'
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col gap-4 rounded-lg border p-4">
        <CheckField label={t('wizard.automation.backup')} checked={s.backup} onChange={(backup) => set({ backup })} />
        {s.backup && (
          <div className="grid gap-4 sm:grid-cols-2">
            <TimeField
              id="wizard-backup-time"
              label={t('wizard.automation.time')}
              value={s.backupTime}
              onChange={(backupTime) => set({ backupTime })}
              invalid={timeProblem}
            />
            <NumberField
              id="wizard-backup-keep"
              label={t('wizard.automation.keep')}
              value={s.backupKeep}
              onChange={(backupKeep) => set({ backupKeep })}
              min={KEEP_RANGE[0]}
              max={KEEP_RANGE[1]}
              step={1}
              invalid={problem === 'keep'}
            />
            <CheckField checked={s.restartAfterBackup} label={t('schedules.dialog.restartAfterBackup')}
              onChange={(restartAfterBackup) => set({ restartAfterBackup })} />
          </div>
        )}
      </div>
      <div className="flex flex-col gap-4 rounded-lg border p-4">
        <CheckField label={t('wizard.automation.restart')} checked={s.restart} onChange={(restart) => set({ restart })} />
        {s.restart && (
          <div className="grid gap-4 sm:grid-cols-2">
            <TimeField
              id="wizard-restart-time"
              label={t('wizard.automation.time')}
              value={s.restartTime}
              onChange={(restartTime) => set({ restartTime })}
              invalid={timeProblem}
            />
            <div className="flex items-end pb-2">
              <CheckField
                label={t('wizard.automation.announce')}
                checked={s.restartAnnounce}
                onChange={(restartAnnounce) => set({ restartAnnounce })}
              />
            </div>
          </div>
        )}
      </div>
      {(s.backup || s.restart) && (
        <p className="text-xs text-muted-foreground">{t('wizard.automation.zone', { zone: browserTimeZone() })}</p>
      )}
    </div>
  )
}
