import type { ReactNode } from 'react'
import { Pencil } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { type StepProps, CheckField } from './fields'
import { useIconUrl } from './useIconUrl'
import { ServerListPreview } from './MotdEditor'
import type { Step } from './wizard'

function Group(props: { title: string; onEdit: () => void; children: ReactNode }) {
  const { t } = useTranslation()
  return (
    <section className="flex flex-col gap-2 rounded-lg border p-3">
      <div className="flex items-center justify-between">
        <h3 className="text-sm font-medium">{props.title}</h3>
        <Button type="button" variant="ghost" size="sm" onClick={props.onEdit}>
          <Pencil />
          {t('wizard.edit')}
        </Button>
      </div>
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">{props.children}</dl>
    </section>
  )
}

function Row(props: { label: string; children: ReactNode }) {
  return (
    <>
      <dt className="text-muted-foreground">{props.label}</dt>
      <dd className="min-w-0 break-words">{props.children}</dd>
    </>
  )
}

export function StepSummary({ s, set, problem, goTo }: StepProps & { goTo: (step: Step) => void }) {
  const { t } = useTranslation()
  const iconUrl = useIconUrl(s.icon)
  const on = (v: boolean) => t(v ? 'wizard.on' : 'wizard.off')
  const software =
    s.mode === 'modpack' && s.modpack
      ? `${s.modpack.project.title} ${s.modpack.version.version_number}`
      : `${t(`servers.types.${s.type}`)} · ${s.version === 'LATEST' ? t('wizard.summary.latest') : s.version}`
  const names = (list: string[]) => (list.length > 0 ? list.join(', ') : '–')
  return (
    <div className="flex flex-col gap-3">
      <ServerListPreview name={s.name} motd={s.description} icon={iconUrl} maxPlayers={s.maxPlayers} />
      <div className="grid gap-3 md:grid-cols-2">
        <Group title={t('wizard.steps.basics')} onEdit={() => goTo('basics')}>
          <Row label={t('servers.create.name')}>{s.name.trim()}</Row>
        </Group>
        <Group title={t('wizard.steps.software')} onEdit={() => goTo('software')}>
          <Row label={t('wizard.steps.software')}>{software}</Row>
          {s.optimization.length > 0 && <Row label={t('wizard.optimization.title')}>
            {s.optimization.map(item => t('wizard.optimization.' + item.project)).join(', ')}
          </Row>}
        </Group>
        <Group title={t('wizard.steps.world')} onEdit={() => goTo('world')}>
          <Row label={t('wizard.world.levelName')}>{s.levelName.trim()}</Row>
          {s.worldZip ? (
            <Row label={t('wizard.world.upload')}>{s.worldZip.name}</Row>
          ) : (
            <>
              <Row label={t('wizard.world.seed')}>{s.seed.trim() || t('wizard.summary.random')}</Row>
              <Row label={t('wizard.world.worldType')}>{t(`wizard.world.types.${s.worldType}`)}</Row>
            </>
          )}
        </Group>
        <Group title={t('wizard.steps.gameplay')} onEdit={() => goTo('gameplay')}>
          <Row label={t('wizard.gameplay.gamemode')}>{t(`wizard.gameplay.modes.${s.gamemode}`)}</Row>
          <Row label={t('wizard.gameplay.difficulty')}>
            {t(`wizard.gameplay.difficulties.${s.hardcore ? 'hard' : s.difficulty}`)}
            {s.hardcore ? ` · ${t('wizard.gameplay.hardcore')}` : ''}
          </Row>
          <Row label={t('wizard.gameplay.pvp')}>{on(s.pvp)}</Row>
          <Row label={t('wizard.gameplay.maxPlayers')}>{s.maxPlayers}</Row>
        </Group>
        <Group title={t('wizard.steps.access')} onEdit={() => goTo('access')}>
          <Row label={t('wizard.access.onlineMode')}>{on(s.onlineMode)}</Row>
          <Row label={t('wizard.access.whitelist')}>{on(s.whitelist)}</Row>
          <Row label={t('wizard.access.ops')}>{names(s.ops)}</Row>
          {s.whitelist && <Row label={t('wizard.access.whitelistPlayers')}>{names(s.whitelistPlayers)}</Row>}
        </Group>
        <Group title={t('wizard.steps.resources')} onEdit={() => goTo('resources')}>
          <Row label={t('servers.create.memory')}>{s.memory}</Row>
          <Row label={t('servers.create.port')}>{s.port}</Row>
          <Row label={t('servers.create.autopause')}>{on(s.autopause)}</Row>
          <Row label={t('wizard.resources.autostart')}>{on(s.autostart)}</Row>
        </Group>
        <Group title={t('wizard.steps.automation')} onEdit={() => goTo('automation')}>
          <Row label={t('wizard.automation.backup')}>
            {s.backup ? `${s.backupTime} · ${t('wizard.automation.keepN', { count: Number(s.backupKeep) })}` : t('wizard.off')}
          </Row>
          <Row label={t('wizard.automation.restart')}>{s.restart ? s.restartTime : t('wizard.off')}</Row>
        </Group>
      </div>
      <div className="flex flex-col gap-1">
        <CheckField
          label={
            <>
              {t('servers.create.eula')}{' '}
              <a
                href="https://aka.ms/MinecraftEULA"
                target="_blank"
                rel="noreferrer noopener"
                className="underline underline-offset-4"
              >
                {t('servers.create.eulaLink')}
              </a>
            </>
          }
          checked={s.eula}
          onChange={(eula) => set({ eula })}
        />
        {problem === 'eula' && <p className="text-xs text-destructive">{t('wizard.problems.eula')}</p>}
      </div>
    </div>
  )
}
