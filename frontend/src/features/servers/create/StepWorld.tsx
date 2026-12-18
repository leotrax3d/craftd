import { useRef } from 'react'
import { Upload, X } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { formatBytes } from '@/features/files/paths'
import { type StepProps, CheckField, SelectField, TextField } from './fields'
import { SEED_MAX, WORLD_TYPES } from './wizard'

export function StepWorld({ s, set, problem }: StepProps) {
  const { t } = useTranslation()
  const file = useRef<HTMLInputElement>(null)
  const typeItems = Object.fromEntries(WORLD_TYPES.map((x) => [x, t(`wizard.world.types.${x}`)]))
  const uploaded = s.worldZip !== null
  return (
    <div className="flex flex-col gap-5">
      <TextField
        id="wizard-level"
        label={t('wizard.world.levelName')}
        value={s.levelName}
        onChange={(levelName) => set({ levelName })}
        invalid={problem === 'levelName'}
        maxLength={64}
      />
      <div className="flex flex-col gap-2">
        <Label>{t('wizard.world.upload')}</Label>
        <div className="flex flex-wrap items-center gap-2">
          <Button type="button" variant="outline" onClick={() => file.current?.click()}>
            <Upload />
            {s.worldZip ? s.worldZip.name : t('wizard.world.choose')}
          </Button>
          {s.worldZip && (
            <>
              <span className="text-sm text-muted-foreground">{formatBytes(s.worldZip.size)}</span>
              <Button
                type="button"
                variant="ghost"
                size="icon"
                aria-label={t('wizard.world.remove')}
                onClick={() => set({ worldZip: null })}
              >
                <X />
              </Button>
            </>
          )}
        </div>
        <p className="text-xs text-muted-foreground">{t('wizard.world.uploadHint')}</p>
        {problem === 'worldZip' && <p className="text-xs text-destructive">{t('wizard.problems.worldZip')}</p>}
        <input
          ref={file}
          type="file"
          hidden
          accept=".zip,application/zip"
          onChange={(e) => {
            const f = e.target.files?.[0]
            e.target.value = ''
            if (f) set({ worldZip: f })
          }}
        />
      </div>
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField
          id="wizard-seed"
          label={t('wizard.world.seed')}
          value={s.seed}
          onChange={(seed) => set({ seed })}
          invalid={problem === 'seed'}
          disabled={uploaded}
          maxLength={SEED_MAX}
          placeholder={t('wizard.world.seedPlaceholder')}
        />
        <SelectField
          id="wizard-world-type"
          label={t('wizard.world.worldType')}
          value={s.worldType}
          items={typeItems}
          disabled={uploaded}
          onChange={(worldType) => set({ worldType: worldType as typeof s.worldType })}
        />
      </div>
      <CheckField
        label={t('wizard.world.structures')}
        checked={s.structures}
        disabled={uploaded}
        onChange={(structures) => set({ structures })}
      />
    </div>
  )
}
