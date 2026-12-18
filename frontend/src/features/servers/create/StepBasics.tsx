import { useTranslation } from 'react-i18next'
import { Label } from '@/components/ui/label'
import { NAME_MAX } from '../validation'
import { type StepProps, TextField } from './fields'
import { IconPicker } from './IconPicker'
import { useIconUrl } from './useIconUrl'
import { iconProblem } from './icons'
import { MotdEditor, ServerListPreview } from './MotdEditor'
import { DESCRIPTION_MAX } from './wizard'

export function StepBasics({ s, set, problem }: StepProps) {
  const { t } = useTranslation()
  const iconUrl = useIconUrl(s.icon)
  const upload = s.icon.kind === 'upload' ? iconProblem(s.icon.file) : undefined
  return (
    <div className="flex flex-col gap-5">
      <TextField
        id="wizard-name"
        label={t('servers.create.name')}
        value={s.name}
        onChange={(name) => set({ name })}
        invalid={problem === 'name'}
        maxLength={NAME_MAX}
        autoFocus
      />
      <MotdEditor
        id="wizard-description"
        value={s.description}
        onChange={(description) => set({ description })}
        invalid={problem === 'description'}
        max={DESCRIPTION_MAX}
      />
      <div className="flex flex-col gap-2">
        <Label>{t('wizard.basics.icon')}</Label>
        <IconPicker value={s.icon} onChange={(icon) => set({ icon })} allowNone />
        {(upload || problem === 'icon') && (
          <p className="text-xs text-destructive">{t('wizard.problems.icon')}</p>
        )}
      </div>
      <ServerListPreview name={s.name} motd={s.description} icon={iconUrl} maxPlayers={s.maxPlayers} />
    </div>
  )
}
