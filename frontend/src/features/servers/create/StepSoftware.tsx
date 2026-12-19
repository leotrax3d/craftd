import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import type { OptimizationOptions } from '@/api/types/OptimizationOptions'
import { useTranslation } from 'react-i18next'
import type { ServerType } from '@/api/types/ServerType'
import { Checkbox } from '@/components/ui/checkbox'
import { ModpackPicker } from '@/features/mods/ModpackPicker'
import { errorMessage } from '@/features/auth/errors'
import { SERVER_TYPES, useMinecraftVersions } from '../api'
import { type StepProps, Segmented, SelectField } from './fields'

import { OPTIMIZATIONS, type Optimization } from './wizard'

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
  const optimization = useQuery({
    queryKey: ['modrinth', 'optimization', s.type, s.version],
    queryFn: () => apiFetch<OptimizationOptions>('/api/v1/modrinth/optimization?' +
      new URLSearchParams({ type: s.type, version: s.version })),
    enabled: s.mode === 'software' && s.type !== 'VANILLA',
    staleTime: 300_000,
    retry: false,
  })
  const selectOptimization = (project: Optimization, checked: boolean) => {
    const data = optimization.data
    const versionId = data?.[project]
    if (!data || !versionId) return
    const choices = s.optimization.filter(item => item.project !== project)
    if (checked) choices.push({ project, version_id: versionId })
    set({ optimization: choices, version: choices.length ? data.game_version : s.version })
  }
  return (
    <div className="flex flex-col gap-5">
      <Segmented
        label={t('wizard.steps.software')}
        value={s.mode}
        options={[
          { value: 'software', label: t('wizard.steps.software') },
          { value: 'modpack', label: t('servers.create.modpack') },
        ]}
        onChange={(mode) => set({ mode, optimization: [] })}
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
              onChange={(type) => set({ type: type as ServerType, optimization: [] })}
            />
            <SelectField
              id="wizard-version"
              label={t('servers.create.version')}
              value={version}
              items={versionItems}
              onChange={(v) => set({ version: v, optimization: [] })}
            />
          </div>
          <label className="flex items-center gap-2 text-sm">
            <Checkbox checked={snapshots} onCheckedChange={setSnapshots} />
            {t('servers.create.snapshots')}
          </label>
          {s.type !== 'VANILLA' && (
            <fieldset className="space-y-2 rounded-lg border p-3">
              <legend className="px-1 text-sm font-medium">{t('wizard.optimization.title')}</legend>
              {optimization.isPending && !s.optimization.length && <p className="text-sm">{t('auth.loading')}</p>}
              {optimization.isError && <p role="alert" className="text-sm text-destructive">{errorMessage(t, optimization.error)}</p>}
              {(Object.keys(OPTIMIZATIONS) as Optimization[]).filter(project => s.type !== 'PAPER' || project === 'chunky' || project === 'spark').map(project => {
                const checked = s.optimization.some(item => item.project === project)
                return (
                  <label key={project} className="flex items-center gap-2 text-sm">
                    <Checkbox checked={checked} disabled={!checked && !optimization.data?.[project]}
                      onCheckedChange={(value) => {
                        if (value) selectOptimization(project, true)
                        else set({ optimization: s.optimization.filter(item => item.project !== project) })
                      }} />
                    <span>{t('wizard.optimization.' + project)}</span>
                    {project === 'spark' && optimization.data?.spark_bundled ? (
                      <span className="text-muted-foreground">{t('wizard.optimization.bundled')}</span>
                    ) : optimization.data && !optimization.data[project] && (
                      <span className="text-muted-foreground">{t('wizard.optimization.unavailable')}</span>
                    )}
                  </label>
                )
              })}
            </fieldset>
          )}
          {versions.isError && <p className="text-xs text-destructive">{errorMessage(t, versions.error)}</p>}
          {problem === 'version' && <p className="text-xs text-destructive">{t('wizard.problems.version')}</p>}
        </>
      )}
    </div>
  )
}
