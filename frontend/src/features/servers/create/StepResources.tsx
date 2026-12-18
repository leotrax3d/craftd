import { useTranslation } from 'react-i18next'
import { NumberField } from '../NumberField'
import { MEMORY_MAX_MB, MEMORY_MIN_MB, PORT_MAX, PORT_MIN } from '../validation'
import { type StepProps, CheckField } from './fields'

export function StepResources({ s, set, problem }: StepProps) {
  const { t } = useTranslation()
  return (
    <div className="flex flex-col gap-5">
      <div className="grid gap-4 sm:grid-cols-2">
        <NumberField
          id="wizard-memory"
          label={t('servers.create.memory')}
          value={s.memory}
          onChange={(memory) => set({ memory })}
          min={MEMORY_MIN_MB / 1024}
          max={MEMORY_MAX_MB / 1024}
          step={0.25}
          invalid={problem === 'memory'}
        />
        <NumberField
          id="wizard-port"
          label={t('servers.create.port')}
          value={s.port}
          onChange={(port) => set({ port })}
          min={PORT_MIN}
          max={PORT_MAX}
          step={1}
          invalid={problem === 'port' || problem === 'portTaken'}
        />
      </div>
      <div className="flex flex-col gap-3">
        <CheckField label={t('servers.create.autopause')} checked={s.autopause} onChange={(autopause) => set({ autopause })} />
        <CheckField label={t('wizard.resources.autostart')} checked={s.autostart} onChange={(autostart) => set({ autostart })} />
      </div>
    </div>
  )
}
