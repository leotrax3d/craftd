import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { ServerType } from '@/api/types/ServerType'
import { Checkbox } from '@/components/ui/checkbox'
import { ModpackPicker } from '@/features/mods/ModpackPicker'
import { errorMessage } from '@/features/auth/errors'
import { SERVER_TYPES, useMinecraftVersions } from '../api'
import { type StepProps, Segmented, SelectField } from './fields'

const LATEST = 'LATEST'

export function StepSoftware({ s, set, problem }: StepProps) {
  const { t } = useTranslation()
  const [snapshots, setSnapshots] = useState(false)
  const versions = useMinecraftVersions(snapshots)
  const typeItems = Object.fromEntries(SERVER_TYPES.map((x) => [x, t(`servers.types.${x}`)]))
  const versionItems: Record<string, string> = {
    [LATEST]: t('servers.create.latest', { version: versions.data?.latest_release ?? '' }).trim(),
    ...Object.fromEntries((versions.data?.versions ?? []).map((v) => [v.id, v.id])),
  }
  // A selected snapshot disappears from the list when snapshots are hidden.
  const version = s.version in versionItems ? s.version : LATEST
  return (
    <div className="flex flex-col gap-5">
      <Segmented
        label={t('wizard.steps.software')}
        value={s.mode}
        options={[
          { value: 'software', label: t('wizard.steps.software') },
          { value: 'modpack', label: t('servers.create.modpack') },
        ]}
        onChange={(mode) => set({ mode })}
      />
      {s.mode === 'modpack' ? (
        <>
          <ModpackPicker onChange={(modpack) => set({ modpack })} />
          {problem === 'modpack' && <p className="text-xs text-destructive">{t('wizard.problems.modpack')}</p>}
        </>
      ) : (
        <>
          <div className="grid gap-4 sm:grid-cols-2">
            <SelectField
              id="wizard-type"
              label={t('servers.create.type')}
              value={s.type}
              items={typeItems}
              onChange={(type) => set({ type: type as ServerType })}
            />
            <SelectField
              id="wizard-version"
              label={t('servers.create.version')}
              value={version}
              items={versionItems}
              onChange={(v) => set({ version: v })}
            />
          </div>
          <label className="flex items-center gap-2 text-sm">
            <Checkbox checked={snapshots} onCheckedChange={setSnapshots} />
            {t('servers.create.snapshots')}
          </label>
          {versions.isError && <p className="text-xs text-destructive">{errorMessage(t, versions.error)}</p>}
          {problem === 'version' && <p className="text-xs text-destructive">{t('wizard.problems.version')}</p>}
        </>
      )}
    </div>
  )
}
